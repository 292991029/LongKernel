//! Worker-side calls. Kernel objects are local to the scheduled group.
use crate::{
    group::{bit, Output, LOCKS, OUT},
    respond,
    trace::Record,
    Core,
};
use lk::{err, event, op, policy, state, Reply};

impl Core {
    fn wake(&mut self, tid: usize, out: Reply, r: &mut Record) {
        let t = &mut self.group.tasks[tid];
        t.state = state::READY;
        t.object = 0;
        respond(&mut t.frame, out);
        r.wake |= bit(tid);
        self.versions.edge(r.actor, tid);
    }

    fn release_lock(&mut self, k: usize, r: &mut Record) {
        let pick = match r.policy {
            policy::FOLLOW | policy::ONCE => policy::PI,
            p => p,
        };
        let ranks = self.group.ranks(pick);
        let next = (1..=self.group.count)
            .filter(|&id| {
                let t = &self.group.tasks[id];
                t.state == state::BLOCKED && t.object == k
            })
            .min_by_key(|&id| (ranks[id].0, id))
            .unwrap_or(0);
        self.group.owners[k] = next;
        if next != 0 {
            self.wake(next, Reply::one(k), r);
            self.versions.lock_acquire(k, next);
            self.group.sync_lock_acquire(k, next);
            r.peer = next;
        }
    }

    pub fn finish_task(&mut self, tid: usize, st: usize, result: usize, r: &mut Record) {
        let t = &mut self.group.tasks[tid];
        t.state = st;
        t.value = result;
        t.object = 0;
        for k in 0..LOCKS {
            if self.group.owners[k] == tid {
                self.group.sync_lock_release(k, tid);
                self.versions.lock_release(k, tid, &self.group.lock_vc[k]);
                self.release_lock(k, r);
            }
        }
        for i in 1..=self.group.count {
            let t = &self.group.tasks[i];
            if matches!(t.state, state::SEND | state::REPLY) && t.object == tid {
                self.group.sync_edge(tid, i);
                self.wake(i, Reply::error(err::PEER), r);
            }
        }
    }

    pub fn worker_call(&mut self, tid: usize, r: &mut Record) -> Reply {
        let t = &mut self.group.tasks[tid];
        let op = t.frame.x[17];
        let obj = t.frame.x[10];
        let word = t.frame.x[11];
        let tag = t.frame.x[12];
        t.frame.pc += 4;
        r.event = event::OTHER;
        r.object = op;
        match op {
            op::WHO | op::INFO | op::LIMITS => self.info(op, tid, obj),
            op::EXIT => {
                r.event = event::EXIT;
                r.object = obj;
                self.finish_task(tid, state::DONE, obj, r);
                Reply::OK
            }
            op::YIELD => {
                r.event = event::YIELD;
                r.object = 0;
                Reply::OK
            }
            op::LOCK | op::UNLOCK => {
                if obj >= LOCKS {
                    return Reply::error(err::ARG);
                }
                let owner = self.group.owners[obj];
                r.object = obj;
                if op == op::UNLOCK {
                    if owner != tid {
                        return Reply::error(err::STATE);
                    }
                    r.event = event::UNLOCK;
                    self.group.sync_lock_release(obj, tid);
                    self.versions
                        .lock_release(obj, tid, &self.group.lock_vc[obj]);
                    self.release_lock(obj, r);
                } else if owner == 0 {
                    r.event = event::LOCK;
                    self.versions.lock_acquire(obj, tid);
                    self.group.sync_lock_acquire(obj, tid);
                    self.group.owners[obj] = tid;
                } else if owner == tid {
                    return Reply::error(err::CYCLE);
                } else {
                    r.event = event::WAIT;
                    r.peer = owner;
                    self.versions.edge(owner, tid);
                    t.state = state::BLOCKED;
                    t.object = obj;
                }
                Reply::one(obj)
            }
            op::CALL => {
                if !self.group.valid(obj) || obj == tid {
                    return Reply::error(err::ARG);
                }
                let to = self.group.tasks[obj].state;
                if matches!(to, state::DONE | state::FAULT) {
                    self.versions.edge(obj, tid);
                    return Reply::error(err::PEER);
                }
                r.event = event::CALL;
                r.object = obj;
                r.peer = obj;
                let t = &mut self.group.tasks[tid];
                t.object = obj;
                t.value = word;
                t.tag = tag;
                if to == state::RECV {
                    t.state = state::REPLY;
                    self.group.sync_edge(tid, obj);
                    self.wake(obj, Reply::data(tid, word, tag, 0, 0, 0), r);
                } else {
                    t.state = state::SEND;
                }
                Reply::OK
            }
            op::RECV => {
                r.event = event::RECV;
                r.object = 0;
                if let Some(client) = (1..=self.group.count).find(|&other| {
                    let t = &self.group.tasks[other];
                    t.state == state::SEND && t.object == tid
                }) {
                    let from = &mut self.group.tasks[client];
                    from.state = state::REPLY;
                    let (val, tg) = (from.value, from.tag);
                    self.versions.edge(client, tid);
                    self.group.sync_edge(client, tid);
                    r.object = client;
                    r.peer = client;
                    Reply::data(client, val, tg, 0, 0, 0)
                } else {
                    self.group.tasks[tid].state = state::RECV;
                    Reply::OK
                }
            }
            op::REPLY => {
                if !self.group.valid(obj) {
                    return Reply::error(err::ARG);
                }
                let dest = &self.group.tasks[obj];
                if dest.state != state::REPLY || dest.object != tid {
                    return Reply::error(err::STATE);
                }
                self.group.sync_edge(tid, obj);
                self.wake(obj, Reply::data(tid, word, tag, 0, 0, 0), r);
                r.event = event::REPLY;
                r.peer = obj;
                r.object = obj;
                Reply::OK
            }
            op::EMIT => {
                if t.nout == OUT {
                    return Reply::error(err::FULL);
                }
                self.output_serial += 1;
                t.pending[t.nout] = Output {
                    serial: self.output_serial,
                    value: obj,
                    tag: word,
                };
                t.nout += 1;
                r.event = event::EMIT;
                // The payload stays private until the controller commits it.
                r.object = word;
                Reply::one(t.nout)
            }
            _ => Reply::error(err::NOSYS),
        }
    }
}
