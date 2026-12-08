//! A compact set of server indices.

use crate::ServerIdx;

/// Set of [`ServerIdx`] values, used for "servers this article was already tried on".
///
/// Stored inline as a 128-bit mask; indices ≥ 128 spill to a boxed sorted vector (practically
/// never: nobody configures that many servers, but correctness shouldn't depend on it). The
/// common case costs no allocation; this type exists once per article, so size matters.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct ServerSet {
    bits: u128,
    // Boxed so the always-present field is one pointer (8 bytes) instead of a Vec (24).
    #[allow(clippy::box_collection)]
    spill: Option<Box<Vec<u16>>>,
}

impl ServerSet {
    /// An empty set.
    pub const fn new() -> Self {
        Self {
            bits: 0,
            spill: None,
        }
    }

    /// Inserts `idx`; returns whether it was newly inserted.
    pub fn insert(&mut self, idx: ServerIdx) -> bool {
        let i = idx.0;
        if i < 128 {
            let m = 1u128 << i;
            let new = self.bits & m == 0;
            self.bits |= m;
            new
        } else {
            let spill = self.spill.get_or_insert_with(Box::default);
            match spill.binary_search(&i) {
                Ok(_) => false,
                Err(pos) => {
                    spill.insert(pos, i);
                    true
                }
            }
        }
    }

    /// Whether `idx` is in the set.
    pub fn contains(&self, idx: ServerIdx) -> bool {
        let i = idx.0;
        if i < 128 {
            self.bits & (1u128 << i) != 0
        } else {
            self.spill
                .as_ref()
                .is_some_and(|v| v.binary_search(&i).is_ok())
        }
    }

    /// Removes `idx`; returns whether it was present.
    pub fn remove(&mut self, idx: ServerIdx) -> bool {
        let i = idx.0;
        if i < 128 {
            let m = 1u128 << i;
            let had = self.bits & m != 0;
            self.bits &= !m;
            had
        } else if let Some(v) = self.spill.as_mut() {
            match v.binary_search(&i) {
                Ok(pos) => {
                    v.remove(pos);
                    if v.is_empty() {
                        self.spill = None;
                    }
                    true
                }
                Err(_) => false,
            }
        } else {
            false
        }
    }

    /// Removes every element.
    pub fn clear(&mut self) {
        self.bits = 0;
        self.spill = None;
    }

    /// Number of elements.
    pub fn len(&self) -> usize {
        self.bits.count_ones() as usize + self.spill.as_ref().map_or(0, |v| v.len())
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.bits == 0 && self.spill.is_none()
    }

    /// Iterates elements in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = ServerIdx> + '_ {
        let bits = self.bits;
        (0u16..128)
            .filter(move |i| bits & (1u128 << i) != 0)
            .chain(self.spill.iter().flat_map(|v| v.iter().copied()))
            .map(ServerIdx)
    }
}

impl Extend<ServerIdx> for ServerSet {
    fn extend<T: IntoIterator<Item = ServerIdx>>(&mut self, iter: T) {
        for i in iter {
            self.insert(i);
        }
    }
}

impl FromIterator<ServerIdx> for ServerSet {
    fn from_iter<T: IntoIterator<Item = ServerIdx>>(iter: T) -> Self {
        let mut s = Self::new();
        for i in iter {
            s.insert(i);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_ops() {
        let mut s = ServerSet::new();
        assert!(s.is_empty());
        assert!(s.insert(ServerIdx(3)));
        assert!(!s.insert(ServerIdx(3)));
        assert!(s.insert(ServerIdx(127)));
        assert!(s.insert(ServerIdx(500)));
        assert!(s.insert(ServerIdx(200)));
        assert_eq!(s.len(), 4);
        assert!(s.contains(ServerIdx(500)) && !s.contains(ServerIdx(4)));
        let v: Vec<u16> = s.iter().map(|i| i.0).collect();
        assert_eq!(v, vec![3, 127, 200, 500]);
        assert!(s.remove(ServerIdx(500)) && !s.remove(ServerIdx(500)));
        assert!(s.remove(ServerIdx(200)));
        assert!(s.remove(ServerIdx(3)));
        assert_eq!(s.len(), 1);
        s.clear();
        assert!(s.is_empty());
        assert!(std::mem::size_of::<ServerSet>() <= 32);
    }
}
