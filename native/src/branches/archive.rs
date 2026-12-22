//! Immutable timelines owned by the controller independently of live tips.
//! Owning an observer bit keeps evidence, never a Group or physical frames.
use super::{
    derive::Source,
    images::{AMO_INPUTS, CONTEXTS, OPERATIONS, PATCHES},
    journal::{Journal, HISTORIES, MAIN, TIPS},
    Table,
};
use crate::Core;
use lk::{branch as b, err, history as h, Reply};

#[derive(Clone, Copy)]
pub(super) struct Cost {
    pub rows: usize,
    pub bytes: usize,
    pub ops: usize,
    pub amo: usize,
    pub contexts: usize,
    pub patches: usize,
}
impl Cost {
    const ZERO: Self = Self {
        rows: 0,
        bytes: 0,
        ops: 0,
        amo: 0,
        contexts: 0,
        patches: 0,
    };
    // Preserve room for active work in each arena. Count each distinct
    // journal row once, conservatively including its shared payload.
    const CAP: Self = Self {
        rows: h::MAX_ROWS,
        bytes: 0,
        ops: OPERATIONS / 2,
        amo: AMO_INPUTS / 2,
        contexts: CONTEXTS / 2,
        patches: PATCHES / 2,
    };
    fn fits(self) -> bool {
        self.rows <= Self::CAP.rows
            && self.ops <= Self::CAP.ops
            && self.amo <= Self::CAP.amo
            && self.contexts <= Self::CAP.contexts
            && self.patches <= Self::CAP.patches
    }
    fn add(&mut self, other: Self) {
        self.rows += other.rows;
        self.bytes += other.bytes;
        self.ops += other.ops;
        self.amo += other.amo;
        self.contexts += other.contexts;
        self.patches += other.patches;
    }
    fn reply(self) -> Reply {
        Reply::data(
            self.rows,
            self.bytes,
            self.ops,
            self.amo,
            self.contexts,
            self.patches,
        )
    }
}

#[derive(Clone, Copy)]
struct History {
    id: usize,
    source: usize,
    head: usize,
    count: usize,
    tasks: usize,
    dispatches: usize,
    outputs: usize,
    cost: Cost,
    limits: [usize; 4],
    uses: usize,
    steps: usize,
    builds: usize,
    ticks: usize,
    paused: bool,
}
impl History {
    const EMPTY: Self = Self {
        id: 0,
        source: 0,
        head: 0,
        count: 0,
        tasks: 0,
        dispatches: 0,
        outputs: 0,
        cost: Cost::ZERO,
        limits: [0; 4],
        uses: 0,
        steps: 0,
        builds: 0,
        ticks: 0,
        paused: false,
    };
    fn state(&self) -> usize {
        if self.paused {
            h::PAUSED
        } else if self.uses == self.limits[2] {
            h::LIMITED
        } else {
            h::READY
        }
    }
    fn status(&self) -> Reply {
        Reply::data(
            self.id,
            self.state(),
            self.source,
            self.head,
            self.count,
            self.tasks,
        )
    }
    fn set_limits(&mut self, limits: [usize; 4]) -> bool {
        let [rows, bytes, uses, steps] = limits;
        if rows < self.cost.rows
            || bytes < self.cost.bytes
            || uses < self.uses
            || steps < self.steps
        {
            return false;
        }
        self.limits = limits;
        true
    }
    fn measure(&mut self, j: &Journal, tip: usize) -> Result<(), isize> {
        for (i, e) in j.entries[..j.len].iter().enumerate() {
            if e.seen & tip == 0 {
                continue;
            }
            let im = &j.images[i];
            if i < j.base || e.delta.gap || im.lost {
                return Err(err::STALE);
            }
            self.cost.add(j.data.cost(im));
            self.tasks |= e.delta.tasks;
            self.dispatches += im.dispatches as usize;
            self.outputs += e.delta.outputs;
        }
        if self.cost.rows == 0 {
            return Err(err::STATE);
        }
        Ok(())
    }
}

pub(super) struct Archive {
    slots: [History; h::CAPACITY],
    last: usize,
}
impl Archive {
    pub const EMPTY: Self = Self {
        slots: [History::EMPTY; h::CAPACITY],
        last: h::ID_BIT,
    };
    pub fn clear(&mut self) {
        // Retain the high-water mark even across RESET.
        self.slots.fill(History::EMPTY);
    }
    fn live(&self) -> impl Iterator<Item = &History> {
        self.slots.iter().filter(|r| r.id != 0)
    }
    fn get(&self, id: usize) -> Result<usize, isize> {
        if id <= h::ID_BIT || id > self.last {
            return Err(err::NOENT);
        }
        self.slots.iter().position(|r| r.id == id).ok_or(err::STALE)
    }
    fn pool(j: &Journal, extra: usize) -> Cost {
        let mut cost = Cost::ZERO;
        for (i, e) in j.entries[..j.len].iter().enumerate() {
            if e.seen & (HISTORIES | extra) != 0 {
                cost.add(j.data.cost(&j.images[i]));
            }
        }
        cost
    }
    pub fn source(&self, id: usize, plan: bool) -> Result<Source, isize> {
        let index = self.get(id)?;
        let r = &self.slots[index];
        if !plan && r.state() != h::READY {
            return Err(err::STATE);
        }
        Ok(Source {
            tip: 1 << (TIPS + index),
            head: r.head,
            count: r.count,
            limited: false,
            remaining: r.limits[3] - r.steps,
        })
    }
    pub fn charge(&mut self, tip: usize, steps: usize, ticks: usize, built: bool) {
        let r = &mut self.slots[tip.trailing_zeros() as usize - TIPS];
        r.uses += 1;
        r.steps += steps;
        r.ticks = r.ticks.saturating_add(ticks);
        r.builds += built as usize;
        debug_assert!(r.uses <= r.limits[2] && r.steps <= r.limits[3]);
    }
}

