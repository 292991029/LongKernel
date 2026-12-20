use crate::{
    arch::Frame,
    memory::{Image, Pool, Space},
};
use abi::role;

pub const N: usize = 6;
pub const IDLE: usize = N;

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum State {
    Off,
    Gated,
    Ready,
    Blocked(usize),
    Receiving,
    Sleeping,
    Advising,
    Retired,
    Done,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Gated => "gated",
            Self::Ready => "ready",
            Self::Blocked(_) => "wait",
            Self::Receiving => "receive",
            Self::Sleeping => "sleep",
            Self::Advising => "advising",
            Self::Retired => "retired",
            Self::Done => "done",
        }
    }
}

#[derive(Copy, Clone)]
pub struct Periodic {
    pub period: usize,
    pub budget: usize,
    pub count: usize,
    pub done: usize,
    pub misses: usize,
    pub worst: usize,
    pub release: usize,
}

impl Periodic {
    pub const NONE: Self = Self {
        period: 0,
        budget: 0,
        count: 0,
        done: 0,
        misses: 0,
        worst: 0,
        release: 0,
    };
}

#[derive(Copy, Clone)]
pub struct Task {
    pub frame: Frame,
    pub space: Space,
    pub state: State,
    pub base: usize,
    pub cpu: usize,
    pub result: usize,
    pub since: usize,
    pub waited: usize,
    pub deadline: usize,
    pub done: usize,
    pub job: Periodic,
    pub baseline: usize,
}

impl Task {
    pub const EMPTY: Self = Self {
        frame: Frame::EMPTY,
        space: Space::EMPTY,
        state: State::Off,
        base: 0,
        cpu: 0,
        result: 0,
        since: 0,
        waited: 0,
        deadline: usize::MAX,
        done: 0,
        job: Periodic::NONE,
        baseline: 0,
    };
    pub fn create(pool: &mut Pool, id: usize, args: [usize; 3], priority: usize) -> Self {
        let image = if args[0] == role::PLANNER {
            pool.desk
        } else {
            pool.worker
        };
        Self::from_image(pool, image, id, args, priority)
    }

    pub fn from_image(
        pool: &mut Pool,
        image: Image,
        id: usize,
        args: [usize; 3],
        priority: usize,
    ) -> Self {
        let space = Space::new(pool, image);
        let frame = Frame::new(space.root, [args[0], args[1], args[2], 0xa0 + id]);
        Self {
            frame,
            space,
            base: priority,
            state: State::Ready,
            ..Self::EMPTY
        }
    }

    pub fn duplicate(&self, pool: &mut Pool) -> Self {
        let mut t = *self;
        let fresh = Space::new(pool, self.space.image);
        self.space.copy_state(fresh);
        t.space = fresh;
        t.frame.satp = (8usize << 60) | (fresh.root >> 12);
        t
    }
}

