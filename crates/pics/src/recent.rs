//! A map that forgets its oldest entries beyond a fixed size.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// Insertion-ordered map of at most `cap` entries; inserting past the cap drops the oldest key.
/// Re-inserting a key keeps its original position.
pub(crate) struct Recent<K, V> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
    cap: usize,
}

impl<K: Clone + Eq + Hash, V> Recent<K, V> {
    pub fn new(cap: usize) -> Recent<K, V> {
        Recent { map: HashMap::new(), order: VecDeque::new(), cap }
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        self.map.get(key)
    }

    pub fn insert(&mut self, key: K, value: V) {
        if self.map.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        while self.map.len() > self.cap {
            match self.order.pop_front() {
                Some(old) => {
                    self.map.remove(&old);
                }
                None => break,
            }
        }
    }

    pub fn remove(&mut self, key: &K) -> Option<V> {
        let value = self.map.remove(key)?;
        self.order.retain(|k| k != key);
        Some(value)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.map.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_the_oldest() {
        let mut r = Recent::new(2);
        r.insert("a", 1);
        r.insert("b", 2);
        r.insert("a", 3);
        r.insert("c", 4);
        assert_eq!(r.get(&"a"), None);
        assert_eq!(r.get(&"b"), Some(&2));
        assert_eq!(r.remove(&"c"), Some(4));
        r.insert("d", 5);
        r.insert("e", 6);
        assert_eq!(r.get(&"b"), None);
        assert_eq!(r.iter().count(), 2);
    }
}
