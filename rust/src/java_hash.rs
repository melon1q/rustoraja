//! The iteration order of `java.util.HashMap`, where a result of the original depends on it.

/// `String.hashCode`
pub fn hash_str(text: &str) -> i32 {
    text.encode_utf16().fold(0, |hash: i32, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// `Double.hashCode`
pub fn hash_f64(value: f64) -> i32 {
    let bits = if value.is_nan() {
        f64::NAN.to_bits()
    } else {
        value.to_bits()
    };
    (bits ^ (bits >> 32)) as i32
}

/// Orders entries that were inserted in the given order as `HashMap` iterates over them.
///
/// Buckets that Java would turn into trees (8 or more collisions) are not modelled.
pub fn sort_as_hash_map<T>(entries: &mut [T], hash: impl Fn(&T) -> i32) {
    let mut capacity = 16;
    while entries.len() > capacity * 3 / 4 {
        capacity *= 2;
    }
    entries.sort_by_key(|entry| {
        let hash = hash(entry) as u32;
        (hash ^ (hash >> 16)) as usize & (capacity - 1)
    });
}

/// A `HashMap<Integer, V>` with small keys, which is iterated in the same order as in Java.
#[derive(Debug, Clone)]
pub struct JavaIntMap<V> {
    /// In insertion order, which is also the order within a bucket.
    entries: Vec<(usize, V)>,
    /// Number of buckets, or 0 before the first entry
    capacity: usize,
}

impl<V> Default for JavaIntMap<V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            capacity: 0,
        }
    }
}

impl<V: Copy> JavaIntMap<V> {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains_key(&self, key: usize) -> bool {
        self.entries.iter().any(|entry| entry.0 == key)
    }

    pub fn insert(&mut self, key: usize, value: V) {
        if self.capacity == 0 {
            self.capacity = 16;
        }
        match self.entries.iter_mut().find(|entry| entry.0 == key) {
            Some(entry) => entry.1 = value,
            None => {
                self.entries.push((key, value));
                self.grow(self.entries.len());
            }
        }
    }

    pub fn remove(&mut self, key: usize) {
        self.entries.retain(|entry| entry.0 != key);
    }

    /// `putAll`
    pub fn extend(&mut self, other: &Self) {
        if self.capacity == 0 && !other.is_empty() {
            let size = (other.len() as f32 / 0.75 + 1.0) as usize;
            self.capacity = size.next_power_of_two();
        } else {
            self.grow(other.len());
        }
        for (key, value) in other.iter() {
            self.insert(key, value);
        }
    }

    fn grow(&mut self, len: usize) {
        while self.capacity > 0 && len > self.capacity * 3 / 4 {
            self.capacity *= 2;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (usize, V)> {
        let mut entries = self.entries.clone();
        entries.sort_by_key(|entry| entry.0 & self.capacity.wrapping_sub(1));
        entries.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iterates_by_bucket() {
        let keys = |map: &JavaIntMap<()>| map.iter().map(|entry| entry.0).collect::<Vec<_>>();
        let mut map = JavaIntMap::default();
        assert!(keys(&map).is_empty());
        for key in [17, 3, 1, 16] {
            map.insert(key, ());
        }
        assert_eq!(keys(&map), [16, 17, 1, 3]);
        // A copy into a new map uses a smaller table
        let mut copy = JavaIntMap::default();
        map.remove(16);
        copy.extend(&map);
        assert_eq!(keys(&copy), [17, 1, 3]);
        for key in 20..30 {
            map.insert(key, ());
        }
        assert_eq!(keys(&map)[..4], [1, 3, 17, 20]);
    }
}
