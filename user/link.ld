OUTPUT_ARCH(riscv)
ENTRY(_start)
SECTIONS {
    . = 0x40000000;
    .text : {
        KEEP(*(.text.entry))
        *(.text .text.*)
    }
    .rodata : { *(.rodata .rodata.* .srodata .srodata.*) }
    .writable : {
        *(.bss .bss.* .sbss .sbss.* .data .data.* .sdata .sdata.*)
    }
    ASSERT(SIZEOF(.writable) == 0, "shared user image must be read-only")
    ASSERT(. < 0x401fb000, "user text collided with clock page")
    /DISCARD/ : { *(.eh_frame*) *(.comment*) }
}