impl Core {
    pub fn history_create(&mut self, x: [usize; 6]) -> Reply {
        let [source, rows, bytes, uses, steps, flags] = x;
        if flags == h::MEASURE {
            if rows | bytes | uses | steps != 0 {
                return Reply::error(err::ARG);
            }
        } else if flags & !h::SUSPEND != 0 {
            return Reply::error(err::ARG);
        }
        let tab = &mut self.branches;
        let (tip, g) = if source == 0 {
            (MAIN, &self.group)
        } else {
            let i = match tab.get(source) {
                Ok(i) => i,
                Err(e) => return Reply::error(e),
            };
            let s = &tab.slots()[i];
            if s.state() == b::LIMITED {
                return Reply::error(err::STATE);
            }
            (1 << i, &s.group)
        };
        let mut r = History {
            source,
            head: g.head,
            count: g.count,
            paused: flags == h::SUSPEND,
            ..History::EMPTY
        };
        let j = tab.journal.as_deref().unwrap();
        if let Err(e) = r.measure(j, tip) {
            return Reply::error(e);
        }
        if flags == h::MEASURE {
            return Reply::data(
                r.cost.rows,
                r.cost.bytes,
                r.dispatches,
                r.tasks,
                r.outputs,
                r.head,
            );
        }
        if !r.set_limits([rows, bytes, uses, steps]) {
            return Reply::error(err::RANGE);
        }
        let a = tab.archive.as_deref_mut().unwrap();
        let Some(i) = a.slots.iter().position(|s| s.id == 0) else {
            return Reply::error(err::FULL);
        };
        let Some(id) = a.last.checked_add(1) else {
            return Reply::error(err::FULL);
        };
        if !Archive::pool(j, tip).fits() {
            return Reply::error(err::FULL);
        }
        // Every fallible check precedes pinning and issuing the identity.
        a.last = id;
        r.id = id;
        a.slots[i] = r;
        tab.book().pin(tip, i);
        r.status()
    }
}

impl Table {
    pub fn history_info(&self, x: [usize; 6]) -> Reply {
        let [id, part, index, _, _, _] = x;
        let a = self.archive.as_deref().unwrap();
        let j = self.journal.as_deref().unwrap();
        if id == 0 {
            return match part {
                h::STATS => {
                    let pool = Archive::pool(j, 0);
                    Reply::data(
                        a.live().count(),
                        h::CAPACITY,
                        pool.rows,
                        h::MAX_ROWS,
                        a.last - h::ID_BIT,
                        a.live().map(|r| r.cost.bytes).sum(),
                    )
                }
                h::LIST => a
                    .live()
                    .nth(index)
                    .map_or(Reply::error(err::NOENT), History::status),
                h::POOL => Archive::pool(j, 0).reply(),
                h::CAP => Cost::CAP.reply(),
                _ => Reply::error(err::ARG),
            };
        }
        let slot = match a.get(id) {
            Ok(i) => i,
            Err(e) => return Reply::error(e),
        };
        let r = &a.slots[slot];
        match part {
            h::STATUS => r.status(),
            h::LIMITS => Reply::data(r.limits[0], r.limits[1], r.limits[2], r.limits[3], 0, 0),
            h::USAGE => Reply::data(
                r.cost.rows,
                r.cost.bytes,
                r.uses,
                r.steps,
                r.builds,
                r.ticks,
            ),
            h::COST => r.cost.reply(),
            h::ROW => {
                if index >= r.cost.rows {
                    return Reply::error(err::NOENT);
                }
                let tip = 1 << (TIPS + slot);
                let i = j.order(tip, 0).items().nth(index).unwrap();
                let im = &j.images[i];
                Reply::data(
                    im.actor,
                    im.event,
                    im.seq,
                    j.entries[i].delta.tasks,
                    im.dispatches as usize,
                    im.object,
                )
            }
            _ => Reply::error(err::ARG),
        }
    }
    pub fn history_ctl(&mut self, x: [usize; 6]) -> Reply {
        let [id, action, rows, bytes, uses, steps] = x;
        let a = self.archive.as_deref_mut().unwrap();
        let slot = match a.get(id) {
            Ok(i) => i,
            Err(e) => return Reply::error(e),
        };
        let r = &mut a.slots[slot];
        if action != h::SET_LIMITS && rows | bytes | uses | steps != 0 {
            return Reply::error(err::ARG);
        }
        match action {
            h::DROP => {
                *r = History::EMPTY;
                let left = a.live().count();
                self.book().rewrite(0, 1 << (TIPS + slot), 0);
                return Reply::one(left);
            }
            h::PAUSE | h::RESUME => {
                if r.paused == (action == h::PAUSE) {
                    return Reply::error(err::STATE);
                }
                r.paused = action == h::PAUSE;
            }
            h::SET_LIMITS => {
                if !r.set_limits([rows, bytes, uses, steps]) {
                    return Reply::error(err::RANGE);
                }
            }
            _ => return Reply::error(err::ARG),
        }
        r.status()
    }
}
