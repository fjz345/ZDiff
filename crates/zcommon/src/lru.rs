use std::{
    borrow::Borrow,
    collections::HashMap,
    hash::Hash,
    sync::atomic::{AtomicU64, Ordering},
};

pub const DEFAULT_MAX_ENTRIES: usize = 6;
pub const DEFAULT_MAX_BYTES: usize = 256 << 20;

struct Entry<K, V> {
    key: K,
    value: V,
    bytes: usize,
}

/// Keys only need `PartialEq`: lookups scan, which is cheap for the few entries kept.
pub struct LruCache<K, V> {
    /// Least recently used first.
    entries: Vec<Entry<K, V>>,
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
}

impl<K: PartialEq, V> LruCache<K, V> {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        assert!(max_entries > 0, "an LRU cache needs room for an entry");
        Self {
            entries: Vec::new(),
            max_entries,
            max_bytes,
            bytes: 0,
        }
    }

    pub fn get(&mut self, key: &K) -> Option<&V> {
        let index = self.entries.iter().position(|e| e.key == *key)?;
        let entry = self.entries.remove(index);
        self.entries.push(entry);
        self.entries.last().map(|e| &e.value)
    }

    /// Hands back the values it drops, so the caller decides where they are freed.
    pub fn insert(&mut self, key: K, value: V, bytes: usize) -> Vec<V> {
        let mut dropped = Vec::new();
        if let Some(index) = self.entries.iter().position(|e| e.key == key) {
            dropped.push(self.remove(index));
        }
        if bytes > self.max_bytes {
            dropped.push(value);
            return dropped;
        }
        self.bytes += bytes;
        self.entries.push(Entry { key, value, bytes });
        while self.entries.len() > self.max_entries || self.bytes > self.max_bytes {
            dropped.push(self.remove(0));
        }
        dropped
    }

    /// For bytes the entries share, like a file several keys hold, which no entry can count alone.
    pub fn evict_over_budget(&mut self, shared_bytes: impl Fn(&[&K]) -> usize) -> Vec<V> {
        let mut evicted = Vec::new();
        while self.entries.len() > 1 {
            let keys: Vec<&K> = self.keys().collect();
            if self.bytes + shared_bytes(&keys) <= self.max_bytes {
                break;
            }
            evicted.push(self.remove(0));
        }
        evicted
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.entries.iter().map(|e| &e.key)
    }

    fn remove(&mut self, index: usize) -> V {
        let entry = self.entries.remove(index);
        self.bytes -= entry.bytes;
        entry.value
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        self.entries.retain(|e| keep(&e.key));
        self.bytes = self.entries.iter().map(|e| e.bytes).sum();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

impl<K: PartialEq, V> Default for LruCache<K, V> {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_ENTRIES, DEFAULT_MAX_BYTES)
    }
}

impl<K, V> std::fmt::Debug for LruCache<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LruCache")
            .field("len", &self.entries.len())
            .field("bytes", &self.bytes)
            .field("max_entries", &self.max_entries)
            .field("max_bytes", &self.max_bytes)
            .finish()
    }
}

/// `LruCache` for many entries; `get` takes `&self` and still counts as a use.
pub struct LruMap<K, V> {
    entries: HashMap<K, MapEntry<V>>,
    clock: AtomicU64,
    max_bytes: usize,
    bytes: usize,
}

struct MapEntry<V> {
    value: V,
    bytes: usize,
    used: AtomicU64,
}

