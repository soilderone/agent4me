use serde_json::Value;

#[derive(Debug, Clone)]
pub struct ConversationMemory {
    messages: Vec<Value>,
    max_messages: usize,
}

impl ConversationMemory {
    pub fn new(max_messages: usize) -> Self {
        Self {
            messages: Vec::new(),
            max_messages,
        }
    }

    pub fn add(&mut self, role: &str, content: &str) {
        self.messages.push(serde_json::json!({
            "role": role,
            "content": content,
        }));
        self.trim();
    }

    pub fn add_with_tool_meta(
        &mut self,
        role: &str,
        content: &str,
        tool_call_id: &str,
        name: &str,
    ) {
        self.messages.push(serde_json::json!({
            "role": role,
            "content": content,
            "tool_call_id": tool_call_id,
            "name": name,
        }));
        self.trim();
    }

    pub fn add_raw(&mut self, message: Value) {
        self.messages.push(message);
        self.trim();
    }

    pub fn set_system_prompt(&mut self, prompt: &str) {
        self.messages.retain(|m| {
            m.get("role").and_then(|r| r.as_str()) != Some("system")
        });
        self.messages.insert(
            0,
            serde_json::json!({"role": "system", "content": prompt}),
        );
    }

    pub fn get_messages(&self) -> &[Value] {
        &self.messages
    }

    pub fn clear(&mut self) {
        self.messages.clear();
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    fn trim(&mut self) {
        while self.messages.len() > self.max_messages {
            let has_system = self
                .messages
                .first()
                .map_or(false, |m| m.get("role").and_then(|r| r.as_str()) == Some("system"));
            if has_system && self.messages.len() > 1 {
                self.messages.remove(1);
            } else if !self.messages.is_empty() {
                self.messages.remove(0);
            } else {
                break;
            }
        }
    }
}

impl Default for ConversationMemory {
    fn default() -> Self {
        Self::new(20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_and_retrieve() {
        let mut mem = ConversationMemory::new(10);
        mem.add("user", "hello");
        mem.add("assistant", "hi");
        assert_eq!(mem.len(), 2);
    }

    #[test]
    fn system_prompt_stays_first() {
        let mut mem = ConversationMemory::new(10);
        mem.add("user", "hello");
        mem.set_system_prompt("be helpful");
        assert_eq!(mem.get_messages()[0]["role"], "system");
        assert_eq!(mem.get_messages()[1]["role"], "user");
    }

    #[test]
    fn trim_respects_max() {
        let mut mem = ConversationMemory::new(3);
        mem.set_system_prompt("sys");
        mem.add("user", "a");
        mem.add("user", "b");
        mem.add("user", "c");
        mem.add("user", "d");
        assert!(mem.len() <= 3);
        assert_eq!(mem.get_messages()[0]["role"], "system");
    }
}
