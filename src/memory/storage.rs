use std::collections::HashMap;

pub struct LongTermStorage {
    facts: HashMap<String, String>,
}

impl LongTermStorage {
    pub fn new() -> Self {
        Self {
            facts: HashMap::new(),
        }
    }

    pub fn save_fact(&mut self, key: &str, value: &str) {
        self.facts.insert(key.to_string(), value.to_string());
    }

    pub fn search(&self, query: &str) -> Vec<(String, String)> {
        let q = query.to_lowercase();
        self.facts
            .iter()
            .filter(|(k, v)| k.to_lowercase().contains(&q) || v.to_lowercase().contains(&q))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    pub fn list_all(&self) -> HashMap<String, String> {
        self.facts.clone()
    }

    pub fn remove(&mut self, key: &str) {
        self.facts.remove(key);
    }
}

impl Default for LongTermStorage {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_search() {
        let mut s = LongTermStorage::new();
        s.save_fact("name", "Alice");
        s.save_fact("city", "Beijing");
        let results = s.search("ali");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].1, "Alice");
    }

    #[test]
    fn list_all_returns_copy() {
        let mut s = LongTermStorage::new();
        s.save_fact("k", "v");
        let all = s.list_all();
        assert_eq!(all.len(), 1);
        s.remove("k");
        assert_eq!(all.len(), 1);
    }
}
