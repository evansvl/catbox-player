//! Free proxies from public lists, for networks that do not let YouTube
//! through. Strangers run them, so nothing but encrypted connections may go
//! over them, and only after the certificate of the site was checked.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use crate::{Error, Result};

const LISTS: [&str; 3] = [
    "https://raw.githubusercontent.com/proxifly/free-proxy-list/main/proxies/protocols/http/data.txt",
    "https://cdn.jsdelivr.net/gh/proxifly/free-proxy-list@main/proxies/protocols/http/data.txt",
    "https://raw.githubusercontent.com/TheSpeedX/PROXY-List/master/http.txt",
];
/// Real ones are far smaller.
const LIST_SIZE: u64 = 1024 * 1024;
/// A page of a known video. It is large, so that slow proxies do not pass.
const PAGE: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
const PLAYS: &str = r#""playabilityStatus":{"status":"OK""#;
const BROWSER: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
/// Most proxies on the lists are dead, so many are asked at once.
const WORKERS: usize = 96;
const MOST: usize = 2500;
/// Those still being tried then come on top.
const ENOUGH: usize = 2;
const PATIENCE: Duration = Duration::from_secs(60);

/// Those that worked last. They are looked for when they are needed.
#[derive(Default)]
pub struct Pool {
    known: Mutex<Vec<String>>,
    /// Held by the one who looks for more, as others need the same.
    looking: Mutex<()>,
}

/// For the whole program.
pub static FREE: Pool = Pool {
    known: Mutex::new(Vec::new()),
    looking: Mutex::new(()),
};

impl Pool {
    /// The address and port of one that works. Finding it takes up to a minute.
    pub fn get(&self, cancel: &AtomicBool) -> Result<String> {
        loop {
            if let Some(first) = self.known().first() {
                return Ok(first.clone());
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            let _looking = match self.looking.try_lock() {
                Ok(guard) => guard,
                Err(TryLockError::Poisoned(error)) => error.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
            };
            // Somebody may have found some just now.
            if self.known().is_empty() {
                let found = find(cancel)?;
                if found.is_empty() && !cancel.load(Ordering::Relaxed) {
                    return Err(Error::NoProxy);
                }
                *self.known() = found;
            }
        }
    }

    fn known(&self) -> MutexGuard<'_, Vec<String>> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forgets one that does not work any more.
    pub fn give_up(&self, proxy: &str) {
        self.known().retain(|other| other != proxy);
    }
}

fn find(cancel: &AtomicBool) -> Result<Vec<String>> {
    let client = crate::http::builder()
        .timeout(Duration::from_secs(10))
        .build()?;
    let mut all = Vec::new();
    let mut problem = None;
    for list in LISTS {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let read = || -> Result<Vec<u8>> {
            let answer = client.get(list).send()?.error_for_status()?;
            let mut data = Vec::new();
            let read = answer.take(LIST_SIZE).read_to_end(&mut data);
            read.map_err(Error::Interrupted)?;
            Ok(data)
        };
        match read() {
            Ok(data) => all.extend(addresses(&String::from_utf8_lossy(&data))),
            Err(error) => problem = Some(error),
        }
    }
    if let (true, Some(error)) = (all.is_empty(), problem) {
        return Err(error);
    }
    all.sort_unstable();
    all.dedup();
    shuffle(&mut all);
    all.truncate(MOST);

    let (next, found) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let started = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| {
                let count = || found.lock().map_or(ENOUGH, |found| found.len());
                while count() < ENOUGH
                    && started.elapsed() < PATIENCE
                    && !cancel.load(Ordering::Relaxed)
                    && let Some(address) = all.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    if connects(*address) && plays(*address) {
                        found.lock().unwrap().push(address.to_string());
                    }
                }
            });
        }
    });
    // The first were the fastest.
    Ok(found.into_inner().unwrap_or_default())
}

/// What a list names, without what lies in the user's own network.
fn addresses(text: &str) -> Vec<SocketAddr> {
    let addresses = text.lines().filter_map(|line| {
        let line = line.trim();
        let address = line.rsplit_once("://").map_or(line, |(_, address)| address);
        address.parse::<SocketAddr>().ok()
    });
    addresses.filter(is_public).collect()
}

