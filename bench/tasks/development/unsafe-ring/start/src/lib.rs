//! A queue with a fixed capacity.

use std::alloc::{Layout, alloc, dealloc};
use std::ptr;

pub struct Ring<T> {
    buf: *mut T,
    cap: usize,
    head: usize,
    len: usize,
}

unsafe impl<T> Send for Ring<T> {}
unsafe impl<T> Sync for Ring<T> {}

impl<T> Ring<T> {
    pub fn new(cap: usize) -> Ring<T> {
        let layout = Layout::array::<T>(cap).unwrap();
        let buf = unsafe { alloc(layout) as *mut T };
        Ring { buf, cap, head: 0, len: 0 }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Adds an item at the back. Gives it back when the queue is full.
    pub fn push(&mut self, item: T) -> Result<(), T> {
        if self.len == self.cap {
            return Err(item);
        }
        let at = (self.head + self.len) % self.cap;
        unsafe { *self.buf.add(at) = item };
        self.len += 1;
        Ok(())
    }

    /// Takes the item at the front.
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let item = unsafe { ptr::read(self.buf.add(self.head)) };
        self.head = (self.head + 1) % self.cap;
        self.len -= 1;
        Some(item)
    }

    /// The item at position `i`, counted from the front.
    pub fn get(&self, i: usize) -> Option<&T> {
        if i >= self.cap {
            return None;
        }
        Some(unsafe { &*self.buf.add((self.head + i) % self.cap) })
    }

    /// Removes all items.
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Keeps the items for which `keep` returns true, in order.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        let n = self.len;
        for _ in 0..n {
            let item = unsafe { ptr::read(self.buf.add(self.head)) };
            if keep(&item) {
                let at = (self.head + self.len) % self.cap;
                unsafe { ptr::write(self.buf.add(at), item) };
            } else {
                self.len -= 1;
            }
            self.head = (self.head + 1) % self.cap;
        }
    }
}

impl<T: Clone> Clone for Ring<T> {
    fn clone(&self) -> Self {
        let new = Ring::new(self.cap);
        unsafe { ptr::copy_nonoverlapping(self.buf, new.buf, self.cap) };
        Ring { head: self.head, len: self.len, ..new }
    }
}

impl<T> Drop for Ring<T> {
    fn drop(&mut self) {
        unsafe { dealloc(self.buf as *mut u8, Layout::array::<T>(self.cap).unwrap()) };
    }
}