pub fn name(id: usize) -> char {
    if id == IDLE {
        '-'
    } else {
        (b'A' + id as u8) as char
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Policy {
    Round,
    Fixed,
    Inherit,
    Deadline,
    Guest,
    Crash,
    Stall,
}

impl Policy {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "rr" => Some(Self::Round),
            "fixed" => Some(Self::Fixed),
            "pi" => Some(Self::Inherit),
            "edf" => Some(Self::Deadline),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Round => "rr",
            Self::Fixed => "fixed",
            Self::Inherit => "pi",
            Self::Deadline => "edf",
            Self::Guest => "guest",
            Self::Crash => "crash",
            Self::Stall => "stall",
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Scenario {
    Duel,
    Lock,
    Chain,
    Service,
    Mix,
    Pilot,
}

impl Scenario {
    pub fn label(self) -> &'static str {
        match self {
            Self::Duel => "duel",
            Self::Lock => "lock",
            Self::Chain => "chain",
            Self::Service => "service",
            Self::Mix => "mix",
            Self::Pilot => "pilot",
        }
    }
}

#[derive(Copy, Clone)]
pub struct Workload {
    pub tasks: [Task; N],
    pub owners: [usize; 3],
    pub cursor: usize,
    pub scenario: Scenario,
    pub background: usize,
    pub holder: usize,
    pub due: usize,
    pub request: Option<usize>,
    pub restarts: usize,
    pub replies: usize,
    pub rounds: usize,
    pub render: usize,
    pub cut: usize,
    pub calls: usize,
    pub scheduler_time: usize,
    pub takeover: usize,
}

impl Workload {
    pub const EMPTY: Self = Self {
        tasks: [Task::EMPTY; N],
        owners: [IDLE; 3],
        cursor: 0,
        scenario: Scenario::Duel,
        background: 0,
        holder: 0,
        due: 0,
        request: None,
        restarts: 0,
        replies: 0,
        rounds: 0,
        render: 0,
        cut: 0,
        calls: 0,
        scheduler_time: 0,
        takeover: 0,
    };

    pub fn clear(&mut self, pool: &mut Pool) {
        for t in &mut self.tasks {
            t.space.free(pool);
        }
        *self = Self::EMPTY;
    }

    pub fn duel(&mut self, pool: &mut Pool, work: usize) {
        for (id, task) in self.tasks[..2].iter_mut().enumerate() {
            *task = Task::create(pool, id, [role::SPIN, work, 0], 1);
        }
    }

    pub fn service(&mut self, pool: &mut Pool, fail_on: usize, seed: usize) {
        self.scenario = Scenario::Service;
        self.tasks[0] = Task::create(pool, 0, [role::CLIENT, 3, seed], 4);
        self.tasks[1] = Task::create(pool, 1, [role::SPIN, 5, 0], 3);
        self.tasks[2] = Task::create(pool, 2, [role::WORKER, 0, fail_on], 2);
        self.owners[2] = 2;
    }

    pub fn periodic(&mut self, pool: &mut Pool, render: usize, rounds: usize) {
        self.jobs(pool, [(2, 5), (render, 8), (2, 10)], rounds);
    }

    pub fn jobs(&mut self, pool: &mut Pool, specs: [(usize, usize); 3], rounds: usize) {
        self.scenario = Scenario::Mix;
        self.rounds = rounds;
        self.render = specs[1].0;
        for (id, (budget, period)) in specs.into_iter().enumerate() {
            let count = 40 * rounds / period;
            let mut task = Task::create(pool, id, [role::PERIODIC, budget * count, 0], 3 - id);
            task.deadline = period;
            task.job = Periodic {
                period,
                budget,
                count,
                ..Periodic::NONE
            };
            self.tasks[id] = task;
        }
    }

    pub fn lock_test(
        &mut self,
        pool: &mut Pool,
        background: usize,
        holder: usize,
        due: usize,
        chain: bool,
    ) {
        self.scenario = if chain {
            Scenario::Chain
        } else {
            Scenario::Lock
        };
        self.background = background;
        self.holder = holder;
        self.due = due;
        self.tasks[0] = Task::create(pool, 0, [role::AUDIO, 2, 0], 4);
        self.tasks[0].state = State::Gated;
        self.tasks[0].deadline = due;
        if background != 0 {
            self.tasks[1] = Task::create(pool, 1, [role::SPIN, background, 0], 3);
            self.tasks[1].state = State::Gated;
            self.tasks[1].deadline = due + background + holder + 4;
        }
        self.tasks[2] = Task::create(pool, 2, [role::HOLDER, holder, chain as usize], 2);
        if chain {
            self.tasks[2].state = State::Gated;
            self.tasks[3] = Task::create(pool, 3, [role::UPSTREAM, 3, 0], 1);
        }
    }

    // Snapshot the frame and private pages, but never share ownership of a page table.
    pub fn duplicate_into(&self, to: &mut Self, pool: &mut Pool) {
        to.clear(pool);
        *to = *self;
        for t in &mut to.tasks {
            if t.state == State::Off {
                continue;
            }
            *t = t.duplicate(pool);
        }
    }

    pub fn complete(&self) -> bool {
        self.tasks.iter().all(|t| {
            matches!(
                t.state,
                State::Off | State::Done | State::Advising | State::Retired
            )
        })
    }

    pub fn ready_mask(&self) -> u8 {
        self.tasks.iter().enumerate().fold(0, |bits, (i, t)| {
            if t.state == State::Ready {
                bits | (1 << i)
            } else {
                bits
            }
        })
    }

    // Lower numbers win. Donations traverse the actual wait graph, including
    // A -> C -> D. Rebuilding from base ranks drops boosts after unlock.
    pub fn ranks(&self, policy: Policy) -> [usize; N] {
        let mut key = core::array::from_fn(|id| {
            let t = &self.tasks[id];
            match policy {
                Policy::Deadline => t.deadline,
                Policy::Round => (id + N - self.cursor) % N,
                _ => usize::MAX - t.base,
            }
        });
        if matches!(policy, Policy::Inherit | Policy::Deadline) {
            for _ in 0..N {
                let mut changed = false;
                for (waiter, t) in self.tasks.iter().enumerate() {
                    if let State::Blocked(lock) = t.state {
                        let owner = self.owners[lock];
                        if owner != IDLE && key[waiter] < key[owner] {
                            key[owner] = key[waiter];
                            changed = true;
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        key
    }

    pub fn choose(&self, policy: Policy) -> Option<usize> {
        let key = self.ranks(policy);
        (0..N)
            .filter(|&id| self.tasks[id].state == State::Ready)
            .min_by_key(|&id| (key[id], id))
    }

    pub fn unlock(&mut self, lock: usize, policy: Policy, tick: usize) -> usize {
        let key = self.ranks(policy);
        let next = (0..N)
            .filter(|&id| self.tasks[id].state == State::Blocked(lock))
            .min_by_key(|&id| (key[id], id))
            .unwrap_or(IDLE);
        if next != IDLE {
            let t = &mut self.tasks[next];
            t.state = State::Ready;
            t.waited += tick - t.since;
        }
        self.owners[lock] = next;
        next
    }
}