impl<K: Hash + Eq, V> LruMap<K, V> {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            clock: AtomicU64::new(0),
            max_bytes,
            bytes: 0,
        }
    }

    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let entry = self.entries.get(key)?;
        entry.used.store(self.tick(), Ordering::Relaxed);
        Some(&entry.value)
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let entry = self.entries.remove(key)?;
        self.bytes -= entry.bytes;
        Some(entry.value)
    }

    pub fn insert(&mut self, key: K, value: V, bytes: usize) {
        if let Some(replaced) = self.entries.remove(&key) {
            self.bytes -= replaced.bytes;
        }
        if bytes > self.max_bytes {
            return;
        }
        let used = AtomicU64::new(self.tick());
        self.entries.insert(key, MapEntry { value, bytes, used });
        self.bytes += bytes;
        if self.bytes > self.max_bytes {
            // Evicting a quarter at once keeps the sort below rare.
            self.evict_down_to(self.max_bytes - self.max_bytes / 4);
        }
    }

    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn evict_down_to(&mut self, target: usize) {
        let mut uses: Vec<(u64, usize)> = self
            .entries
            .values()
            .map(|e| (e.used.load(Ordering::Relaxed), e.bytes))
            .collect();
        uses.sort_unstable();
        // The newest is the entry just inserted.
        uses.pop();
        let mut last_evicted = 0;
        let mut kept = self.bytes;
        for (used, bytes) in uses {
            if kept <= target {
                break;
            }
            kept -= bytes;
            last_evicted = used;
        }
        self.entries
            .retain(|_, e| e.used.load(Ordering::Relaxed) > last_evicted);
        self.bytes = kept;
    }
}

impl<K: Hash + Eq, V> Default for LruMap<K, V> {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_BYTES)
    }
}

