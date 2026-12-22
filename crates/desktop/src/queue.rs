//! What plays after what.

use catbox_core::FileName;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Queue {
    tracks: Vec<FileName>,
    /// Play order as indices into `tracks`; a permutation when shuffled.
    order: Vec<usize>,
    position: usize,
    shuffle: bool,
    pub repeat: Repeat,
}

impl Queue {
    pub fn replace(&mut self, tracks: Vec<FileName>, start: usize) {
        self.order = (0..tracks.len()).collect();
        self.tracks = tracks;
        self.position = start;
        if self.shuffle {
            self.mix();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Whether a queue read from disk can be used without going out of bounds.
    pub fn is_valid(&self) -> bool {
        let mut order = self.order.clone();
        order.sort_unstable();
        order.into_iter().eq(0..self.tracks.len()) && self.position < self.tracks.len()
    }

    pub fn current(&self) -> Option<&FileName> {
        self.at(self.position)
    }

    pub fn at(&self, position: usize) -> Option<&FileName> {
        self.order.get(position).map(|&i| &self.tracks[i])
    }

    /// Position that follows `position`. `skip` is a wish to move on, which
    /// overrides repeating one track.
    pub fn after(&self, position: usize, skip: bool) -> Option<usize> {
        match self.repeat {
            Repeat::One if !skip => Some(position),
            _ if position + 1 < self.order.len() => Some(position + 1),
            Repeat::Off => None,
            _ => (!self.order.is_empty()).then_some(0),
        }
    }

    pub fn before(&self, position: usize) -> Option<usize> {
        match position.checked_sub(1) {
            None if self.repeat != Repeat::Off => self.order.len().checked_sub(1),
            other => other,
        }
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn move_to(&mut self, position: usize) {
        self.position = position;
    }

    pub fn play_next(&mut self, track: FileName) {
        self.tracks.push(track);
        let at = (self.position + 1).min(self.order.len());
        self.order.insert(at, self.tracks.len() - 1);
    }

    pub fn append(&mut self, track: FileName) {
        self.tracks.push(track);
        self.order.push(self.tracks.len() - 1);
    }

    /// Takes an entry out. The current one stays: it is being heard.
    pub fn remove(&mut self, position: usize) {
        if position == self.position || position >= self.order.len() {
            return;
        }
        let index = self.order.remove(position);
        self.tracks.remove(index);
        for i in &mut self.order {
            if *i > index {
                *i -= 1;
            }
        }
        if position < self.position {
            self.position -= 1;
        }
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// Reorders what is left to play; the current track stays current.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        self.shuffle = shuffle;
        if shuffle {
            self.mix();
        } else if let Some(&current) = self.order.get(self.position) {
            self.order.sort_unstable();
            self.position = current;
        }
    }

    /// Current first, the rest at random.
    fn mix(&mut self) {
        if self.position < self.order.len() {
            self.order.swap(0, self.position);
            self.position = 0;
            fastrand::shuffle(&mut self.order[1..]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(i: usize) -> FileName {
        format!("t{i}.mp3").parse().unwrap()
    }

    fn queue(n: usize, start: usize) -> Queue {
        let mut queue = Queue::default();
        queue.replace((0..n).map(name).collect(), start);
        queue
    }

    #[test]
    fn repeat_modes() {
        let mut q = queue(3, 2);
        assert_eq!(q.after(2, false), None);
        assert_eq!(q.before(0), None);
        q.repeat = Repeat::All;
        assert_eq!(q.after(2, false), Some(0));
        assert_eq!(q.before(0), Some(2));
        q.repeat = Repeat::One;
        assert_eq!(q.after(1, false), Some(1));
        assert_eq!(q.after(1, true), Some(2));
        assert_eq!(queue(0, 0).after(0, true), None);
    }

    #[test]
    fn shuffle_keeps_the_current_track_and_loses_none() {
        let mut q = queue(50, 20);
        q.set_shuffle(true);
        assert_eq!(q.current(), Some(&name(20)));
        let mut seen: Vec<_> = (0..50).map(|p| q.at(p).unwrap().clone()).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 50);
        q.move_to(7);
        let current = q.current().cloned();
        q.set_shuffle(false);
        assert_eq!(q.current().cloned(), current);
        assert_eq!(q.at(0), Some(&name(0)));
    }

    #[test]
    fn removing_keeps_the_current_track_and_the_order() {
        let mut q = queue(5, 2);
        q.append(name(9));
        q.remove(2);
        assert_eq!(q.len(), 6, "the current track stays");
        q.remove(0);
        q.remove(2);
        assert_eq!(q.current(), Some(&name(2)));
        let left: Vec<_> = (0..q.len()).map(|p| q.at(p).unwrap().clone()).collect();
        assert_eq!(left, [1, 2, 4, 9].map(name));
        assert!(q.is_valid());
        q.set_shuffle(true);
        q.remove(3);
        q.set_shuffle(false);
        assert_eq!(q.current(), Some(&name(2)));
        assert!(q.is_valid());
    }

    #[test]
    fn a_damaged_queue_is_noticed() {
        assert!(!Queue::default().is_valid());
        let json =
            r#"{"tracks":["a.mp3"],"order":[1],"position":0,"shuffle":false,"repeat":"Off"}"#;
        assert!(!serde_json::from_str::<Queue>(json).unwrap().is_valid());
    }

    #[test]
    fn play_next_goes_right_after_the_current() {
        let mut q = queue(3, 1);
        q.play_next(name(9));
        assert_eq!(q.after(1, false).and_then(|p| q.at(p)), Some(&name(9)));
        assert_eq!(q.at(3), Some(&name(2)));
        let mut empty = Queue::default();
        empty.play_next(name(1));
        assert_eq!(empty.current(), Some(&name(1)));
    }
}
