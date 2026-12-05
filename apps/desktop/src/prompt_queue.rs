//! Prompts queued while a turn is running.
//!
//! Queues are in-memory by design: a held prompt only matters for the lifetime
//! of the in-flight turn, and composer drafts already cover text that must
//! survive a restart.

use std::collections::VecDeque;

pub const MAX_QUEUED_PROMPTS: usize = 20;
pub const MAX_QUEUED_CHARS: usize = 32_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub id: u64,
    pub text: String,
    pub attachments: Vec<String>,
}

#[derive(Debug, Default)]
pub struct PromptQueue {
    next_id: u64,
    entries: VecDeque<QueuedPrompt>,
}

impl PromptQueue {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &QueuedPrompt> {
        self.entries.iter()
    }

    pub fn can_push(&self, text_chars: usize) -> bool {
        self.entries.len() < MAX_QUEUED_PROMPTS
            && self.queued_chars() + text_chars <= MAX_QUEUED_CHARS
    }

    /// True when the queue already holds the maximum number of prompts.
    pub fn at_prompt_cap(&self) -> bool {
        self.entries.len() >= MAX_QUEUED_PROMPTS
    }

    /// True when adding `text_chars` more characters would exceed the total
    /// character budget.
    pub fn at_char_cap(&self, text_chars: usize) -> bool {
        self.queued_chars() + text_chars > MAX_QUEUED_CHARS
    }

    /// Appends a prompt and returns its id, or `None` when the queue is full or
    /// the prompt would exceed the total character budget.
    pub fn push(&mut self, text: String, attachments: Vec<String>) -> Option<u64> {
        if !self.can_push(text.chars().count()) {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.entries.push_back(QueuedPrompt {
            id,
            text,
            attachments,
        });
        Some(id)
    }

    pub fn remove(&mut self, id: u64) -> Option<QueuedPrompt> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        self.entries.remove(index)
    }

    pub fn take_front(&mut self) -> Option<QueuedPrompt> {
        self.entries.pop_front()
    }

    /// Moves an entry to the front so a steer sends it as soon as the running
    /// turn unwinds. Returns false when the id is unknown.
    pub fn promote(&mut self, id: u64) -> bool {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return false;
        };
        if index == 0 {
            return true;
        }
        let entry = self
            .entries
            .remove(index)
            .expect("index came from position");
        self.entries.push_front(entry);
        true
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn queued_chars(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| entry.text.chars().count())
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_text(queue: &mut PromptQueue, text: &str) -> Option<u64> {
        queue.push(text.to_string(), Vec::new())
    }

    #[test]
    fn pushes_and_takes_front_in_order() {
        let mut queue = PromptQueue::default();
        assert!(queue.is_empty());
        push_text(&mut queue, "first");
        push_text(&mut queue, "second");
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.take_front().unwrap().text, "first");
        assert_eq!(queue.take_front().unwrap().text, "second");
        assert!(queue.take_front().is_none());
    }

    #[test]
    fn removes_known_id_only() {
        let mut queue = PromptQueue::default();
        let id = push_text(&mut queue, "keep me").unwrap();
        assert!(queue.remove(id + 99).is_none());
        assert_eq!(queue.remove(id).unwrap().text, "keep me");
        assert!(queue.remove(id).is_none());
        assert!(queue.is_empty());
    }

    #[test]
    fn promotes_to_front_for_steering() {
        let mut queue = PromptQueue::default();
        push_text(&mut queue, "a");
        let b = push_text(&mut queue, "b").unwrap();
        push_text(&mut queue, "c");
        assert!(queue.promote(b));
        assert_eq!(
            queue.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
            ["b", "a", "c"]
        );
        assert!(queue.promote(b), "already first is a no-op success");
        assert!(!queue.promote(u64::MAX));
    }

    #[test]
    fn enforces_prompt_count_cap() {
        let mut queue = PromptQueue::default();
        for index in 0..MAX_QUEUED_PROMPTS {
            assert!(push_text(&mut queue, &format!("prompt {index}")).is_some());
        }
        assert!(push_text(&mut queue, "overflow").is_none());
        assert_eq!(queue.len(), MAX_QUEUED_PROMPTS);
    }

    #[test]
    fn enforces_total_char_budget() {
        let mut queue = PromptQueue::default();
        let chunk = "x".repeat(MAX_QUEUED_CHARS / 2 + 1);
        assert!(queue.can_push(chunk.chars().count()));
        assert!(queue.push(chunk.clone(), Vec::new()).is_some());
        assert!(!queue.can_push(chunk.chars().count()));
        assert!(queue.push(chunk, Vec::new()).is_none());
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn clear_drops_everything() {
        let mut queue = PromptQueue::default();
        push_text(&mut queue, "a");
        push_text(&mut queue, "b");
        queue.clear();
        assert!(queue.is_empty());
        assert!(push_text(&mut queue, "c").is_some());
    }
}
