OUTPUT_ARCH(riscv)
ENTRY(_start)
SECTIONS {
    . = 0x80000000;
    .text : ALIGN(4K) {
        __text_start = .;
        KEEP(*(.text.entry))
        *(.text .text.*)
        . = ALIGN(4K);
        __text_end = .;
    }
    .rodata : ALIGN(4K) {
        __rodata_start = .;
        *(.rodata .rodata.* .srodata .srodata.*)
        . = ALIGN(4K);
        __rodata_end = .;
    }
    .data : ALIGN(4K) {
        __data_start = .;
        KEEP(*(.data.boot))
        *(.data .data.*)
        . = ALIGN(16);
        PROVIDE(__global_pointer$ = . + 0x800);
        *(.sdata .sdata.*)
    }
    .bss (NOLOAD) : ALIGN(4K) {
        __bss_start = .;
        *(.bss .bss.* .sbss .sbss.*)
        *(COMMON)
        . = ALIGN(16);
        __bss_end = .;
    }
    .stack (NOLOAD) : ALIGN(4K) {
        . += 128K;
        __stack_top = .;
        . += 384K;
    }
    . = ALIGN(4K);
    __kernel_end = .;
    ASSERT(. <= 0x80e00000, "resident kernel overlaps ELF staging area")
    /* Single controller scratch space below the first hart's arena. */
    __elf_staging = 0x80e00000;
    /DISCARD/ : { *(.eh_frame*) *(.comment*) }
}