impl<K, V> std::fmt::Debug for LruMap<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LruMap")
            .field("len", &self.entries.len())
            .field("bytes", &self.bytes)
            .field("max_bytes", &self.max_bytes)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(cache: &LruCache<u32, &str>) -> Vec<u32> {
        cache.entries.iter().map(|e| e.key).collect()
    }

    #[test]
    fn a_hit_returns_the_inserted_value_and_a_miss_none() {
        let mut cache = LruCache::new(3, 100);
        cache.insert(1, "one", 1);
        assert_eq!(cache.get(&1), Some(&"one"));
        assert_eq!(cache.get(&2), None);
    }

    #[test]
    fn the_least_recently_used_entry_is_evicted_past_the_entry_count() {
        let mut cache = LruCache::new(2, 100);
        cache.insert(1, "one", 1);
        cache.insert(2, "two", 1);
        cache.insert(3, "three", 1);
        assert_eq!(keys(&cache), [2, 3]);
        assert_eq!(cache.get(&1), None);
    }

    #[test]
    fn a_get_makes_the_entry_most_recently_used() {
        let mut cache = LruCache::new(2, 100);
        cache.insert(1, "one", 1);
        cache.insert(2, "two", 1);
        cache.get(&1);
        cache.insert(3, "three", 1);
        assert_eq!(keys(&cache), [1, 3]);
    }

    #[test]
    fn entries_are_evicted_oldest_first_until_within_the_byte_budget() {
        let mut cache = LruCache::new(10, 100);
        cache.insert(1, "one", 40);
        cache.insert(2, "two", 40);
        cache.insert(3, "three", 50);
        assert_eq!(keys(&cache), [2, 3]);
        assert_eq!(cache.bytes, 90);
        cache.insert(4, "four", 50);
        assert_eq!(keys(&cache), [3, 4]);
        assert_eq!(cache.bytes, 100);
    }

    #[test]
    fn an_entry_over_the_byte_budget_is_not_kept_and_evicts_nothing() {
        let mut cache = LruCache::new(10, 100);
        cache.insert(1, "one", 10);
        cache.insert(2, "huge", 101);
        assert_eq!(keys(&cache), [1]);
        assert_eq!(cache.bytes, 10);
    }

    #[test]
    fn an_entry_over_the_byte_budget_still_drops_the_value_it_replaces() {
        let mut cache = LruCache::new(10, 100);
        cache.insert(1, "one", 10);
        cache.insert(1, "huge", 101);
        assert_eq!(cache.get(&1), None);
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn inserting_an_equal_key_replaces_its_value_and_bytes() {
        let mut cache = LruCache::new(3, 100);
        cache.insert(1, "one", 30);
        cache.insert(2, "two", 30);
        cache.insert(1, "uno", 10);
        assert_eq!(keys(&cache), [2, 1]);
        assert_eq!(cache.get(&1), Some(&"uno"));
        assert_eq!(cache.bytes, 40);
    }

    fn map_keys(map: &LruMap<u32, &str>) -> Vec<u32> {
        let mut keys: Vec<u32> = map.entries.keys().copied().collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn a_map_hit_returns_the_inserted_value_and_a_miss_none() {
        let mut map = LruMap::new(100);
        map.insert(1, "one", 10);
        assert_eq!(map.get(&1), Some(&"one"));
        assert_eq!(map.get(&2), None);
    }

    #[test]
    fn past_the_byte_budget_the_map_drops_least_recently_used_entries_first() {
        let mut map = LruMap::new(100);
        for key in 1..=4 {
            map.insert(key, "v", 25);
        }
        map.get(&1);
        map.insert(5, "v", 25);
        assert_eq!(map_keys(&map), [1, 4, 5]);
        assert_eq!(map.bytes, 75);
    }

    #[test]
    fn a_map_lookup_through_a_shared_borrow_counts_as_a_use() {
        let mut map = LruMap::new(100);
        for key in 1..=3 {
            map.insert(key, "v", 30);
        }
        let shared = &map;
        shared.get(&1);
        map.insert(4, "v", 30);
        assert_eq!(map_keys(&map), [1, 4]);
    }

    #[test]
    fn a_map_entry_over_the_byte_budget_is_not_kept_and_evicts_nothing() {
        let mut map = LruMap::new(100);
        map.insert(1, "one", 10);
        map.insert(2, "huge", 101);
        assert_eq!(map_keys(&map), [1]);
        map.insert(1, "huge", 101);
        assert_eq!(map.get(&1), None);
        assert_eq!(map.bytes, 0);
    }

    #[test]
    fn a_map_entry_near_the_byte_budget_evicts_the_others_but_stays() {
        let mut map = LruMap::new(100);
        map.insert(1, "one", 30);
        map.insert(2, "big", 80);
        assert_eq!(map_keys(&map), [2]);
        assert_eq!(map.bytes, 80);
    }

    #[test]
    fn inserting_an_equal_map_key_replaces_its_value_and_bytes() {
        let mut map = LruMap::new(100);
        map.insert(1, "one", 30);
        map.insert(1, "uno", 10);
        assert_eq!(map.get(&1), Some(&"uno"));
        assert_eq!(map.bytes, 10);
    }

    #[test]
    fn a_removed_map_entry_misses_and_frees_its_bytes() {
        let mut map = LruMap::new(100);
        map.insert(1, "one", 60);
        assert_eq!(map.remove(&1), Some("one"));
        assert_eq!(map.remove(&1), None);
        map.insert(2, "two", 60);
        assert_eq!(map.get(&1), None);
        assert_eq!(map_keys(&map), [2]);
        assert_eq!(map.bytes, 60);
    }

    #[test]
    fn insert_hands_back_the_replaced_and_evicted_values() {
        let mut cache = LruCache::new(2, 100);
        assert!(cache.insert(1, "one", 10).is_empty());
        assert_eq!(cache.insert(1, "uno", 10), ["one"]);
        cache.insert(2, "two", 10);
        assert_eq!(cache.insert(3, "three", 10), ["uno"]);
        assert_eq!(cache.insert(4, "huge", 101), ["huge"]);
    }

    #[test]
    fn shared_bytes_evict_the_least_recently_used_entries_but_never_the_newest() {
        let mut cache = LruCache::new(10, 100);
        for key in 1..=4 {
            cache.insert(key, "v", 10);
        }
        let shared = |keys: &[&u32]| keys.iter().filter(|k| ***k < 3).count() * 40;

        assert_eq!(cache.evict_over_budget(shared), ["v"]);
        assert_eq!(keys(&cache), [2, 3, 4]);
        assert_eq!(cache.evict_over_budget(|_| 1000), ["v", "v"]);
        assert_eq!(keys(&cache), [4]);
        assert_eq!(cache.bytes, 10);
    }

    #[test]
    fn keys_lists_the_cached_keys_least_recently_used_first() {
        let mut cache = LruCache::new(3, 100);
        cache.insert(1, "one", 1);
        cache.insert(2, "two", 1);
        cache.get(&1);
        assert_eq!(cache.keys().copied().collect::<Vec<_>>(), [2, 1]);
    }

    #[test]
    fn retain_drops_the_rejected_entries_and_their_bytes() {
        let mut cache = LruCache::new(3, 100);
        cache.insert(1, "one", 10);
        cache.insert(2, "two", 20);
        cache.insert(3, "three", 30);
        cache.retain(|key| key % 2 == 1);
        assert_eq!(keys(&cache), [1, 3]);
        assert_eq!(cache.bytes, 40);
    }
}
