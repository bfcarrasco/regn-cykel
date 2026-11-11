//! Små byggeklodser til at skåne eksterne tjenester: en cache med loft og alder,
//! og et budget der begrænser antal kald pr. tidsrum.
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Cache med et loft over antal poster. Den ældste post ryger ud når loftet nås.
pub struct Cache<K, V> {
    map: Mutex<HashMap<K, (Instant, V)>>,
    cap: usize,
}

impl<K: Eq + Hash + Clone, V: Clone> Cache<K, V> {
    pub fn new(cap: usize) -> Self {
        Self { map: Mutex::new(HashMap::new()), cap: cap.max(1) }
    }

    /// Posten og dens alder, uanset hvor gammel den er.
    pub fn get(&self, k: &K) -> Option<(Duration, V)> {
        self.map.lock().unwrap().get(k).map(|(at, v)| (at.elapsed(), v.clone()))
    }

    /// Posten hvis den er yngre end `max_age`.
    pub fn fresh(&self, k: &K, max_age: Duration) -> Option<V> {
        self.get(k).filter(|(age, _)| *age < max_age).map(|(_, v)| v)
    }

    pub fn put(&self, k: K, v: V) {
        let mut m = self.map.lock().unwrap();
        if m.len() >= self.cap
            && !m.contains_key(&k)
            && let Some(oldest) = m.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone())
        {
            m.remove(&oldest);
        }
        m.insert(k, (Instant::now(), v));
    }

    pub fn clear(&self) {
        self.map.lock().unwrap().clear();
    }
}

/// Højst `max` kald pr. `per` (glidende vindue).
pub struct Budget {
    calls: Mutex<VecDeque<Instant>>,
    max: usize,
    per: Duration,
}

impl Budget {
    pub fn new(max: usize, per: Duration) -> Self {
        Self { calls: Mutex::new(VecDeque::with_capacity(max)), max, per }
    }

    /// Brug ét kald af budgettet. false = budgettet er brugt op.
    pub fn try_take(&self) -> bool {
        let mut c = self.calls.lock().unwrap();
        while c.front().is_some_and(|t| t.elapsed() >= self.per) {
            c.pop_front();
        }
        if c.len() >= self.max {
            return false;
        }
        c.push_back(Instant::now());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_caps_and_ages() {
        let c = Cache::new(2);
        c.put("a", 1);
        std::thread::sleep(Duration::from_millis(5));
        c.put("b", 2);
        c.put("c", 3); // "a" er ældst og ryger ud
        assert!(c.get(&"a").is_none());
        assert_eq!(c.fresh(&"b", Duration::from_secs(60)), Some(2));
        assert_eq!(c.fresh(&"b", Duration::ZERO), None);
        c.put("c", 4); // overskrivning smider ikke andre ud
        assert_eq!((c.get(&"b").map(|x| x.1), c.get(&"c").map(|x| x.1)), (Some(2), Some(4)));
        c.clear();
        assert!(c.get(&"b").is_none());
    }

    #[test]
    fn budget_limits() {
        let b = Budget::new(2, Duration::from_millis(40));
        assert!(b.try_take() && b.try_take() && !b.try_take());
        std::thread::sleep(Duration::from_millis(50));
        assert!(b.try_take());
    }
}
