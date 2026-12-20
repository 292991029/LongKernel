//! Bounded dispatch post-images for causal cuts. No retained task, shared,
//! history or block frame references. Dropping a tip recycles whole chains.
use super::journal::{Delta, TIPS};
use crate::{
    arch::Frame,
    group::{Clock, Group, Output, Task, LOCKS, OUT},
    history::Access,
    memory::{Pages, Pool, Vm, PAGE, SLOTS},
    trace::Record,
    virtio::SECTOR,
};
use lk::{event, state};

const CHUNK: usize = 64;
const WORDS: usize = CHUNK / 8;
type Page = [u64; PAGE / 8];
const _: () = assert!(PAGE.is_multiple_of(CHUNK) && PAGE * SLOTS / CHUNK <= u16::MAX as usize);
pub(super) const OPERATIONS: usize = 32768;
pub(super) const PATCHES: usize = 16384;
pub(super) const CONTEXTS: usize = 1024;

#[derive(Clone, Copy)]
struct Link<T> {
    next: u16,
    item: T,
}

#[derive(Clone, Copy)]
struct Chain {
    first: u16,
    last: u16,
}

impl Chain {
    const EMPTY: Self = Self { first: 0, last: 0 };
}

// Zero is the end marker. Recycled chains return to the free list in O(1).
struct Arena<T, const LEN: usize> {
    slots: [Link<T>; LEN],
    high: u16,
    free: u16,
}

impl<T: Copy, const LEN: usize> Arena<T, LEN> {
    const fn new(empty: T) -> Self {
        assert!(LEN <= u16::MAX as usize);
        Self {
            slots: [Link {
                next: 0,
                item: empty,
            }; LEN],
            high: 0,
            free: 0,
        }
    }
    fn push(&mut self, list: &mut Chain, item: T) -> bool {
        let i = if self.free != 0 {
            let i = self.free;
            self.free = self.slots[i as usize - 1].next;
            i
        } else if (self.high as usize) < LEN {
            self.high += 1;
            self.high
        } else {
            return false;
        };
        self.slots[i as usize - 1] = Link { next: 0, item };
        if list.last == 0 {
            list.first = i;
        } else {
            self.slots[list.last as usize - 1].next = i;
        }
        list.last = i;
        true
    }
    fn release(&mut self, list: Chain) {
        if list.last != 0 {
            self.slots[list.last as usize - 1].next = self.free;
            self.free = list.first;
        }
    }
    fn items(&self, list: Chain) -> impl Iterator<Item = &T> {
        let mut next = list.first;
        core::iter::from_fn(move || {
            if next == 0 {
                return None;
            }
            let entry = &self.slots[next as usize - 1];
            next = entry.next;
            Some(&entry.item)
        })
    }
}

