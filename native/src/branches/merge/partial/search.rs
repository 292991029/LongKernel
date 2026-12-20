//! Enumerate orders of whole sources. Each trial still computes its own
//! causal cut *inside* each source. A priority mask alone misses e.g. CBA.
use super::{Report, CAP};
use crate::Core;
use lk::merge as m;

pub(super) type Order = [u8; CAP];
pub(super) const MAX: usize = 1 << CAP;
const EXACT: usize = 5;
const _: () = assert!(CAP == 8 && MAX >= 121);

// A fork family may consist entirely of copies of one stopped execution.
// Ignore head IDs: CREATE records have distinct heads, while START can
// change a task without a new head. Require equal eligibility, membership
// and the same order at every remaining journal entry. In that case every
// order selects the same work, so give the first (lowest) ID the credit.
fn identical(k: &Core, r: &Report) -> bool {
    let tab = &k.branches;
    let rows = &r.sources[..r.count];
    let a = rows[0];
    let first = &tab.slots()[a.slot];
    let mut tips = a.tip();
    for row in &rows[1..] {
        let slot = &tab.slots()[row.slot];
        if row.reasons != a.reasons
            || slot.state() != first.state()
            || slot.group.disk.pending_len != first.group.disk.pending_len
        {
            return false;
        }
        tips |= row.tip();
    }
    let j = tab.journal.as_deref().unwrap();
    for (id, entry) in j.entries[..j.len].iter().enumerate() {
        let present = entry.seen & tips;
        if present == 0 {
            continue;
        }
        if present != tips {
            return false;
        }
        if id >= j.base {
            let positions = &j.images[id].at;
            if rows[1..]
                .iter()
                .any(|s| positions[s.slot] != positions[a.slot])
            {
                return false;
            }
        }
    }
    true
}

pub(super) fn trials(k: &Core, r: &Report) -> usize {
    if r.flags & m::BEST == 0 || r.count <= 1 || identical(k, r) {
        1
    } else if r.count <= EXACT {
        // The ordinary topological order gets first refusal on ties.
        1 + (1..=r.count).product::<usize>()
    } else {
        1 << r.count
    }
}
pub(super) fn order(r: &Report, attempt: usize) -> (Order, usize) {
    let mut ids = [0; CAP];
    let all = (1 << r.count) - 1;
    if attempt != 0 && r.count <= EXACT {
        // Mixed-radix digits select one of the remaining rows at each
        // position. This visits every permutation without recursion.
        let mut code = attempt - 1;
        for (i, slot) in ids[..r.count].iter_mut().enumerate() {
            *slot = i as u8;
        }
        for i in 0..r.count {
            let remaining = r.count - i;
            ids.swap(i, i + code % remaining);
            code /= remaining;
        }
        return (ids, 0);
    }
    if attempt == all {
        for (i, slot) in ids[..r.count].iter_mut().enumerate() {
            *slot = (r.count - 1 - i) as u8;
        }
        return (ids, 0);
    }
    let preferred = all - attempt;
    let mut left = all;
    let mut cycle = 0;
    for slot in &mut ids[..r.count] {
        let options = if left & preferred != 0 {
            left & preferred
        } else {
            left
        };
        let mut next = options;
        if r.flags & m::SERIAL != 0 {
            for (i, s) in r.sources[..r.count].iter().enumerate() {
                if s.prior & options != 0 {
                    next &= !(1 << i);
                }
            }
        }
        if next == 0 {
            next = options;
            cycle = m::CYCLE;
        }
        let i = next.trailing_zeros() as usize;
        left &= !(1 << i);
        *slot = i as u8;
    }
    (ids, cycle)
}
