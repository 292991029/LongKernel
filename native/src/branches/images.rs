//! Bounded dispatch post-images for causal cuts. No retained task, shared,
//! history or block frame references. Dropping a tip recycles whole chains.
use super::journal::{Delta, ENTRIES, TIPS};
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
// Only an AMO needs a second value. Exhausting this optional evidence
// forces U-mode execution, without shrinking any existing journal limit.
pub(super) const AMO_INPUTS: usize = 4096;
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

// One payload holds the consumed bytes for a load and the produced
// bytes for a store. AMOs put their extra input in a parallel chain.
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

// A dispatch ends at one syscall, fault or preemption. A successful
// BLK_WRITE cannot also transfer locks. EXIT may transfer all eight.
#[derive(Clone, Copy)]
pub(super) enum Effect {
    None,
    Locks {
        clocks: [Clock; LOCKS],
        owners: [u8; LOCKS],
    },
    Write([u8; SECTOR]),
    Read([u8; SECTOR]),
}
const _: () = assert!(crate::N <= u8::MAX as usize);

#[derive(Clone, Copy)]
pub(super) struct Image {
    pub at: [u64; TIPS],
    // Read-only observers use dense ranks and never append.
    pub frozen: [u16; lk::history::CAPACITY],
    pub seq: usize,
    pub event: usize,
    pub actor: usize,
    pub object: usize,
    pub args: [usize; 3],
    pub policy: u8,
    pub dispatches: u32,
    pub effect: Effect,
    pub pending: u8,
    pub continued: bool,
    pub lost: bool,
    ops: Chain,
    amo_inputs: Chain,
    shared_log: u16,
    tasks: Chain,
    patches: Chain,
}
impl Image {
    pub const EMPTY: Self = Self {
        at: [0; TIPS],
        frozen: [0; lk::history::CAPACITY],
        seq: 0,
        event: 0,
        actor: 0,
        object: 0,
        args: [0; 3],
        policy: 0,
        dispatches: 0,
        effect: Effect::None,
        pending: 0,
        continued: false,
        lost: false,
        ops: Chain::EMPTY,
        amo_inputs: Chain::EMPTY,
        shared_log: 0,
        tasks: Chain::EMPTY,
        patches: Chain::EMPTY,
    };
}

pub(super) struct Store {
    ops: Arena<Op, OPERATIONS>,
    amo_inputs: Arena<[u8; 8], AMO_INPUTS>,
    owners: [u16; ENTRIES],
    tasks: Arena<Context, CONTEXTS>,
    patches: PatchArena,
    original: [usize; SLOTS],
    scratch: [Page; SLOTS],
}

impl Store {
    pub const EMPTY: Self = Self {
        ops: Arena::new(Op::EMPTY),
        amo_inputs: Arena::new([0; 8]),
        owners: [0; ENTRIES],
        tasks: Arena::new(Context::EMPTY),
        patches: PatchArena::EMPTY,
        original: [0; SLOTS],
        scratch: [[0; PAGE / 8]; SLOTS],
    };
    fn recycle(&mut self, image: &mut Image) {
        self.tasks
            .release(core::mem::replace(&mut image.tasks, Chain::EMPTY));
        let ops = core::mem::replace(&mut image.ops, Chain::EMPTY);
        let amo = core::mem::replace(&mut image.amo_inputs, Chain::EMPTY);
        let patches = core::mem::replace(&mut image.patches, Chain::EMPTY);
        if let Some(i) = core::mem::take(&mut image.shared_log).checked_sub(1) {
            let count = &mut self.owners[i as usize];
            *count -= 1;
            if *count != 0 {
                return;
            }
        }
        self.ops.release(ops);
        self.amo_inputs.release(amo);
        self.patches.release(patches);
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
        *previous = Image {
            patches,
            dispatches: previous.dispatches + current.dispatches,
            ..current
        };
    }
}
impl Image {
    pub fn quiet(&self) -> bool {
        !self.lost
            && self.shared_log == 0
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
    pub fn shared(&mut self, im: &mut Image, g: &Group, a: Access, input: [u8; 8]) {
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
            value: input,
        };
        if a.write {
            Vm::read_shared_bytes(&g.shared, a.offset, &mut op.value[..a.width]);
            if a.read {
                // This chain is a prefix. No node can be recycled or
                // become available in the middle of a single dispatch.
                self.amo_inputs.push(&mut im.amo_inputs, input);
            }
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
        im.policy = r.policy as u8;
        im.dispatches = im.dispatches.max(1);
        im.pending = g.disk.pending_len;
        if im.lost {
            self.recycle(im);
            return;
        }
        if r.event == event::BLK_WRITE {
            debug_assert_eq!(d.locks, 0);
            im.effect = Effect::Write(*g.disk.pending_data(im.pending as usize - 1));
        } else if r.event == event::BLK_READ {
            let mut sector = [0; SECTOR];
            g.disk.read(r.object, &mut sector);
            im.effect = Effect::Read(sector);
        } else if d.locks != 0 {
            im.effect = Effect::Locks {
                clocks: g.lock_vc,
                owners: g.owners.map(|tid| tid as u8),
            };
        }
        if im.shared_log == 0 {
            self.patches(im, &g.tasks[r.actor]);
        }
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
    pub fn cost(&self, im: &Image) -> super::archive::Cost {
        let ops = self.accesses(im).count();
        let amo = self.amo_inputs(im).count();
        let contexts = self.contexts(im).count();
        let patches = self.patches.items(im.patches).count();
        let bytes = size_of::<super::journal::Entry>()
            + size_of::<Image>()
            + ops * size_of::<Link<Op>>()
            + amo * size_of::<Link<[u8; 8]>>()
            + contexts * size_of::<Link<Context>>()
            + patches * (CHUNK + 2 * size_of::<u16>());
        super::archive::Cost {
            rows: 1,
            bytes,
            ops,
            amo,
            contexts,
            patches,
        }
    }
    pub fn amo_inputs(&self, im: &Image) -> impl Iterator<Item = &[u8; 8]> {
        self.amo_inputs.items(im.amo_inputs)
    }
    // Share only immutable U-mode work. A derived event has its own
    // identity, contexts, kernel decisions, clocks and membership bits.
    // Each nonempty counter owns at least one image, so a new image
    // always has a free counter when it first shares its log.
    pub fn share_user(&mut self, old: &mut Image, im: &mut Image, d: &mut Delta) {
        if old.shared_log == 0 {
            let i = self.owners.iter().position(|&n| n == 0).unwrap();
            self.owners[i] = 1;
            old.shared_log = i as u16 + 1;
        }
        self.owners[old.shared_log as usize - 1] += 1;
        im.shared_log = old.shared_log;
        im.ops = old.ops;
        im.amo_inputs = old.amo_inputs;
        im.patches = old.patches;
        im.dispatches = old.dispatches;
        im.continued = old.continued;
        for op in self.accesses(old) {
            d.shared(op.access());
        }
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
