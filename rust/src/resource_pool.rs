//! イメージデータやオーディオデータ等の読み込みコストが大きいリソースのプール

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

/// Lightweight diagnostic information about resources currently retained by a pool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Statistics {
    pub resource_count: usize,
    pub estimated_bytes: u64,
}

/// リソース。読み込み中は `value` のロックを持つ
struct Element<V> {
    value: Mutex<Option<V>>,
    /// 世代
    generation: AtomicI32,
}

/// 使われなくなったリソースを、`max_generation` 回の [`ResourcePool::take_old`] の後に手放すプール。
///
/// リソースの解放は `Drop` か、取り除いたリソースを受け取った側が行う
pub struct ResourcePool<K, V> {
    max_generation: i32,
    elements: Mutex<HashMap<K, Arc<Element<V>>>>,
    /// Loads may run concurrently, but eviction must wait until all loads have registered.
    lifecycle: RwLock<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<K: Eq + Hash + Clone, V: Clone> ResourcePool<K, V> {
    pub fn new(max_generation: i32) -> Self {
        Self {
            max_generation,
            elements: Mutex::default(),
            lifecycle: RwLock::default(),
        }
    }

    /// 指定するキーのリソースがプールにあるか
    pub fn exists(&self, key: &K) -> bool {
        let _loads = self
            .lifecycle
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let element = lock(&self.elements).get(key).cloned();
        element.is_some_and(|element| lock(&element.value).is_some())
    }

    /// リソースを取得する。プールにない場合は `load` で読み込んで登録する。同じキーの読み込みは
    /// 同時に一つだけ行う。読めなかった場合は `None` で、次の呼び出しでもう一度読み込む
    pub fn get(&self, key: &K, load: impl FnOnce() -> Option<V>) -> Option<V> {
        let _loads = self
            .lifecycle
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let element = lock(&self.elements)
            .entry(key.clone())
            .or_insert_with(|| {
                Arc::new(Element {
                    value: Mutex::new(None),
                    generation: AtomicI32::new(0),
                })
            })
            .clone();
        let mut value = lock(&element.value);
        if value.is_none() {
            *value = load();
        }
        element.generation.store(0, Ordering::Relaxed);
        value.clone()
    }

    /// Removes the elements that failed to load, and those `remove` picks. Returns the latter.
    fn take(&self, mut remove: impl FnMut(&V, &AtomicI32) -> bool) -> Vec<V> {
        let _eviction = self
            .lifecycle
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let mut removed = Vec::new();
        lock(&self.elements).retain(|_, element| {
            let mut value = lock(&element.value);
            let is_removed = value
                .as_ref()
                .is_none_or(|value| remove(value, &element.generation));
            if is_removed {
                removed.extend(value.take());
            }
            !is_removed
        });
        removed
    }

    /// 世代数を進め、最大世代数を経過したリソースを取り除いて返す
    pub fn take_old(&self) -> Vec<V> {
        self.take(|_, generation| {
            let is_old = generation.load(Ordering::Relaxed) == self.max_generation;
            if !is_old {
                generation.fetch_add(1, Ordering::Relaxed);
            }
            is_old
        })
    }

    /// Takes the entries outside the active selection out of the pool.
    pub fn take_all_but(&self, retain: impl Fn(&V) -> bool) -> Vec<V> {
        self.take(|value, _| !retain(value))
    }

    /// 全てのリソースを取り除いて返す
    pub fn take_all(&self) -> Vec<V> {
        self.take(|_, _| true)
    }

    /// 現在のリソースの要素数
    pub fn len(&self) -> usize {
        self.statistics(|_| 0).resource_count
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns a point-in-time pool summary. This is intended for infrequent diagnostics,
    /// not for frame-by-frame instrumentation.
    pub fn statistics(&self, estimate_size: impl Fn(&V) -> u64) -> Statistics {
        let _loads = self
            .lifecycle
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let elements: Vec<_> = lock(&self.elements).values().cloned().collect();
        let mut statistics = Statistics::default();
        for element in elements {
            if let Some(value) = &*lock(&element.value) {
                statistics.resource_count += 1;
                statistics.estimated_bytes += estimate_size(value);
            }
        }
        statistics
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::thread;

    #[test]
    fn unused_resources_leave_after_the_last_generation() {
        let pool = ResourcePool::new(1);
        assert_eq!(pool.get(&1, || Some("a")), Some("a"));
        assert_eq!(pool.get(&2, || Some("b")), Some("b"));
        assert_eq!(pool.get(&3, || None), None);
        assert!(!pool.exists(&3));
        assert_eq!(pool.len(), 2);
        assert!(pool.take_old().is_empty());
        assert_eq!(pool.get(&1, || unreachable!()), Some("a"));
        assert_eq!(pool.take_old(), ["b"]);
        assert!(pool.exists(&1) && !pool.exists(&2));
        assert_eq!(pool.take_all_but(|value| *value != "a"), ["a"]);
        assert!(pool.is_empty());
    }

    #[test]
    fn a_failed_load_is_tried_again() {
        let pool = ResourcePool::new(1);
        assert_eq!(pool.get(&1, || None), None);
        assert_eq!(pool.get(&1, || Some(5)), Some(5));
        let statistics = pool.statistics(|value| *value);
        assert_eq!(
            (statistics.resource_count, statistics.estimated_bytes),
            (1, 5)
        );
        assert_eq!(pool.take_all(), [5]);
    }

    #[test]
    fn concurrent_requests_load_once() {
        let (pool, loads) = (ResourcePool::new(1), AtomicUsize::new(0));
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let value = pool.get(&"key", || Some(loads.fetch_add(1, Ordering::SeqCst)));
                    assert_eq!(value, Some(0));
                });
            }
        });
        assert_eq!(loads.into_inner(), 1);
    }
}
