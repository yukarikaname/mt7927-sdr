/* MT6639 pump firmware memory layout (MCU-side addresses).
 *
 * Code+rodata load at 0x00911b80 — the ULM gap (census-verified free:
 * zero aligned abs-ptrs + zero LUI refs across rom/patch/r0/r1/r3/r4/
 * gptab, docs/architecture.md) — inside patch section 0
 * (tools/build_patch_image2.py mode runtimepump). The image builder appends a
 * 4-byte PDA compensating word after the file payload; .reserved gives it
 * a documented home in RAM. Stack + bss live in the same gap above the
 * blob (NOLOAD — not part of the file payload; _start zeroes .bss itself).
 *
 * Status block: MCU 0x00415000 = host BAR0 0x095000 (ICAP window RAM
 * outside the capture ADDR0 range 0x414000..0x414ff8 and outside the
 * bank-slice ranges) — host-readable via rawbar while the WM runs. NOT
 * part of this image.
 */
ENTRY(_start)

MEMORY
{
    GAP (rwx) : ORIGIN = 0x00911b80, LENGTH = 0xa480 /* ends 0x0091c000 */
}

SECTIONS
{
    .text : {
        *(.text.entry)
        *(.text .text.*)
    } > GAP

    .rodata : { *(.rodata .rodata.* .srodata .srodata.*) } > GAP

    .data : {
        . = ALIGN(4);
        *(.data .data.* .sdata .sdata.*)
        . = ALIGN(4);
    } > GAP

    .reserved (NOLOAD) : {
        . = ALIGN(16);
        . = . + 32; /* PDA compensating word (builder) + slack */
    } > GAP

    .bss (NOLOAD) : {
        . = ALIGN(16);
        __bss_start = .;
        *(.bss .bss.* .sbss .sbss.*)
        . = ALIGN(16);
        __bss_end = .;
    } > GAP

    .stack (NOLOAD) : {
        . = ALIGN(16);
        . = . + 0x1000;
        _stack_top = .;
    } > GAP
}