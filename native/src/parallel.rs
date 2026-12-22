//! Fork the same stopped group onto up to three secondary harts. No
//! cross-hart page ownership. The caller explicitly selects a completed trial.
use crate::{
    arch::{self, Frame},
    execute::Request,
    group::Group,
    memory::Catalog,
    trace::{Record, Trace},
    Core, HARTS,
};
use core::{
    cell::UnsafeCell,
    sync::atomic::{
        fence, AtomicU32,
        Ordering::{AcqRel, Acquire, Release, SeqCst},
    },
};
use lk::{err, event, op, state, Reply};

pub(crate) const TRIAL_STEPS: usize = 256;
const IDLE: u32 = 0;
const PREPARE: u32 = 1;
const ARMED: u32 = 2;
const GO: u32 = 3;
const DONE: u32 = 4;

struct Exchange {
    cfg: Request,
    extra: Catalog,
    group: Group,
    history: crate::history::History,
    serial: usize,
    outcome: Reply,
    samples: crate::rules::Samples,
    trace: Trace,
}
impl Exchange {
    fn append(&self, trace: &mut Trace, mut parent: usize) -> usize {
        for &row in self.trace.trial_records() {
            parent = trace.add(Record { parent, ..row });
        }
        parent
    }
    fn install(&self, k: &mut Core) {
        k.group.import(&mut k.vm, &self.group);
        k.history.import(&mut k.vm.pool, &self.history);
        k.output_serial = self.serial;
        if self.cfg.infer {
            k.samples = self.samples;
        }
    }
    const EMPTY: Self = Self {
        cfg: Request::EMPTY,
        extra: Catalog::EMPTY,
        group: Group::EMPTY,
        history: crate::history::History::EMPTY,
        serial: 0,
        outcome: Reply::OK,
        samples: crate::rules::Samples::EMPTY,
        trace: Trace::EMPTY,
    };
}
struct Lane {
    phase: AtomicU32,
    shared: UnsafeCell<Exchange>,
}
// IDLE/DONE give exclusive access to hart 0. After PREPARE hart i owns
// shared until it publishes DONE. Group pointers refer to dormant workers
// whose private memory is never modified while another hart copies it.
unsafe impl Sync for Lane {}
static LANES: [Lane; HARTS - 1] = [const {
    Lane {
        phase: AtomicU32::new(IDLE),
        shared: UnsafeCell::new(Exchange::EMPTY),
    }
}; HARTS - 1];

static RACE_EARLY: AtomicU32 = AtomicU32::new(0);
static RACE_BUG: AtomicU32 = AtomicU32::new(0);
static RACE_ACTIVE: AtomicU32 = AtomicU32::new(0);
static RACE_WINNER: AtomicU32 = AtomicU32::new(0);
static RACE_CANCEL: AtomicU32 = AtomicU32::new(0);

pub fn cancelled() -> bool {
    RACE_CANCEL.load(Acquire) != 0
}
pub fn bug_mode() -> bool {
    RACE_EARLY.load(Acquire) != 0 && RACE_BUG.load(Acquire) != 0
}

fn wait(lane: &Lane, phase: u32) {
    arch::disarm();
    loop {
        arch::clear_ipi();
        fence(SeqCst);
        if lane.phase.load(Acquire) == phase {
            return;
        }
        unsafe { core::arch::asm!("wfi", options(nostack)) }
    }
}

fn wait_all(active: &[Lane], phase: u32) {
    arch::disarm();
    loop {
        arch::clear_ipi();
        fence(SeqCst);
        if active.iter().all(|l| l.phase.load(Acquire) == phase) {
            return;
        }
        unsafe { core::arch::asm!("wfi", options(nostack)) }
    }
}

pub fn serve(k: &mut Core) -> *const Frame {
    let lane = &LANES[k.id - 1];
    loop {
        wait(lane, PREPARE);
        let cfg = {
            let shared = unsafe { &mut *lane.shared.get() };
            k.vm.borrow_extra(&shared.extra);
            k.group.import(&mut k.vm, &shared.group);
            k.history.import(&mut k.vm.pool, &shared.history);
            k.group.head = 0;
            k.trace.begin_trial(&mut shared.trace);
            k.output_serial = shared.serial;
            shared.cfg
        };
        lane.phase.store(ARMED, Release);
        arch::send_ipi(0);
        wait(lane, GO);
        arch::clear_ipi();
        k.begin_run(cfg);
        let task = k.dispatch();
        if !task.is_null() {
            return task;
        }
    }
}

