//! At a scheduling boundary all user registers already live in Frames.
//! Only the guest workspace is saved. I/O and the host clock remain external.
use crate::{
    log, memory, out,
    task::{name, Policy, Scenario, State, IDLE},
    uart, Kernel, COMPARE,
};

impl Kernel {
    pub(super) fn pause(&mut self) {
        self.trace.freeze();
        self.stop_at = None;
        self.paused = true;
        self.active = false;
        self.show();
    }

    pub(super) fn resume(&mut self, n: Option<usize>, policy: Policy) {
        if !self.paused {
            log!("ERR start with watch or back");
            return;
        }
        self.stop_at = n.map(|count| self.trace.ticks + count);
        self.active = true;
        self.paused = false;
        self.trace.resume();
        if self.policy != policy {
            self.trace.record(policy.label(), self.trace.current, 0);
            self.policy = policy;
        }
    }

    fn save_point(&mut self) {
        if !self.paused {
            log!("ERR pause before saving");
            return;
        }
        self.live.duplicate_into(&mut self.mark, &mut self.pool);
        self.history = self.trace;
        self.mark_policy = self.policy;
        log!(
            "MARK tick={} policy={}",
            self.trace.ticks,
            self.policy.label()
        );
        self.show();
    }

    fn restore_point(&mut self) {
        if self.mark.tasks[0].state == State::Off {
            log!("ERR no mark");
            return;
        }
        self.mark.duplicate_into(&mut self.live, &mut self.pool);
        self.seq += 1;
        self.trace = self.history;
        self.policy = self.mark_policy;
        self.paused = true;
        self.active = false;
        self.stop_at = None;
        log!(
            "BACK tick={} policy={}",
            self.trace.ticks,
            self.policy.label()
        );
        self.show();
    }

    fn registers(&self, s: &str) {
        let id = s
            .as_bytes()
            .first()
            .map_or(0, |x| x.to_ascii_uppercase().wrapping_sub(b'A') as usize);
        if let Some(t) = self.live.tasks.get(id).filter(|t| t.state != State::Off) {
            log!(
                "REGS task={} pc={:#x} satp={:#x}",
                name(id),
                t.frame.pc,
                t.frame.satp
            );
            for (i, x) in t.frame.x.iter().enumerate() {
                out!("x{:02}={:#018x} ", i, x);
                if i % 4 == 3 {
                    log!();
                }
            }
        } else {
            log!("ERR no task");
        }
    }

