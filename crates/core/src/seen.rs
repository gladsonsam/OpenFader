//! Which requests were taken before. Only a fingerprint of each is kept, so a
//! long show does not use up the room, and nothing has to be refused for it.
use std::{
    collections::{HashSet, VecDeque},
    hash::{BuildHasher, Hash, RandomState},
};

/// Remembers the newest of the requests it is told, up to a number.
pub struct Seen {
    keys: [RandomState; 2],
    known: HashSet<u128>,
    /// The oldest first.
    order: VecDeque<u128>,
    most: usize,
}

impl Default for Seen {
    fn default() -> Self {
        Self::new(1 << 16)
    }
}

impl Seen {
    pub fn new(most: usize) -> Self {
        Self {
            keys: Default::default(),
            known: Default::default(),
            order: Default::default(),
            most,
        }
    }
    fn fingerprint(&self, request: impl Hash) -> u128 {
        let [high, low] = &self.keys;
        u128::from(high.hash_one(&request)) << 64 | u128::from(low.hash_one(&request))
    }
    pub fn contains(&self, request: impl Hash) -> bool {
        self.known.contains(&self.fingerprint(request))
    }
    /// False when it was there already.
    pub fn insert(&mut self, request: impl Hash) -> bool {
        let fingerprint = self.fingerprint(request);
        if !self.known.insert(fingerprint) {
            return false;
        }
        self.order.push_back(fingerprint);
        if self.order.len() > self.most {
            if let Some(oldest) = self.order.pop_front() {
                self.known.remove(&oldest);
            }
        }
        true
    }
}
