use std::cmp::Ordering;

/// キーの順に並べた配列。キーが整数または実数の `TreeMap` に対応する
#[derive(Debug, Clone)]
pub(super) struct SortedMap<K, V> {
    entries: Vec<(K, V)>,
}

pub(super) trait Key: Copy {
    fn compare(self, other: Self) -> Ordering;
}

impl Key for i32 {
    fn compare(self, other: Self) -> Ordering {
        self.cmp(&other)
    }
}

impl Key for f64 {
    /// `Double.compare`
    fn compare(self, other: Self) -> Ordering {
        self.total_cmp(&other)
    }
}

impl<K, V> Default for SortedMap<K, V> {
    fn default() -> Self {
        let entries = Vec::new();
        Self { entries }
    }
}

impl<K: Key, V> SortedMap<K, V> {
    fn search(&self, key: K) -> Result<usize, usize> {
        // Entries are mostly added in order.
        match self.entries.last() {
            Some(last) if last.0.compare(key) == Ordering::Less => Err(self.entries.len()),
            _ => self.entries.binary_search_by(|e| e.0.compare(key)),
        }
    }

    pub fn insert(&mut self, key: K, value: V) {
        match self.search(key) {
            Ok(index) => self.entries[index].1 = value,
            Err(index) => self.entries.insert(index, (key, value)),
        }
    }

    pub fn get(&self, key: K) -> Option<&V> {
        self.search(key).ok().map(|index| &self.entries[index].1)
    }

    /// `key` より小さいキーの数
    pub fn lower_len(&self, key: K) -> usize {
        self.search(key).unwrap_or_else(|index| index)
    }

    /// `key` より小さい最大のキー
    pub fn lower_entry(&self, key: K) -> Option<&(K, V)> {
        self.entries[..self.lower_len(key)].last()
    }

    pub fn entries(&self) -> &[(K, V)] {
        &self.entries
    }
}