fn is_public(address: &SocketAddr) -> bool {
    let IpAddr::V4(ip) = address.ip() else {
        return false;
    };
    let [a, b, ..] = ip.octets();
    let own = ip.is_private() || ip.is_loopback() || ip.is_link_local();
    let shared = a == 100 && (64..128).contains(&b);
    !own && !shared && a != 0 && a < 224 && address.port() != 0
}

fn shuffle(all: &mut [SocketAddr]) {
    for i in (1..all.len()).rev() {
        let mut random = [0; 8];
        if getrandom::fill(&mut random).is_err() {
            return;
        }
        all.swap(i, (u64::from_le_bytes(random) % (i as u64 + 1)) as usize);
    }
}

/// Whether it offers the way to YouTube at all. This costs little.
fn connects(address: SocketAddr) -> bool {
    let ask = || -> std::io::Result<bool> {
        let limit = Duration::from_secs(4);
        let mut stream = TcpStream::connect_timeout(&address, limit)?;
        stream.set_read_timeout(Some(limit))?;
        stream.set_write_timeout(Some(limit))?;
        stream.write_all(
            b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com:443\r\n\r\n",
        )?;
        let mut answer = [0; 12];
        stream.read_exact(&mut answer)?;
        Ok(answer.starts_with(b"HTTP/1.") && answer.ends_with(b" 200"))
    };
    ask().unwrap_or(false)
}

/// Whether YouTube shows a video to it, and fast enough.
fn plays(address: SocketAddr) -> bool {
    let ask = || -> reqwest::Result<String> {
        let client = crate::http::builder()
            .proxy(reqwest::Proxy::all(format!("http://{address}"))?)
            .timeout(Duration::from_secs(12))
            .user_agent(BROWSER)
            .build()?;
        // Without the cookie, some countries get a page that asks for consent.
        let page = client.get(PAGE).header("Cookie", "SOCS=CAI");
        page.send()?.error_for_status()?.text()
    };
    ask().is_ok_and(|page| page.contains(PLAYS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_read_without_the_own_network() {
        let text = "http://8.8.8.8:80\r\n1.2.3.4:3128\n\nhttp://192.168.0.1:80\n127.0.0.1:80\n\
            100.64.0.1:1\n10.0.0.1:1\n169.254.0.1:1\n0.0.0.0:1\n255.255.255.255:1\n\
            1.2.3.4:0\n1.2.3.4\n[::1]:80\nevil.example:80\n";
        let found: Vec<_> = addresses(text).iter().map(ToString::to_string).collect();
        assert_eq!(found, ["8.8.8.8:80", "1.2.3.4:3128"]);
    }

    #[test]
    fn only_those_that_let_through_count() {
        for (answer, good) in [
            ("HTTP/1.1 200 Connection established\r\n\r\n", true),
            ("HTTP/1.1 403 Forbidden\r\n\r\n", false),
            ("nonsense", false),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 200]);
                let _ = stream.write_all(answer.as_bytes());
            });
            assert_eq!(connects(address), good, "{answer}");
        }
    }

    #[test]
    fn one_that_fails_is_forgotten() {
        let pool = Pool {
            known: Mutex::new(vec!["a:1".into(), "b:2".into()]),
            looking: Mutex::new(()),
        };
        let cancel = AtomicBool::new(false);
        assert_eq!(pool.get(&cancel).unwrap(), "a:1");
        pool.give_up("a:1");
        assert_eq!(pool.get(&cancel).unwrap(), "b:2");
        // Stopping works while another one looks.
        pool.give_up("b:2");
        let _other = pool.looking.lock().unwrap();
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(pool.get(&cancel), Err(Error::Stopped)));
    }

    /// Asks the real lists and YouTube: `cargo test -p catbox-core -- --ignored free`
    #[test]
    #[ignore = "needs the internet"]
    fn free_proxies_are_found() {
        let started = Instant::now();
        let found = find(&AtomicBool::new(false)).unwrap();
        println!("{} in {:?}", found.len(), started.elapsed());
        assert!(!found.is_empty());
    }
}
