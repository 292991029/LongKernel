//! Trap-and-emulate handler for U-mode accesses to `SHARED` (0x401e0000..0x401e2000).
//! Decodes RV64I/RVC loads/stores and RV64A atomics directly against `Group::shared`,
//! tracking word accesses and acquire/release synchronization in the branch history.
use crate::{
    arch::Frame,
    memory::{Vm, PAGE},
    Core,
};
use lk::{SHARED, SHARED_PAGES};

const SHARED_BYTES: usize = SHARED_PAGES * PAGE;

#[derive(Clone, Copy)]
enum AmoOp {
    Swap,
    Add,
    Xor,
    And,
    Or,
    Min,
    Max,
    Minu,
    Maxu,
}

#[derive(Clone, Copy)]
enum Access {
    Load {
        rd: usize,
        width: usize,
        signed: bool,
        ea: usize,
    },
    Store {
        rs2: usize,
        width: usize,
        ea: usize,
    },
    Lr {
        rd: usize,
        width: usize,
        aq: bool,
        rl: bool,
        ea: usize,
    },
    Sc {
        rd: usize,
        rs2: usize,
        width: usize,
        aq: bool,
        rl: bool,
        ea: usize,
    },
    Amo {
        op: AmoOp,
        rd: usize,
        rs2: usize,
        width: usize,
        aq: bool,
        rl: bool,
        ea: usize,
    },
}

impl Access {
    fn ea_width(self) -> (usize, usize) {
        match self {
            Self::Load { ea, width, .. }
            | Self::Store { ea, width, .. }
            | Self::Lr { ea, width, .. }
            | Self::Sc { ea, width, .. }
            | Self::Amo { ea, width, .. } => (ea, width),
        }
    }
}

/// Never read or write `frame.x[0]` — it holds the hart ID for `start.S`.
#[inline]
fn read_reg(frame: &Frame, r: usize) -> usize {
    if r == 0 {
        0
    } else {
        frame.x[r]
    }
}

#[inline]
fn write_reg(frame: &mut Frame, r: usize, v: usize) {
    if r != 0 {
        frame.x[r] = v;
    }
}

