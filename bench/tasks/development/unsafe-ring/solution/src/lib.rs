//! A queue with a fixed capacity.

use std::collections::VecDeque;

/// `VecDeque` already is a ring buffer, so nothing here needs unsafe code.
pub struct Ring<T> {
    items: VecDeque<T>,
    cap: usize,
}

impl<T> Ring<T> {
    pub fn new(cap: usize) -> Ring<T> {
        Ring { items: VecDeque::with_capacity(cap), cap }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Adds an item at the back. Gives it back when the queue is full.
    pub fn push(&mut self, item: T) -> Result<(), T> {
        if self.items.len() == self.cap {
            return Err(item);
        }
        self.items.push_back(item);
        Ok(())
    }

    /// Takes the item at the front.
    pub fn pop(&mut self) -> Option<T> {
        self.items.pop_front()
    }

    /// The item at position `i`, counted from the front.
    pub fn get(&self, i: usize) -> Option<&T> {
        self.items.get(i)
    }

    /// Removes all items.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Keeps the items for which `keep` returns true, in order.
    pub fn retain(&mut self, keep: impl FnMut(&T) -> bool) {
        self.items.retain(keep);
    }
}

impl<T: Clone> Clone for Ring<T> {
    fn clone(&self) -> Self {
        Ring { items: self.items.clone(), cap: self.cap }
    }
}
