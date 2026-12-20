    .section .text.entry,"ax"
    .globl _start
    .align 2
_start:
    # QEMU virt starts here in M mode, a0 = hart, a1 = FDT pointer.
    .ifdef LK_HARTS
    li t0, LK_HARTS
    bgeu a0, t0, .Lpark
    mv tp, a0
    .else
    bnez a0, .Lpark
    .endif
    csrw mie, zero
    csrw satp, zero
    .option push
    .option norelax
    la gp, __global_pointer$
    .option pop
    la sp, __stack_top
    .ifdef LK_HARTS
    slli t0, a0, 17
    add sp, sp, t0
    bnez a0, .Lsecondary
    .endif
    la t0, __bss_start
    la t1, __bss_end
.Lzero:
    bgeu t0, t1, .Lsetup
    sd zero, 0(t0)
    addi t0, t0, 8
    j .Lzero
    .ifdef LK_HARTS
.Lsecondary:
    # The boot hart publishes fully initialized memory before releasing us.
    la t0, LK_RELEASED
.Lwait_boot:
    lw t1, 0(t0)
    beqz t1, .Lwait_boot
    fence r,rw
    fence.i
    .endif
.Lsetup:
    # One TOR region makes the simulated RAM and devices available in S mode.
    li t0, -1
    csrw pmpaddr0, t0
    li t0, 15
    csrw pmpcfg0, t0
    li t0, 0xffff
    csrw medeleg, t0
    li t0, 0x222
    csrw mideleg, t0
    li t0, 7
    csrw mcounteren, t0
    # menvcfg.STCE gives the supervisor its own timer comparator.
    li t0, 1
    slli t0, t0, 63
    csrs 0x30a, t0
    .ifdef LK_HARTS
    la t0, M_SCRATCH
    slli t1, a0, 4
    add t0, t0, t1
    csrw mscratch, t0
    la t0, m_ipi_trap
    csrw mtvec, t0
    li t0, 8
    csrw mie, t0
    .endif
    li t0, 0x1800
    csrc mstatus, t0
    li t0, 0x800
    csrs mstatus, t0
    la t0, supervisor
    csrw mepc, t0
    mret
.Lpark:
    wfi
    j .Lpark

    .section .text.trap,"ax"
    .globl trap_vector
    .align 2
trap_vector:
    # sscratch holds the task's Frame pointer only while it runs in U mode.
    csrrw t0, sscratch, t0
    beqz t0, .Lkernel_fault
    sd ra,    8(t0)
    sd sp,   16(t0)
    sd gp,   24(t0)
    sd tp,   32(t0)
    sd t1,   48(t0)
    sd t2,   56(t0)
    sd s0,   64(t0)
    sd s1,   72(t0)
    sd a0,   80(t0)
    sd a1,   88(t0)
    sd a2,   96(t0)
    sd a3,  104(t0)
    sd a4,  112(t0)
    sd a5,  120(t0)
    sd a6,  128(t0)
    sd a7,  136(t0)
    sd s2,  144(t0)
    sd s3,  152(t0)
    sd s4,  160(t0)
    sd s5,  168(t0)
    sd s6,  176(t0)
    sd s7,  184(t0)
    sd s8,  192(t0)
    sd s9,  200(t0)
    sd s10, 208(t0)
    sd s11, 216(t0)
    sd t3,  224(t0)
    sd t4,  232(t0)
    sd t5,  240(t0)
    sd t6,  248(t0)
    csrrw t1, sscratch, zero
    sd t1,   40(t0)
    csrr t1, sepc
    sd t1,  256(t0)
    csrw satp, zero
    .ifndef LK_HARTS
    sfence.vma
    .endif
    .ifdef LK_HARTS
    # x0 has no saved state. Its slot in the S-only frame identifies the hart.
    ld tp, 0(t0)
    .endif
    .option push
    .option norelax
    la gp, __global_pointer$
    .option pop
    la sp, __stack_top
    .ifdef LK_HARTS
    slli t1, tp, 17
    add sp, sp, t1
    .endif
    csrr a0, scause
    csrr a1, stval
    call handle_trap
    # handle_trap returns the selected Frame pointer in a0.
    .globl enter_task
enter_task:
    mv t0, a0
    ld t1, 264(t0)
    csrw satp, t1
    .ifndef LK_HARTS
    sfence.vma
    .endif
    ld t1, 256(t0)
    csrw sepc, t1
    li t1, 0x20
    csrw sstatus, t1
    csrw sscratch, t0
    ld ra,    8(t0)
    ld sp,   16(t0)
    ld gp,   24(t0)
    ld tp,   32(t0)
    ld t1,   48(t0)
    ld t2,   56(t0)
    ld s0,   64(t0)
    ld s1,   72(t0)
    ld a0,   80(t0)
    ld a1,   88(t0)
    ld a2,   96(t0)
    ld a3,  104(t0)
    ld a4,  112(t0)
    ld a5,  120(t0)
    ld a6,  128(t0)
    ld a7,  136(t0)
    ld s2,  144(t0)
    ld s3,  152(t0)
    ld s4,  160(t0)
    ld s5,  168(t0)
    ld s6,  176(t0)
    ld s7,  184(t0)
    ld s8,  192(t0)
    ld s9,  200(t0)
    ld s10, 208(t0)
    ld s11, 216(t0)
    ld t3,  224(t0)
    ld t4,  232(t0)
    ld t5,  240(t0)
    ld t6,  248(t0)
    ld t0,   40(t0)
    sret

.Lkernel_fault:
    csrw sscratch, zero
    la sp, __stack_top
    .ifdef LK_HARTS
    slli t1, tp, 17
    add sp, sp, t1
    .endif
    .option push
    .option norelax
    la gp, __global_pointer$
    .option pop
    csrr a0, scause
    csrr a1, sepc
    csrr a2, stval
    tail fatal_trap
    .ifdef LK_HARTS
    .align 2
m_ipi_trap:
    csrrw t0, mscratch, t0
    sd t1, 0(t0)
    sd t2, 8(t0)
    csrr t1, mhartid
    slli t1, t1, 2
    lui t2, 0x2000
    add t2, t2, t1
    sw zero, 0(t2)
    fence io, rw
    csrsi mip, 2
    ld t1, 0(t0)
    ld t2, 8(t0)
    csrrw t0, mscratch, t0
    mret
    .section .bss,"aw",@nobits
    .align 4
M_SCRATCH:
    .space LK_HARTS * 16
    .endif