pub fn complete(k: &mut Core) {
    let lane = &LANES[k.id - 1];
    let shared = unsafe { &mut *lane.shared.get() };
    shared.group = k.group;
    shared.history = k.history; // borrowed until the next PREPARE
    shared.serial = k.output_serial;
    shared.outcome = k.run.outcome;
    if k.run.cfg.infer {
        shared.samples = k.samples;
    }
    // Publish the worker's exclusive buffer along with its outcome. The
    // worker can take it back only after hart 0 sends the next PREPARE.
    debug_assert_eq!(k.trace.sequence, shared.outcome.e);
    core::mem::swap(&mut k.trace, &mut shared.trace);
    if RACE_EARLY.load(Acquire) != 0 {
        let bug_mode = RACE_BUG.load(Acquire) != 0;
        let won = if bug_mode {
            matches!(k.run.outcome.a, lk::stop::FAULT | lk::stop::RACE)
                || (k.run.outcome.a == lk::stop::BLOCKED && k.group.deadlocked())
                || (k.run.cfg.kind != event::NONE && k.run.outcome.a == lk::stop::EVENT)
        } else if k.run.cfg.kind == event::RACE {
            k.run.outcome.a == lk::stop::RACE
        } else if k.run.cfg.kind != event::NONE {
            k.run.outcome.a == lk::stop::EVENT
        } else {
            k.run.outcome.a == lk::stop::FINISHED
        };
        if won
            && RACE_WINNER
                .compare_exchange(0, k.id as u32, AcqRel, Acquire)
                .is_ok()
        {
            RACE_CANCEL.store(1, Release);
            let n = RACE_ACTIVE.load(Acquire) as usize;
            for other in 1..=n {
                if other != k.id {
                    arch::send_ipi(other);
                }
            }
        }
    }
    lane.phase.store(DONE, Release);
    arch::send_ipi(0);
}

impl Core {
    pub fn race(&mut self, mut x: [usize; 6]) -> Reply {
        let start = arch::now();
        if (x[0] & !(lk::policy::FIRST | lk::policy::BUG | 0x00ff_ffff_ffff_ffff)) != 0 {
            return Reply::error(err::ARG);
        }
        let early = (x[0] & lk::policy::FIRST) != 0;
        let bug = (x[0] & lk::policy::BUG) != 0;
        if bug && !early {
            return Reply::error(err::ARG);
        }
        let mut seeds = (x[0] >> 32) & 0x00ff_ffff;
        let mut encoded = x[0] & 0xffff_ffff;
        let mut jobs = [Request::EMPTY; HARTS];
        let mut n = 0;
        if encoded == 0 || x[4] > TRIAL_STEPS || (x[2] != 0 && !self.group.valid(x[2])) {
            return Reply::error(err::ARG);
        }
        while encoded != 0 {
            n += 1;
            if n >= self.harts {
                return Reply::error(err::OFFLINE);
            }
            x[0] = encoded & 255;
            encoded >>= 8;
            let seed = seeds & 0xff;
            seeds >>= 8;
            if seed != 0 {
                if !self.group.valid(seed) {
                    return Reply::error(err::NOENT);
                }
                if self.group.tasks[seed].state != state::READY {
                    return Reply::error(err::STATE);
                }
            }
            jobs[n] = match Request::parse(op::RUN, x) {
                Ok(mut c) => {
                    c.seed = seed;
                    c
                }
                Err(e) => return Reply::error(e),
            };
        }
        if seeds != 0 {
            return Reply::error(err::ARG);
        }
        self.launch(&jobs[1..=n], early, bug);
        Reply::data(
            n,
            arch::now().wrapping_sub(start),
            self.group.head,
            self.group.elapsed,
            TRIAL_STEPS,
            RACE_WINNER.load(Acquire) as usize,
        )
    }

