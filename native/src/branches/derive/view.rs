//! Persistent copy of the last decision. Never dereference old journal
//! indices from DERIVE_INFO after a DROP, COMMIT or unrelated merge.
use super::{d, err, Engine, Reply, Table, ROOT};

impl Engine {
    pub(super) fn summary(&self) -> Reply {
        Reply::data(
            self.status,
            self.target,
            self.tasks,
            self.reused,
            self.steps,
            self.reason,
        )
    }
    fn read(&self, part: usize, i: usize) -> Reply {
        if self.status == 0 {
            return Reply::error(err::NOENT);
        }
        let g = self.goal;
        match part {
            d::SUMMARY => self.summary(),
            d::REQUEST => Reply::data(
                g.source,
                g.kind,
                g.key,
                g.detail,
                self.source.head,
                self.main_head,
            ),
            d::TOTAL => Reply::data(
                self.len,
                self.selected,
                self.len - self.selected,
                self.redone,
                self.outputs,
                if self.status == d::REFUSED && self.cursor < self.len {
                    self.cursor
                } else {
                    ROOT as usize
                },
            ),
            d::WORK => {
                let mut reuse = 0;
                let mut redo = 0;
                let mut skip = 0;
                let mut saved = 0;
                let mut starts = 0;
                let mut covered = 0;
                for r in &self.rows[..self.len] {
                    match r.action as usize {
                        d::REUSED => {
                            reuse |= 1u8 << (r.actor - 1);
                            saved += r.dispatches as usize;
                        }
                        d::REDONE => redo |= 1u8 << (r.actor - 1),
                        d::OMITTED => skip |= r.tasks,
                        d::STARTED => starts += 1,
                        d::COVERED => covered += 1,
                        _ => {}
                    }
                }
                Reply::data(
                    reuse as usize,
                    redo as usize,
                    skip as usize,
                    saved,
                    starts,
                    covered,
                )
            }
            d::COST => Reply::data(
                g.steps,
                g.us,
                self.steps,
                self.ticks,
                self.pages,
                self.outputs,
            ),
            d::REPLANS => Reply::data(
                self.replans,
                d::MAX_REPLANS,
                if self.replans == 0 {
                    self.tasks
                } else {
                    self.changes[0].before
                },
                self.tasks,
                if self.replans == 0 {
                    0
                } else {
                    self.changes[self.replans - 1].steps
                },
                0,
            ),
            d::REVISION => {
                if i >= self.replans {
                    return Reply::error(err::NOENT);
                }
                let c = &self.changes[i];
                Reply::data(c.start, c.end, c.before, c.after, c.removed, c.added)
            }
            d::ROW | d::LINK | d::DETAIL => {
                if i >= self.len {
                    return Reply::error(err::NOENT);
                }
                let r = self.rows[i];
                match part {
                    d::ROW => Reply::data(
                        r.action as usize,
                        r.actor as usize,
                        r.event as usize,
                        r.seq,
                        r.tasks as usize,
                        r.dispatches as usize,
                    ),
                    d::LINK => Reply::data(
                        if r.next == 0 || r.next == ROOT {
                            ROOT as usize
                        } else {
                            r.next as usize - 1
                        },
                        r.via as usize,
                        r.resource,
                        usize::from(r.next == ROOT),
                        r.produced,
                        r.steps as usize,
                    ),
                    _ => Reply::data(
                        r.reason as usize,
                        r.address,
                        r.old as usize,
                        r.new as usize,
                        r.produced,
                        r.steps as usize,
                    ),
                }
            }
            _ => Reply::error(err::ARG),
        }
    }
}

impl Table {
    pub fn derive_info(&self, part: usize, i: usize) -> Reply {
        self.derive.as_deref().unwrap().read(part, i)
    }
}
