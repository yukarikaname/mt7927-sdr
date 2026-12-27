/* wm0 — open WM-responder firmware for MT6639 (FW_START override target).
 *
 * Linked at 0x0091c000: the vendor RAM image region 0 address with
 * FW_FEATURE_OVERRIDE_ADDR (decoded from the vendor trailer/region table,
 * firmware/proto). FW_START_REQ jumps here after the RAM download; this
 * image REPLACES the vendor WM entry code (region 0, 0x3d10 bytes of
 * encrypted vendor code — never decoded, not needed).
 *
 * Size budget: the region-0 slot is 0x3d10 bytes; the responder must fit
 * (or the region table is rebuilt with a larger len — the driver streams
 * whatever len the table declares).
 */
ENTRY(_start)

MEMORY
{
    WM0 (rwx) : ORIGIN = 0x0091c000, LENGTH = 0x3d10
}

SECTIONS
{
    .text : {
        *(.text.entry)
        *(.text .text.*)
    } > WM0

    .rodata : { *(.rodata .rodata.* .srodata .srodata.*) } > WM0

    .data : {
        . = ALIGN(4);
        *(.data .data.* .sdata .sdata.*)
        . = ALIGN(4);
    } > WM0

    .bss (NOLOAD) : {
        . = ALIGN(16);
        __bss_start = .;
        *(.bss .bss.* .sbss .sbss.*)
        . = ALIGN(16);
        __bss_end = .;
    } > WM0

    .stack (NOLOAD) : {
        . = ALIGN(16);
        . = . + 0x1000;
        _stack_top = .;
    } > WM0
}
