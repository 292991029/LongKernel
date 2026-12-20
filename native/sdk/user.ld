/* Independent RV64IMAC applications. Pass the linked ELF to -initrd unchanged. */
OUTPUT_ARCH(riscv)
ENTRY(_start)
PHDRS {
    code PT_LOAD FLAGS(5);
    ro PT_LOAD FLAGS(4);
    data PT_LOAD FLAGS(6);
}
SECTIONS {
    . = 0x40000000;
    .text : { KEEP(*(.text.entry)) *(.text .text.*) } :code
    .rodata : ALIGN(4K) { *(.rodata .rodata.* .srodata .srodata.*) } :ro
    /* Advance even when there is no initialized data and only .bss follows. */
    . = ALIGN(4K);
    .data : { *(.data .data.* .sdata .sdata.*) } :data
    .bss (NOLOAD) : ALIGN(16) { *(.bss .bss.* .sbss .sbss.*) *(COMMON) } :data
    ASSERT(. <= 0x401e0000, "application overlaps reserved pages")
    /DISCARD/ : { *(.eh_frame*) *(.comment*) }
}