fn decode_rvc(insn: u32, frame: &Frame, cause: usize) -> Option<Access> {
    let quad = insn & 3;
    let funct3 = (insn >> 13) & 7;
    match quad {
        0 => {
            let rs1 = 8 + (((insn >> 7) & 7) as usize);
            let reg2 = 8 + (((insn >> 2) & 7) as usize);
            let base = read_reg(frame, rs1);
            match funct3 {
                0b010 if cause == 13 => {
                    let off = (((insn >> 10) & 7) << 3)
                        | (((insn >> 6) & 1) << 2)
                        | (((insn >> 5) & 1) << 6);
                    Some(Access::Load {
                        rd: reg2,
                        width: 4,
                        signed: true,
                        ea: base.wrapping_add(off as usize),
                    })
                }
                0b011 if cause == 13 => {
                    let off = (((insn >> 10) & 7) << 3) | (((insn >> 5) & 3) << 6);
                    Some(Access::Load {
                        rd: reg2,
                        width: 8,
                        signed: false,
                        ea: base.wrapping_add(off as usize),
                    })
                }
                0b110 if cause == 15 => {
                    let off = (((insn >> 10) & 7) << 3)
                        | (((insn >> 6) & 1) << 2)
                        | (((insn >> 5) & 1) << 6);
                    Some(Access::Store {
                        rs2: reg2,
                        width: 4,
                        ea: base.wrapping_add(off as usize),
                    })
                }
                0b111 if cause == 15 => {
                    let off = (((insn >> 10) & 7) << 3) | (((insn >> 5) & 3) << 6);
                    Some(Access::Store {
                        rs2: reg2,
                        width: 8,
                        ea: base.wrapping_add(off as usize),
                    })
                }
                _ => None,
            }
        }
        2 => {
            let sp = read_reg(frame, 2);
            let rd = ((insn >> 7) & 0x1f) as usize;
            let rs2 = ((insn >> 2) & 0x1f) as usize;
            match funct3 {
                0b010 if cause == 13 && rd != 0 => {
                    let off = (((insn >> 12) & 1) << 5)
                        | (((insn >> 4) & 7) << 2)
                        | (((insn >> 2) & 3) << 6);
                    Some(Access::Load {
                        rd,
                        width: 4,
                        signed: true,
                        ea: sp.wrapping_add(off as usize),
                    })
                }
                0b011 if cause == 13 && rd != 0 => {
                    let off = (((insn >> 12) & 1) << 5)
                        | (((insn >> 5) & 3) << 3)
                        | (((insn >> 2) & 7) << 6);
                    Some(Access::Load {
                        rd,
                        width: 8,
                        signed: false,
                        ea: sp.wrapping_add(off as usize),
                    })
                }
                0b110 if cause == 15 => {
                    let off = (((insn >> 9) & 0xf) << 2) | (((insn >> 7) & 3) << 6);
                    Some(Access::Store {
                        rs2,
                        width: 4,
                        ea: sp.wrapping_add(off as usize),
                    })
                }
                0b111 if cause == 15 => {
                    let off = (((insn >> 10) & 7) << 3) | (((insn >> 7) & 7) << 6);
                    Some(Access::Store {
                        rs2,
                        width: 8,
                        ea: sp.wrapping_add(off as usize),
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn decode(insn: u32, len: usize, frame: &Frame, cause: usize) -> Option<Access> {
    if len == 2 {
        return decode_rvc(insn, frame, cause);
    }
    let opcode = insn & 0x7f;
    let rd = ((insn >> 7) & 0x1f) as usize;
    let funct3 = (insn >> 12) & 7;
    let rs1 = ((insn >> 15) & 0x1f) as usize;
    let rs2 = ((insn >> 20) & 0x1f) as usize;
    let base = read_reg(frame, rs1);
    match opcode {
        0x03 if cause == 13 => {
            let imm = ((insn as i32) >> 20) as isize as usize;
            let (width, signed) = match funct3 {
                0 => (1, true),
                1 => (2, true),
                2 => (4, true),
                3 => (8, false),
                4 => (1, false),
                5 => (2, false),
                6 => (4, false),
                _ => return None,
            };
            Some(Access::Load {
                rd,
                width,
                signed,
                ea: base.wrapping_add(imm),
            })
        }
        0x23 if cause == 15 => {
            let imm12 = (((insn >> 25) & 0x7f) << 5) | ((insn >> 7) & 0x1f);
            let imm = (((imm12 as i32) << 20) >> 20) as isize as usize;
            let width = match funct3 {
                0 => 1,
                1 => 2,
                2 => 4,
                3 => 8,
                _ => return None,
            };
            Some(Access::Store {
                rs2,
                width,
                ea: base.wrapping_add(imm),
            })
        }
        0x2f => {
            let width = match funct3 {
                2 => 4,
                3 => 8,
                _ => return None,
            };
            let funct5 = (insn >> 27) & 0x1f;
            let aq = ((insn >> 26) & 1) != 0;
            let rl = ((insn >> 25) & 1) != 0;
            match funct5 {
                0x02 if cause == 13 && rs2 == 0 => Some(Access::Lr {
                    rd,
                    width,
                    aq,
                    rl,
                    ea: base,
                }),
                0x03 if cause == 15 => Some(Access::Sc {
                    rd,
                    rs2,
                    width,
                    aq,
                    rl,
                    ea: base,
                }),
                _ if cause == 15 => {
                    let op = match funct5 {
                        0x01 => AmoOp::Swap,
                        0x00 => AmoOp::Add,
                        0x04 => AmoOp::Xor,
                        0x0c => AmoOp::And,
                        0x08 => AmoOp::Or,
                        0x10 => AmoOp::Min,
                        0x14 => AmoOp::Max,
                        0x18 => AmoOp::Minu,
                        0x1c => AmoOp::Maxu,
                        _ => return None,
                    };
                    Some(Access::Amo {
                        op,
                        rd,
                        rs2,
                        width,
                        aq,
                        rl,
                        ea: base,
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn extend(raw: u64, width: usize, signed: bool) -> u64 {
    if !signed {
        return raw;
    }
    match width {
        1 => raw as i8 as i64 as u64,
        2 => raw as i16 as i64 as u64,
        4 => raw as i32 as i64 as u64,
        _ => raw,
    }
}

fn apply_amo(op: AmoOp, old_raw: u64, rhs: u64, width: usize) -> u64 {
    if width == 4 {
        let a = old_raw as u32;
        let b = rhs as u32;
        let res = match op {
            AmoOp::Swap => b,
            AmoOp::Add => a.wrapping_add(b),
            AmoOp::Xor => a ^ b,
            AmoOp::And => a & b,
            AmoOp::Or => a | b,
            AmoOp::Min => (a as i32).min(b as i32) as u32,
            AmoOp::Max => (a as i32).max(b as i32) as u32,
            AmoOp::Minu => a.min(b),
            AmoOp::Maxu => a.max(b),
        };
        res as u64
    } else {
        match op {
            AmoOp::Swap => rhs,
            AmoOp::Add => old_raw.wrapping_add(rhs),
            AmoOp::Xor => old_raw ^ rhs,
            AmoOp::And => old_raw & rhs,
            AmoOp::Or => old_raw | rhs,
            AmoOp::Min => (old_raw as i64).min(rhs as i64) as u64,
            AmoOp::Max => (old_raw as i64).max(rhs as i64) as u64,
            AmoOp::Minu => old_raw.min(rhs),
            AmoOp::Maxu => old_raw.max(rhs),
        }
    }
}

impl Core {
    pub fn emulate_shared(&mut self, id: usize, cause: usize, addr: usize) -> bool {
        let (image, pc) = {
            let t = &self.group.tasks[id];
            (t.image, t.frame.pc)
        };
        let Some((insn, len)) = self.vm.read_insn(image, pc) else {
            return false;
        };
        let Some(access) = decode(insn, len, &self.group.tasks[id].frame, cause) else {
            return false;
        };
        let (ea, width) = access.ea_width();
        if ea != addr || ea < SHARED {
            return false;
        }
        let offset = ea - SHARED;
        if offset >= SHARED_BYTES || width > SHARED_BYTES - offset {
            return false;
        }
        if matches!(
            access,
            Access::Lr { .. } | Access::Sc { .. } | Access::Amo { .. }
        ) && (ea & (width - 1)) != 0
        {
            return false;
        }

        // LR/SC and RMW need separate semantics. A partial log must never
        // imply that a previous plain store supplied this load.
        if self.run.cfg.infer && !matches!(access, Access::Load { .. } | Access::Store { .. }) {
            self.samples.overflow = true;
        }
        let first_word = offset / 8;
        let last_word = (offset + width - 1) / 8;
        // The quota check and the real access must agree on both halves
        // of an unaligned operation and on acquire/release semantics.
        let (read, write, atomic, aq, rl) = match access {
            Access::Load { .. } => (true, false, false, false, false),
            Access::Store { .. } => (false, true, false, false, false),
            Access::Lr { aq, rl, .. } => (true, false, true, aq, rl),
            Access::Sc { aq, rl, .. } => (false, true, true, aq, rl),
            Access::Amo { aq, rl, .. } => (true, true, true, aq, rl),
        };
        let effect = crate::history::Access {
            offset,
            width,
            read,
            write,
            atomic,
            aq,
            rl,
        };
        let failed_sc = matches!(access, Access::Sc { .. })
            && (self.group.lr_owner as usize != id
                || self.group.lr_offset as usize != offset
                || self.group.lr_width as usize != width);
        if !failed_sc && self.branches.meter.id != 0 {
            let pool = &self.vm.pool;
            let mut n = self.history.reserve_cost(pool, &self.group, id, effect);
            if write {
                n += self.group.shared.frames[offset / PAGE..=(offset + width - 1) / PAGE]
                    .iter()
                    .filter(|&&pa| pa == 0 || pool.refs(pa) > 1)
                    .count();
            }
            if !self.branches.meter.allows(pool, n) {
                return false;
            }
        }
        let mut page_peers = [0usize; SHARED_PAGES];
        let mut page_read = [false; SHARED_PAGES];
        let mut page_write = [false; SHARED_PAGES];

        let mut observe = |g: &mut crate::group::Group,
                           versions: &mut crate::versions::Versions,
                           pool: &mut crate::memory::Pool,
                           w: usize| {
            let p = w / (PAGE / 8);
            let peers = self.history.observe(pool, g, versions, id, w, effect);
            page_peers[p] |= peers;
            page_read[p] |= effect.read;
            page_write[p] |= effect.write;
        };

        // Preserve the actual input before an AMO overwrites it. This also
        // separates a signed load's raw bytes from its extended register.
        let mut input = [0u8; 8];
        match access {
            Access::Load {
                rd, width, signed, ..
            } => {
                Vm::read_shared_bytes(&self.group.shared, offset, &mut input[..width]);
                for w in first_word..=last_word {
                    observe(&mut self.group, &mut self.versions, &mut self.vm.pool, w);
                }
                let mut raw = u64::from_le_bytes(input);
                if self.run.cfg.infer {
                    raw = self.observe_value(offset, width, raw as usize, false) as u64;
                }
                let val = extend(raw, width, signed) as usize;
                write_reg(&mut self.group.tasks[id].frame, rd, val);
            }
            Access::Store { rs2, width, .. } => {
                let val = read_reg(&self.group.tasks[id].frame, rs2) as u64;
                let buf = val.to_le_bytes();
                self.vm
                    .write_shared_bytes(&mut self.group.shared, offset, &buf[..width]);
                for w in first_word..=last_word {
                    observe(&mut self.group, &mut self.versions, &mut self.vm.pool, w);
                }
                if self.run.cfg.infer {
                    self.observe_value(offset, width, val as usize, true);
                }
            }
            Access::Lr { rd, width, .. } => {
                Vm::read_shared_bytes(&self.group.shared, offset, &mut input[..width]);
                let val = extend(u64::from_le_bytes(input), width, width == 4) as usize;
                write_reg(&mut self.group.tasks[id].frame, rd, val);
                self.group.lr_owner = id as u8;
                self.group.lr_offset = offset as u16;
                self.group.lr_width = width as u8;
                observe(
                    &mut self.group,
                    &mut self.versions,
                    &mut self.vm.pool,
                    first_word,
                );
            }
            Access::Sc { rd, rs2, width, .. } => {
                let ok = self.group.lr_owner as usize == id
                    && self.group.lr_offset as usize == offset
                    && self.group.lr_width as usize == width;
                self.group.lr_owner = 0;
                if ok {
                    let val = read_reg(&self.group.tasks[id].frame, rs2) as u64;
                    let buf = val.to_le_bytes();
                    self.vm
                        .write_shared_bytes(&mut self.group.shared, offset, &buf[..width]);
                    write_reg(&mut self.group.tasks[id].frame, rd, 0);
                    observe(
                        &mut self.group,
                        &mut self.versions,
                        &mut self.vm.pool,
                        first_word,
                    );
                } else {
                    write_reg(&mut self.group.tasks[id].frame, rd, 1);
                }
            }
            Access::Amo {
                op, rd, rs2, width, ..
            } => {
                Vm::read_shared_bytes(&self.group.shared, offset, &mut input[..width]);
                let old_raw = u64::from_le_bytes(input);
                let rhs = read_reg(&self.group.tasks[id].frame, rs2) as u64;
                let new_val = apply_amo(op, old_raw, rhs, width);
                let out = new_val.to_le_bytes();
                self.vm
                    .write_shared_bytes(&mut self.group.shared, offset, &out[..width]);
                let old_ext = extend(old_raw, width, width == 4) as usize;
                write_reg(&mut self.group.tasks[id].frame, rd, old_ext);
                observe(
                    &mut self.group,
                    &mut self.versions,
                    &mut self.vm.pool,
                    first_word,
                );
            }
        }

        if !failed_sc {
            self.branches.record_access(&self.group, effect, input);
        }
        for p in 0..SHARED_PAGES {
            if page_read[p] && page_write[p] {
                self.run.current.shared_fault(p, false, pc, addr, 0);
                self.run
                    .current
                    .shared_fault(p, true, pc, addr, page_peers[p]);
            } else if page_write[p] {
                self.run
                    .current
                    .shared_fault(p, true, pc, addr, page_peers[p]);
            } else if page_read[p] {
                self.run
                    .current
                    .shared_fault(p, false, pc, addr, page_peers[p]);
            }
        }
        self.group.tasks[id].frame.pc += len;
        true
    }
}
