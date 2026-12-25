//! Everybody has a number: colours of a palette and the sides of a conversation go by it.

use std::collections::{HashMap, VecDeque};

use serde_json::Value;

/// People remembered at the same time.
const KNOWN: usize = 4000;

/// It is the same number every day, unless somebody who has just written would look the same:
/// then it is the next one that is free. Whoever has one keeps it.
#[derive(Default)]
pub struct People {
    /// How many different looks there are.
    looks: u32,
    known: HashMap<u64, u32>,
    /// Those who wrote last, the newest at the end.
    lately: VecDeque<u64>,
}

impl People {
    pub fn set_looks(&mut self, looks: u32) {
        if looks != self.looks {
            *self = People { looks, ..People::default() };
        }
    }

    pub fn number(&mut self, person: u64) -> u32 {
        let looks = self.looks.max(1);
        let number = self.known.get(&person).copied().unwrap_or_else(|| {
            let own = ((person ^ (person >> 32)) as u32) >> 4;
            let others = self.lately.iter().rev().take(looks as usize - 1);
            let taken: Vec<u32> = others.filter_map(|p| self.known.get(p)).map(|n| n % looks).collect();
            (own..own + looks).find(|n| !taken.contains(&(n % looks))).unwrap_or(own)
        });
        if self.known.len() >= KNOWN && !self.known.contains_key(&person) {
            let lately = &self.lately;
            self.known.retain(|p, _| lately.contains(p));
        }
        self.known.insert(person, number);
        self.lately.retain(|p| *p != person);
        self.lately.push_back(person);
        if self.lately.len() > 32 {
            self.lately.pop_front();
        }
        number
    }
}

/// How many colours the longest palette of a design has that goes by people; at least two: the
/// sides of a conversation.
pub fn looks(design: &Value) -> u32 {
    let of_all = |all: &mut dyn Iterator<Item = &Value>| all.map(looks).max().unwrap_or(2);
    match design {
        Value::Object(o) => match (o.get("any").and_then(Value::as_array), o.get("by").and_then(Value::as_str)) {
            (Some(of), Some("person")) => (of.len() as u32).max(2),
            _ => of_all(&mut o.values()),
        },
        Value::Array(a) => of_all(&mut a.iter()),
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn those_who_write_one_after_another_look_different() {
        let mut p = People::default();
        p.set_looks(8);
        // The worst case: all of them would have the same colour.
        let people: Vec<u64> = (0..8).map(|i| i * 8 * 16).collect();
        let first: Vec<u32> = people.iter().map(|k| p.number(*k)).collect();
        let mut colours: Vec<u32> = first.iter().map(|n| n % 8).collect();
        colours.sort_unstable();
        assert_eq!(colours, [0, 1, 2, 3, 4, 5, 6, 7]);
        // They keep it, whoever comes.
        for k in 1000..9000 {
            p.number(k);
            assert_eq!(p.number(people[0]), first[0]);
        }
        assert!(p.known.len() <= KNOWN);
        // Alone it is the same as yesterday.
        let mut q = People::default();
        q.set_looks(8);
        assert_eq!(q.number(people[0]), first[0]);
    }

    #[test]
    fn two_who_talk_stand_on_two_sides() {
        let mut p = People::default();
        p.set_looks(2);
        assert_ne!(p.number(32) % 2, p.number(64) % 2);
    }

    #[test]
    fn the_longest_palette_counts() {
        let palette = |n: usize, by: &str| json!({ "any": vec!["#ffffff"; n], "by": by });
        assert_eq!(looks(&json!({ "card": { "frame": { "alpha": 5 } } })), 2);
        let design = json!({ "card": { "frame": { "paint": palette(5, "person") }, "name": palette(9, "message") },
                             "special": [{ "card": { "frame": { "paint": palette(7, "person") } } }] });
        assert_eq!(looks(&design), 7);
    }
}
