//! The iteration order of `java.util.HashMap`, where a result of the original depends on it.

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