    pub(crate) fn launch(&mut self, jobs: &[Request], early: bool, bug: bool) {
        let n = jobs.len();
        debug_assert!(n > 0 && n < self.harts);
        RACE_EARLY.store(early as u32, Release);
        RACE_BUG.store(bug as u32, Release);
        RACE_ACTIVE.store(n as u32, Release);
        RACE_WINNER.store(0, Release);
        RACE_CANCEL.store(0, Release);
        for i in 1..=n {
            let lane = &LANES[i - 1];
            let phase = lane.phase.load(Acquire);
            debug_assert!(phase == IDLE || phase == DONE);
            let shared = unsafe { &mut *lane.shared.get() };
            shared.cfg = jobs[i - 1];
            shared.extra = self.vm.extra;
            shared.group = self.group;
            shared.history = self.history; // borrowed until ARMED
            shared.serial = self.output_serial;
            lane.phase.store(PREPARE, Release);
            arch::send_ipi(i);
        }
        // Separate the cost of copying the input from guest scheduling time.
        let active = &LANES[..n];
        wait_all(active, ARMED);
        for (idx, lane) in LANES[..n].iter().enumerate() {
            lane.phase.store(GO, Release);
            arch::send_ipi(idx + 1);
        }
        wait_all(active, DONE);
        arch::clear_ipi();
        self.lanes = n;
    }

    /// Preserve every attempted path with the same parent. Import the
    /// winning state separately, only after the entire batch has stopped.
    pub(crate) fn log_trial(&mut self, id: usize) -> (Reply, usize, usize, usize) {
        debug_assert!(self.finished_lane(id).is_some());
        let lane = unsafe { &*LANES[id - 1].shared.get() };
        let tail = lane.append(&mut self.trace, self.group.head);
        (
            lane.outcome,
            tail,
            lane.group.ready(),
            lane.group.unfinished(),
        )
    }
    pub(crate) fn install_trial(&mut self, id: usize) {
        debug_assert!(self.finished_lane(id).is_some());
        let lane = unsafe { &*LANES[id - 1].shared.get() };
        debug_assert!(crate::guard::accepted(lane.outcome.a));
        lane.install(self);
    }

    fn finished_lane(&self, id: usize) -> Option<&Exchange> {
        if id == 0 || id > self.lanes {
            return None;
        }
        let lane = &LANES[id - 1];
        if lane.phase.load(Acquire) != DONE {
            return None;
        }
        Some(unsafe { &*lane.shared.get() })
    }
    pub fn lane(&self, id: usize, part: usize) -> Reply {
        let Some(s) = self.finished_lane(id) else {
            return Reply::error(err::STALE);
        };
        match part {
            0 => s.outcome,
            1 => Reply::data(
                s.cfg.policy,
                s.group.head,
                s.group.ready(),
                s.group.elapsed,
                id,
                s.serial,
            ),
            n => s.group.task_info(n - 1),
        }
    }
    pub fn lane_trace(&self, id: usize, seq: usize, part: usize) -> Reply {
        let Some(s) = self.finished_lane(id) else {
            return Reply::error(err::STALE);
        };
        s.trace.read(seq, part)
    }
    pub fn adopt(&mut self, id: usize) -> Reply {
        if id == 0 || id > self.lanes {
            return Reply::error(err::STALE);
        }
        let lane = &LANES[id - 1];
        if lane.phase.load(Acquire) != DONE {
            return Reply::error(err::BUSY);
        }
        let result = unsafe { &*lane.shared.get() };
        // A cancelled trial is diagnostic only. Check this before importing
        // memory, touching the main trace or invalidating any alternatives.
        if result.outcome.a == lk::stop::CANCELLED {
            return Reply::error(err::STATE);
        }
        let original = self.group.head;
        let parent = result.append(&mut self.trace, original);
        result.install(self);
        self.group.head = self.trace.add(Record {
            parent,
            object: id,
            event: event::ADOPT,
            peer: original,
            after: self.group.ready(),
            start: self.group.elapsed,
            end: self.group.elapsed,
            ..Record::EMPTY
        });
        self.versions.invalidate_local();
        self.lanes = 0;
        Reply::data(
            id,
            self.group.head,
            self.group.elapsed,
            original,
            result.outcome.e,
            0,
        )
    }
}