    pub(super) fn command(&mut self, line: &str) {
        let mut words = line.split_ascii_whitespace();
        let cmd = words.next().unwrap_or("");
        let number = |s: Option<&str>, default: usize, lo: usize, hi: usize| {
            s.and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(default)
                .clamp(lo, hi)
        };
        match cmd {
            "help" => {
                log!("u help                  U-mode shell and in-memory files");
                log!("duel [work]             two uncooperative U tasks");
                log!("compare [bg lock due]   branch from the same checkpoint");
                log!("chain [bg lock due]     nested lock donation");
                log!("mix [render rounds]     compare periodic workloads");
                log!("jobs 2 5 3 8 2 10       A/B/C budget-period pairs");
                log!("pilot [tick render]     U-mode planner / trap / timeout");
                log!("service [fault seed]    3 RPCs; fault index 0..3");
                log!("run <policy> [bg lock due]");
                log!("watch [bg lock due]     pause when C holds the lock");
                log!("step [n] [policy] | go [policy] | mark | back | regs <A..D>");
                log!("replay <rr|fixed|pi|edf>");
                log!("trace | mem | clear | halt");
                log!("ureset only resets the U-mode workspace; clear resets both");
            }
            "u" => self.desk.launch(
                &mut self.pool,
                line.trim_start().trim_start_matches('u').trim_start(),
            ),
            "ureset" => {
                self.desk.reset(&mut self.pool);
                log!("DESK_RESET");
            }
            "duel" => {
                let n = number(words.next(), 6, 1, 128);
                self.live.clear(&mut self.pool);
                self.live.duel(&mut self.pool, n);
                self.start(Policy::Round);
            }
            "service" => {
                let fault = number(words.next(), 2, 0, 3);
                let seed = number(words.next(), 7, 0, 99999);
                self.live.clear(&mut self.pool);
                self.live.service(&mut self.pool, fault, seed);
                self.start(Policy::Inherit);
            }
            "jobs" => {
                let specs = [(2, 5), (3, 8), (2, 10)].map(|(work, period)| {
                    (
                        number(words.next(), work, 1, 10),
                        number(words.next(), period, 4, 40),
                    )
                });
                self.live.clear(&mut self.pool);
                self.live.jobs(&mut self.pool, specs, 1);
                self.begin_periodic_comparison();
            }
            "mix" | "pilot" => {
                let pilot = cmd == "pilot";
                if pilot && self.pool.desk.pages == 0 {
                    log!("ERR no user image attached");
                    return;
                }
                let cut = if pilot {
                    number(words.next(), 6, 0, 32)
                } else {
                    0
                };
                let render = number(words.next(), 3, 1, 8);
                let rounds = if pilot {
                    1
                } else {
                    number(words.next(), 1, 1, 4)
                };
                self.live.clear(&mut self.pool);
                self.live.periodic(&mut self.pool, render, rounds);
                if pilot {
                    self.live.scenario = Scenario::Pilot;
                    self.live.cut = cut;
                }
                self.begin_periodic_comparison();
            }
            "run" | "compare" | "chain" | "watch" => {
                let policy = if cmd == "run" {
                    let Some(p) = words.next().and_then(Policy::parse) else {
                        log!("ERR choose rr fixed pi edf");
                        return;
                    };
                    p
                } else if cmd == "watch" {
                    Policy::Fixed
                } else {
                    self.compare = 1;
                    COMPARE[0]
                };
                let bg = number(words.next(), 10, 0, 96);
                let holder = number(words.next(), 2, 1, 96);
                let due = number(words.next(), 10, 1, 256);
                self.live.clear(&mut self.pool);
                self.live
                    .lock_test(&mut self.pool, bg, holder, due, cmd == "chain");
                self.start(policy);
                if cmd == "watch" {
                    self.stop_at = Some(0);
                }
            }
            "step" | "go" => {
                let step = if cmd == "step" {
                    Some(number(words.next(), 1, 1, 512))
                } else {
                    None
                };
                let policy = match words.next() {
                    None => self.policy,
                    Some(label) => {
                        if let Some(p) = Policy::parse(label) {
                            p
                        } else {
                            log!("ERR choose rr fixed pi edf");
                            return;
                        }
                    }
                };
                self.resume(step, policy);
            }
            "mark" => self.save_point(),
            "back" => self.restore_point(),
            "regs" => self.registers(words.next().unwrap_or("A")),
            "replay" => {
                if self.saved.tasks[0].state == State::Off {
                    log!("ERR no checkpoint");
                    return;
                }
                if let Some(p) = words.next().and_then(Policy::parse) {
                    self.replay(p);
                } else {
                    log!("ERR choose rr fixed pi edf");
                }
            }
            "trace" if self.live.tasks[0].state != State::Off => self.show(),
            "mem" => log!(
                "MEM used={} peak={} capacity={} page={}",
                self.pool.used,
                self.pool.peak,
                self.pool.capacity,
                memory::PAGE
            ),
            "clear" => {
                self.live.clear(&mut self.pool);
                self.saved.clear(&mut self.pool);
                self.mark.clear(&mut self.pool);
                self.desk.reset(&mut self.pool);
                self.paused = false;
                self.stop_at = None;
                log!("CLEARED used={}", self.pool.used);
            }
            "halt" => {
                log!("HALT");
                uart::poweroff(0);
            }
            _ => log!("ERR type help"),
        }
    }

    fn begin_periodic_comparison(&mut self) {
        self.live.duplicate_into(&mut self.saved, &mut self.pool);
        self.compare = 1;
        self.start(COMPARE[0]);
        self.trace.record("fork", IDLE, IDLE);
    }
}
