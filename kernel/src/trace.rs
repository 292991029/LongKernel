use crate::{
    arch, log, out,
    task::{name, IDLE},
};

const MAX_TICKS: usize = 512;
const MAX_EVENTS: usize = 256;

#[derive(Copy, Clone)]
struct Event {
    tick: usize,
    us: usize,
    kind: &'static str,
    who: usize,
    data: usize,
}

#[derive(Copy, Clone)]
pub struct Trace {
    pub start: usize,
    pub ticks: usize,
    pub switches: usize,
    pub current: usize,
    pub slots: [u8; MAX_TICKS],
    ready: [u8; MAX_TICKS],
    events: [Event; MAX_EVENTS],
    count: usize,
    pub dropped: usize,
    pub finish_us: usize,
    pub a_us: usize,
    pub frozen: usize,
    pub initial: crate::task::Policy,
}

impl Trace {
    pub const EMPTY: Self = Self {
        start: 0,
        ticks: 0,
        switches: 0,
        current: IDLE,
        slots: [0; MAX_TICKS],
        ready: [0; MAX_TICKS],
        frozen: 0,
        initial: crate::task::Policy::Round,
        events: [Event {
            tick: 0,
            us: 0,
            kind: "",
            who: 0,
            data: 0,
        }; MAX_EVENTS],
        count: 0,
        dropped: 0,
        finish_us: 0,
        a_us: 0,
    };

    pub fn reset(&mut self, policy: crate::task::Policy) {
        self.initial = policy;
        self.ticks = 0;
        self.switches = 0;
        self.current = IDLE;
        self.count = 0;
        self.dropped = 0;
        self.finish_us = 0;
        self.a_us = 0;
        self.start = arch::now();
    }

    pub fn freeze(&mut self) {
        self.frozen = arch::now().wrapping_sub(self.start);
        self.finish_us = self.frozen / arch::TICKS_PER_US;
    }

    pub fn resume(&mut self) {
        self.start = arch::now().wrapping_sub(self.frozen);
    }

    pub fn elapsed(&self) -> usize {
        arch::now().wrapping_sub(self.start) / arch::TICKS_PER_US
    }

    pub fn record(&mut self, kind: &'static str, who: usize, data: usize) {
        if self.count == MAX_EVENTS {
            self.dropped += 1;
            return;
        }
        self.events[self.count] = Event {
            tick: self.ticks,
            us: self.elapsed(),
            kind,
            who,
            data,
        };
        self.count += 1;
    }

    pub fn select(&mut self, id: usize, mask: u8) {
        self.ready[self.ticks] = mask;
        if self.current != id {
            if self.current != IDLE {
                self.switches += 1;
            }
            self.current = id;
        }
    }

    pub fn charge(&mut self, id: usize) {
        if self.ticks < MAX_TICKS {
            self.slots[self.ticks] = name(id) as u8;
        }
        self.ticks += 1;
    }

    pub fn emit(&self) {
        out!("SLOTS ");
        for byte in &self.slots[..self.ticks.min(MAX_TICKS)] {
            crate::uart::put(*byte);
        }
        log!();
        out!("READY ");
        let hex = b"0123456789abcdef";
        for mask in &self.ready[..self.ticks.min(MAX_TICKS)] {
            crate::uart::put(hex[(mask >> 4) as usize]);
            crate::uart::put(hex[(mask & 15) as usize]);
        }
        log!();
        for e in &self.events[..self.count] {
            log!(
                "EV tick={} us={} kind={} task={} data={}",
                e.tick,
                e.us,
                e.kind,
                name(e.who),
                e.data
            );
        }
    }
}