// Offsets only address the shared mapping. Keep a complete RV64 access
// (including acquire/release) in 12 bytes instead of retaining two usize
// fields and padding in every one of the 32K log entries.
const _: () = assert!(PAGE * lk::SHARED_PAGES <= u16::MAX as usize + 1);
#[derive(Clone, Copy)]
pub(super) struct Op {
    offset: u16,
    width: u8,
    flags: u8,
    pub value: [u8; 8],
}
impl Op {
    const READ: u8 = 1;
    const WRITE: u8 = 2;
    const ATOMIC: u8 = 4;
    const AQ: u8 = 8;
    const RL: u8 = 16;
    const EMPTY: Self = Self {
        offset: 0,
        width: 0,
        flags: 0,
        value: [0; 8],
    };
    pub fn access(&self) -> Access {
        Access {
            offset: self.offset as usize,
            width: self.width as usize,
            read: self.flags & Self::READ != 0,
            write: self.flags & Self::WRITE != 0,
            atomic: self.flags & Self::ATOMIC != 0,
            aq: self.flags & Self::AQ != 0,
            rl: self.flags & Self::RL != 0,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SavedTask {
    frame: Frame,
    image: usize,
    launch: [usize; 2],
    state: usize,
    priority: usize,
    deadline: usize,
    cpu: usize,
    quanta: usize,
    remaining: usize,
    object: usize,
    value: usize,
    tag: usize,
    pending: [Output; OUT],
    nout: usize,
}
impl SavedTask {
    const EMPTY: Self = Self {
        frame: Frame::EMPTY,
        image: 0,
        launch: [0; 2],
        state: state::EMPTY,
        priority: 0,
        deadline: 0,
        cpu: 0,
        quanta: 0,
        remaining: 0,
        object: 0,
        value: 0,
        tag: 0,
        pending: [Output::EMPTY; OUT],
        nout: 0,
    };
    fn from_task(t: &Task) -> Self {
        Self {
            frame: t.frame,
            image: t.image,
            launch: t.launch,
            state: t.state,
            priority: t.priority,
            deadline: t.deadline,
            cpu: t.cpu,
            quanta: t.quanta,
            remaining: t.remaining,
            object: t.object,
            value: t.value,
            tag: t.tag,
            pending: t.pending,
            nout: t.nout,
        }
    }
    pub fn into_task(self, pages: Pages) -> Task {
        Task {
            frame: self.frame,
            image: self.image,
            launch: self.launch,
            pages,
            state: self.state,
            priority: self.priority,
            deadline: self.deadline,
            cpu: self.cpu,
            quanta: self.quanta,
            remaining: self.remaining,
            object: self.object,
            value: self.value,
            tag: self.tag,
            pending: self.pending,
            nout: self.nout,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Context {
    pub tid: usize,
    pub task: SavedTask,
    pub vc: Clock,
}
impl Context {
    const EMPTY: Self = Self {
        tid: 0,
        task: SavedTask::EMPTY,
        vc: [0; crate::N + 1],
    };
}

// Structure-of-arrays layout removes 12 bytes of alignment padding per patch
// slot (192 KiB saved across 16,384 slots).
struct PatchArena {
    next: [u16; PATCHES],
    chunk: [u16; PATCHES],
    data: [[u64; WORDS]; PATCHES],
    high: u16,
    free: u16,
}

impl PatchArena {
    const EMPTY: Self = Self {
        next: [0; PATCHES],
        chunk: [0; PATCHES],
        data: [[0; WORDS]; PATCHES],
        high: 0,
        free: 0,
    };
    fn push(&mut self, list: &mut Chain, chunk: u16, data: [u64; WORDS]) -> bool {
        let i = if self.free != 0 {
            let i = self.free;
            self.free = self.next[i as usize - 1];
            i
        } else if (self.high as usize) < PATCHES {
            self.high += 1;
            self.high
        } else {
            return false;
        };
        let slot = i as usize - 1;
        self.next[slot] = 0;
        self.chunk[slot] = chunk;
        self.data[slot] = data;
        if list.last == 0 {
            list.first = i;
        } else {
            self.next[list.last as usize - 1] = i;
        }
        list.last = i;
        true
    }
    fn extend(&mut self, head: &mut Chain, tail: Chain) {
        if head.first == 0 {
            *head = tail;
        } else if tail.first != 0 {
            self.next[head.last as usize - 1] = tail.first;
            head.last = tail.last;
        }
    }
    fn release(&mut self, list: Chain) {
        if list.last != 0 {
            self.next[list.last as usize - 1] = self.free;
            self.free = list.first;
        }
    }
    fn items(&self, list: Chain) -> impl Iterator<Item = (u16, &[u64; WORDS])> {
        let mut next = list.first;
        core::iter::from_fn(move || {
            if next == 0 {
                return None;
            }
            let slot = next as usize - 1;
            next = self.next[slot];
            Some((self.chunk[slot], &self.data[slot]))
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Image {
    pub at: [u64; TIPS],
    pub seq: usize,
    pub event: usize,
    pub actor: usize,
    pub object: usize,
    pub locks: [Clock; LOCKS],
    pub owners: [usize; LOCKS],
    pub sector: [u8; SECTOR],
    pub pending: u8,
    pub continued: bool,
    pub lost: bool,
    ops: Chain,
    tasks: Chain,
    patches: Chain,
}
impl Image {
    pub const EMPTY: Self = Self {
        at: [0; TIPS],
        seq: 0,
        event: 0,
        actor: 0,
        object: 0,
        locks: [[0; crate::N + 1]; LOCKS],
        owners: [0; LOCKS],
        sector: [0; SECTOR],
        pending: 0,
        continued: false,
        lost: false,
        ops: Chain::EMPTY,
        tasks: Chain::EMPTY,
        patches: Chain::EMPTY,
    };
}

pub(super) struct Store {
    ops: Arena<Op, OPERATIONS>,
    tasks: Arena<Context, CONTEXTS>,
    patches: PatchArena,
    original: [usize; SLOTS],
    scratch: [Page; SLOTS],
}

impl Store {
    pub const EMPTY: Self = Self {
        ops: Arena::new(Op::EMPTY),
        tasks: Arena::new(Context::EMPTY),
        patches: PatchArena::EMPTY,
        original: [0; SLOTS],
        scratch: [[0; PAGE / 8]; SLOTS],
    };
    fn recycle(&mut self, image: &mut Image) {
        self.ops
            .release(core::mem::replace(&mut image.ops, Chain::EMPTY));
        self.tasks
            .release(core::mem::replace(&mut image.tasks, Chain::EMPTY));
        self.patches
            .release(core::mem::replace(&mut image.patches, Chain::EMPTY));
    }
    pub fn release(&mut self, image: &mut Image) {
        self.recycle(image);
        *image = Image::EMPTY;
    }
    // Consecutive private-only timer stops or yields by one task have
    // no conflict boundary between them. Keep the final registers, ordered
    // private chunks and original accumulated charge, with no extra context.
    pub fn combine(&mut self, previous: &mut Image, current: Image) {
        self.tasks.release(previous.tasks);
        let mut patches = previous.patches;
        self.patches.extend(&mut patches, current.patches);
        *previous = Image { patches, ..current };
    }
}
impl Image {
    pub fn quiet(&self) -> bool {
        !self.lost
            && matches!(self.event, event::YIELD | event::TIMER | event::LIMIT)
            && self.ops.first == 0
    }
}
impl Store {
    // A shared page stays alive through the dispatch even on a COW fault.
    // The only private pages worth copying up front are already writable.
    // No other group can run on the controller hart between begin and end.
    pub fn begin(&mut self, g: &Group, pool: &Pool, id: usize) {
        self.original = g.tasks[id].pages.frames();
        for (index, pa) in self.original.iter_mut().enumerate() {
            if *pa != 0 && pool.refs(*pa) == 1 {
                self.scratch[index].copy_from_slice(unsafe { &*(*pa as *const Page) });
                *pa = 0;
            }
        }
    }
    pub fn shared(&mut self, im: &mut Image, g: &Group, a: Access) {
        if im.lost {
            return;
        }
        let mut op = Op {
            offset: a.offset as u16,
            width: a.width as u8,
            flags: ((a.read as u8) * Op::READ)
                | ((a.write as u8) * Op::WRITE)
                | ((a.atomic as u8) * Op::ATOMIC)
                | ((a.aq as u8) * Op::AQ)
                | ((a.rl as u8) * Op::RL),
            value: [0; 8],
        };
        if a.write {
            Vm::read_shared_bytes(&g.shared, a.offset, &mut op.value[..a.width]);
        }
        im.lost = !self.ops.push(&mut im.ops, op);
    }

    fn patches(&mut self, im: &mut Image, task: &Task) {
        for (index, now) in task.pages.frames().into_iter().enumerate() {
            let old = self.original[index];
            if now == 0 || now == old {
                continue;
            }
            let before = if old == 0 {
                &self.scratch[index]
            } else {
                // A COW source retains at least one other live owner.
                unsafe { &*(old as *const Page) }
            };
            let after = unsafe { &*(now as *const Page) };
            for (n, (a, b)) in before
                .as_chunks::<WORDS>()
                .0
                .iter()
                .zip(after.as_chunks::<WORDS>().0)
                .enumerate()
            {
                // RV64 has aligned word loads. A bytewise memcmp of a
                // nearly identical page can consume a whole short time slice.
                let diff = a.iter().zip(b).fold(0u64, |d, (&x, &y)| d | (x ^ y));
                if diff != 0
                    && !self
                        .patches
                        .push(&mut im.patches, (index * (PAGE / CHUNK) + n) as u16, *b)
                {
                    im.lost = true;
                    return;
                }
            }
        }
    }

    pub fn end(&mut self, im: &mut Image, g: &Group, r: &Record, d: &Delta, seq: usize) {
        im.seq = seq;
        im.event = r.event;
        im.actor = r.actor;
        im.object = r.object;
        im.pending = g.disk.pending_len;
        if r.event == event::BLK_WRITE {
            im.sector = *g.disk.pending_data(im.pending as usize - 1);
        }
        if d.locks != 0 {
            im.locks = g.lock_vc;
            im.owners = g.owners;
        }
        if im.lost {
            self.recycle(im);
            return;
        }
        self.patches(im, &g.tasks[r.actor]);
        let mut tasks = d.tasks;
        while tasks != 0 {
            let tid = tasks.trailing_zeros() as usize + 1;
            tasks &= tasks - 1;
            if !self.tasks.push(
                &mut im.tasks,
                Context {
                    tid,
                    task: SavedTask::from_task(&g.tasks[tid]),
                    vc: g.vc[tid],
                },
            ) {
                im.lost = true;
                break;
            }
        }
        if im.lost {
            self.recycle(im);
        }
    }
    pub fn accesses(&self, im: &Image) -> impl Iterator<Item = &Op> {
        self.ops.items(im.ops)
    }
    pub fn contexts(&self, im: &Image) -> impl Iterator<Item = &Context> {
        self.tasks.items(im.tasks)
    }
    pub fn write_private(&self, im: &Image, pool: &mut Pool, pages: &mut Pages) {
        for (chunk, data) in self.patches.items(im.patches) {
            pages.apply_patch(pool, chunk as usize * CHUNK, data);
        }
    }
}
