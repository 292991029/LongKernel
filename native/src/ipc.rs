//! Worker-side calls. Kernel objects are local to the scheduled group.
use crate::{
    group::{bit, Output, LOCKS, OUT},
    respond,
    trace::Record,
    Core,
};
use lk::{err, event, op, policy, reason, state, Reply};

impl Core {
    fn wake(&mut self, tid: usize, out: Reply, r: &mut Record, why: usize) {
        let t = &mut self.group.tasks[tid];
        t.state = state::READY;
        t.object = 0;
        respond(&mut t.frame, out);
        r.wake |= bit(tid);
        self.versions.edge(r.actor, tid, reason::WAKE | why, 0);
    }

    fn release_lock(&mut self, k: usize, r: &mut Record) {
        let pick = match r.policy {
            policy::FOLLOW | policy::ONCE => policy::PI,
            p => p,
        };
        // The dispatcher has already advanced RR past this actor. Earlier
        // dispatches cannot change that cursor. The lock tracks changes to
        // the waiter set, including waiters added by another branch.
        debug_assert!(pick != policy::RR || self.group.cursor == r.actor % crate::N + 1);
        if let Some(d) = self.branches.record() {
            d.locks |= 1 << k;
            if matches!(pick, policy::PI | policy::EDF) {
                d.handoff(&self.group, k);
            }
        }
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
            self.wake(next, Reply::one(k), r, 0);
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
                self.wake(i, Reply::error(err::PEER), r, reason::PEER);
            }
        }
    }

    pub fn worker_call(&mut self, tid: usize, r: &mut Record) -> Reply {
        let t = &mut self.group.tasks[tid];
        let op = t.frame.x[17];
        let obj = t.frame.x[10];
        let word = t.frame.x[11];
        let tag = t.frame.x[12];
        self.branches.call_args([obj, word, tag]);
        t.frame.pc += 4;
        r.event = event::OTHER;
        r.object = op;
        match op {
            op::WHO | op::INFO | op::LIMITS => {
                if op == op::WHO {
                    if let Some(d) = self.branches.record() {
                        d.call(op, obj, tid, self.group.count);
                    }
                }
                self.info(op, tid, obj)
            }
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
                    if let Some(d) = self.branches.record() {
                        d.call(op, obj, tid, self.group.count);
                    }
                    r.event = event::UNLOCK;
                    self.group.sync_lock_release(obj, tid);
                    self.versions
                        .lock_release(obj, tid, &self.group.lock_vc[obj]);
                    self.release_lock(obj, r);
                } else if owner == 0 {
                    if let Some(d) = self.branches.record() {
                        d.call(op, obj, tid, self.group.count);
                    }
                    r.event = event::LOCK;
                    self.versions.lock_acquire(obj, tid);
                    self.group.sync_lock_acquire(obj, tid);
                    self.group.owners[obj] = tid;
                } else if owner == tid {
                    return Reply::error(err::CYCLE);
                } else {
                    if let Some(d) = self.branches.record() {
                        d.call(op, obj, tid, self.group.count);
                    }
                    r.event = event::WAIT;
                    r.peer = owner;
                    self.versions.edge(owner, tid, reason::WAIT, 1 << obj);
                    t.state = state::BLOCKED;
                    t.object = obj;
                }
                Reply::one(obj)
            }
            op::CALL => {
                if !self.group.valid(obj) || obj == tid {
                    return Reply::error(err::ARG);
                }
                if let Some(d) = self.branches.record() {
                    d.call(op, obj, tid, self.group.count);
                }
                let to = self.group.tasks[obj].state;
                if matches!(to, state::DONE | state::FAULT) {
                    self.versions.edge(obj, tid, reason::PEER, 0);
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
                    self.wake(obj, Reply::data(tid, word, tag, 0, 0, 0), r, reason::RPC);
                } else {
                    t.state = state::SEND;
                }
                Reply::OK
            }
            op::RECV => {
                if let Some(d) = self.branches.record() {
                    d.call(op, obj, tid, self.group.count);
                }
                r.event = event::RECV;
                r.object = 0;
                if let Some(client) = (1..=self.group.count).find(|&other| {
                    let t = &self.group.tasks[other];
                    t.state == state::SEND && t.object == tid
                }) {
                    let from = &mut self.group.tasks[client];
                    from.state = state::REPLY;
                    let (val, tg) = (from.value, from.tag);
                    self.versions.edge(client, tid, reason::RPC, 0);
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
                // A failed reply also observes the destination's state.
                if let Some(d) = self.branches.record() {
                    d.call(op, obj, tid, self.group.count);
                }
                let dest = &self.group.tasks[obj];
                if dest.state != state::REPLY || dest.object != tid {
                    return Reply::error(err::STATE);
                }
                self.group.sync_edge(tid, obj);
                self.wake(obj, Reply::data(tid, word, tag, 0, 0, 0), r, reason::RPC);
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
            op::BLK_READ | op::BLK_WRITE | op::BLK_FLUSH => {
                if !crate::virtio::online() {
                    return Reply::error(err::OFFLINE);
                }
                let mut buf = [0u8; crate::virtio::SECTOR];
                if op == op::BLK_FLUSH {
                    let disk = &mut self.group.disk;
                    let sectors = disk.pending[..disk.pending_len as usize]
                        .iter()
                        .fold(0, |m, &lba| m | 1u16 << lba);
                    if let Some(d) = self.branches.record() {
                        d.queue(
                            self.trace.sequence + 1,
                            &disk.pending[..disk.pending_len as usize],
                            true,
                        );
                    }
                    let n = disk.flush(&mut self.vm.pool);
                    self.versions.disk_access(tid, true, sectors);
                    r.event = event::BLK_FLUSH;
                    r.object = n;
                    Reply::one(n)
                } else if obj >= crate::disk::DISK_BLOCKS {
                    Reply::error(err::RANGE)
                } else if op == op::BLK_READ {
                    let image = self.group.tasks[tid].image;
                    self.group.disk.read(obj, &mut buf);
                    if self
                        .vm
                        .write_task(tid, image, &mut self.group.tasks[tid].pages, word, &buf)
                        .is_none()
                    {
                        return Reply::error(err::RANGE);
                    }
                    self.versions.disk_access(tid, false, 1 << obj);
                    r.event = event::BLK_READ;
                    r.object = obj;
                    Reply::one(crate::virtio::SECTOR)
                } else {
                    if self.vm.read_task(tid, word, &mut buf).is_none() {
                        return Reply::error(err::RANGE);
                    }
                    let prev_len = self.group.disk.pending_len as usize;
                    let prev_pending = self.group.disk.pending;
                    match self.group.disk.write(&mut self.vm.pool, obj, &buf) {
                        Ok(n) => {
                            if let Some(d) = self.branches.record() {
                                d.queue(self.trace.sequence + 1, &prev_pending[..prev_len], false);
                            }
                            self.versions.disk_access(tid, true, 1 << obj);
                            r.event = event::BLK_WRITE;
                            r.object = obj;
                            Reply::one(n)
                        }
                        Err(e) => {
                            // FULL observes queue occupancy, without writing a
                            // sector or extending the batch. An invalid request
                            // above has not observed the queue at all.
                            if e == err::FULL {
                                if let Some(d) = self.branches.record() {
                                    d.queue_full = true;
                                }
                                self.versions.disk_access(tid, false, 0);
                            }
                            Reply::error(e)
                        }
                    }
                }
            }
            _ => Reply::error(err::NOSYS),
        }
    }
}
