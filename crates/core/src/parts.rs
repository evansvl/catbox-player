//! One file over several connections. Far from catbox a single one may be
//! slower than the music, while several together keep up with it.

use std::collections::VecDeque;
use std::io::Read;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use reqwest::StatusCode;

use crate::catbox::whole_size;
use crate::{Catbox, Error, FileName, Result};

const CONNECTIONS: usize = 4;
/// Files with less than this to get are not worth it.
pub(crate) const WORTH: u64 = 256 * 1024;
/// How far the connections may get ahead of the one that is behind. These
/// bytes are kept in memory, so that the file on disk has no holes.
const AHEAD: u64 = 4 * 1024 * 1024;
const ATTEMPTS: u32 = 4;
/// How often a download that lets others go first looks whether it may go on.
pub(crate) const TURN: Duration = Duration::from_millis(100);

/// Small at first, for the music to start soon. Later ones waste less time on
/// asking.
fn part_length(start: u64) -> u64 {
    match start {
        0..0x10_0000 => 128 * 1024,
        0x10_0000..0x40_0000 => 256 * 1024,
        _ => 512 * 1024,
    }
}

struct Part {
    start: u64,
    length: u64,
    /// How much of it has come, and what of that is not written yet.
    received: u64,
    data: Vec<u8>,
}

struct State {
    /// In the order of the file; the first one is being written.
    parts: VecDeque<Part>,
    /// Where the part that nobody has taken begins.
    untaken: u64,
    written: u64,
    /// Why there is no point in going on.
    stopped: Option<Error>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).unwrap_or_else(|e| e.into_inner())
    }

    fn stop(&self, error: Error) {
        self.lock().stopped.get_or_insert(error);
        self.changed.notify_all();
    }
}

/// Gets a file from `from` to `size`, giving its bytes to `write` in order.
/// Parts are only asked for while `may_go` says so; its error ends it all.
pub(crate) fn download(
    catbox: &Catbox,
    file: &FileName,
    (from, size): (u64, u64),
    may_go: &(dyn Fn() -> Result<bool> + Sync),
    write: &mut dyn FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let shared = Shared {
        state: Mutex::new(State {
            parts: VecDeque::new(),
            untaken: from,
            written: from,
            stopped: None,
        }),
        changed: Condvar::new(),
    };
    thread::scope(|scope| {
        for _ in 0..CONNECTIONS {
            scope.spawn(|| {
                while let Some((start, length)) = take(&shared, size, may_go) {
                    if let Err(error) = receive(catbox, file, &shared, (start, length), size) {
                        shared.stop(error);
                    }
                }
            });
        }
        let result = write_all(&shared, size, write);
        if result.is_err() {
            // Lets the others end; nobody reads what this says.
            shared.stop(Error::Interrupted(std::io::ErrorKind::Other.into()));
        }
        result
    })
}

/// The next part to ask for, once it is not too far ahead.
fn take(
    shared: &Shared,
    size: u64,
    may_go: &(dyn Fn() -> Result<bool> + Sync),
) -> Option<(u64, u64)> {
    let mut state = shared.lock();
    loop {
        if state.stopped.is_some() || state.untaken >= size {
            return None;
        }
        if state.untaken - state.written >= AHEAD {
            state = shared.wait(state);
            continue;
        }
        match may_go() {
            Ok(true) => break,
            Ok(false) => {
                let waited = shared.changed.wait_timeout(state, TURN);
                state = waited.unwrap_or_else(|e| e.into_inner()).0;
            }
            Err(error) => {
                state.stopped.get_or_insert(error);
                drop(state);
                shared.changed.notify_all();
                return None;
            }
        }
    }
    let start = state.untaken;
    let length = part_length(start).min(size - start);
    state.untaken += length;
    state.parts.push_back(Part {
        start,
        length,
        received: 0,
        data: Vec::new(),
    });
    Some((start, length))
}

fn receive(
    catbox: &Catbox,
    file: &FileName,
    shared: &Shared,
    (start, length): (u64, u64),
    size: u64,
) -> Result<()> {
    let (mut received, mut attempt) = (0, 1);
    while received < length {
        let before = received;
        let result = receive_some(catbox, file, shared, (start, length), size, &mut received);
        if received > before {
            attempt = 1;
        }
        match result {
            Ok(()) => {}
            Err(error) if error.is_transient() && attempt < ATTEMPTS => {
                thread::sleep(Duration::from_millis(250 << attempt));
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn receive_some(
    catbox: &Catbox,
    file: &FileName,
    shared: &Shared,
    (start, length): (u64, u64),
    size: u64,
    received: &mut u64,
) -> Result<()> {
    let mut response = catbox.open_part(file, start + *received, start + length)?;
    if response.status() != StatusCode::PARTIAL_CONTENT || whole_size(&response) != Some(size) {
        return Err(Error::UnexpectedResponse(format!("no part of {file}")));
    }
    let mut buffer = vec![0; 16 * 1024];
    while *received < length {
        let n = response.read(&mut buffer).map_err(Error::Interrupted)?;
        if n == 0 {
            return Err(Error::Interrupted(std::io::ErrorKind::UnexpectedEof.into()));
        }
        let n = n.min((length - *received) as usize);
        let mut state = shared.lock();
        if state.stopped.is_some() {
            *received = length;
            return Ok(());
        }
        let part = state.parts.iter_mut().find(|p| p.start == start);
        let part = part.expect("stays until all of it is written");
        part.data.extend_from_slice(&buffer[..n]);
        part.received += n as u64;
        *received += n as u64;
        drop(state);
        shared.changed.notify_all();
    }
    Ok(())
}

fn write_all(shared: &Shared, size: u64, write: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let mut state = shared.lock();
    while state.written < size {
        let data = match state.parts.front_mut() {
            Some(part) => std::mem::take(&mut part.data),
            None => Vec::new(),
        };
        if data.is_empty() {
            if let Some(error) = state.stopped.take() {
                return Err(error);
            }
            state = shared.wait(state);
            continue;
        }
        drop(state);
        write(&data)?;
        state = shared.lock();
        state.written += data.len() as u64;
        let done = |p: &mut Part| p.received == p.length && p.data.is_empty();
        if state.parts.front_mut().is_some_and(done) {
            state.parts.pop_front();
        }
        shared.changed.notify_all();
    }
    Ok(())
}
