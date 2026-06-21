//! Input Event Ring Buffer

#![no_std]

extern crate alloc;

use crate::constants::EVENTBUF_SIZE;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct InputEvent {
    pub page: u16,
    pub code: u16,
    pub value: i32,
    pub flags: u16,
    pub device_id: u16,
}

impl InputEvent {
    pub fn new(page: u16, code: u16, value: i32, flags: u16, device_id: u16) -> Self {
        Self { page, code, value, flags, device_id }
    }
}

pub struct RingBuffer {
    events: alloc::vec::Vec<Option<InputEvent>>,
    head: usize,
    tail: usize,
    count: usize,
}

impl RingBuffer {
    pub fn new() -> Self {
        let events = (0..EVENTBUF_SIZE).map(|_| None).collect();
        Self { events, head: 0, tail: 0, count: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn is_full(&self) -> bool {
        self.count >= EVENTBUF_SIZE
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn push(&mut self, event: InputEvent) {
        if self.is_full() {
            self.head = (self.head + 1) % EVENTBUF_SIZE;
            self.count -= 1;
        }
        self.events[self.tail] = Some(event);
        self.tail = (self.tail + 1) % EVENTBUF_SIZE;
        self.count += 1;
    }

    pub fn pop(&mut self) -> Option<InputEvent> {
        if self.is_empty() {
            return None;
        }
        let event = self.events[self.head].take();
        self.head = (self.head + 1) % EVENTBUF_SIZE;
        self.count -= 1;
        event
    }

    pub fn peek(&self) -> Option<InputEvent> {
        if self.is_empty() { None } else { self.events[self.head] }
    }

    pub fn clear(&mut self) {
        for e in &mut self.events { *e = None; }
        self.head = 0;
        self.tail = 0;
        self.count = 0;
    }
}
