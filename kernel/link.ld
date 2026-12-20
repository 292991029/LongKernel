OUTPUT_ARCH(riscv)
ENTRY(_start)
SECTIONS {
    . = 0x80000000;
    .text : ALIGN(4K) {
        KEEP(*(.text.entry))
        *(.text .text.*)
    }
    .rodata : ALIGN(4K) { *(.rodata .rodata.* .srodata .srodata.*) }
    .data : ALIGN(4K) {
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
    }
    . = ALIGN(4K);
    __kernel_end = .;
    /DISCARD/ : { *(.eh_frame*) *(.comment*) }
}
