/* Раскладка службы или программы. Адреса у всех одинаковые: память у каждого процесса своя.
   Код, постоянные данные и изменяемые данные начинаются с новой страницы: права даются страницам. */
ENTRY(_start)
PHDRS { code PT_LOAD FLAGS(5); constants PT_LOAD FLAGS(4); data PT_LOAD FLAGS(6); }
SECTIONS
{
  . = 0x10000000;
  .text : { *(.text.start) *(.text .text.* .gnu.linkonce.t.*) } :code
  . = ALIGN(4096);
  .rodata : {
    *(.rodata .rodata.* .srodata .srodata.* .gnu.linkonce.r.*)
    . = ALIGN(4);
    __init_array_start = .;
    KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*)))
    KEEP(*(.init_array .ctors))
    __init_array_end = .;
  } :constants
  .eh_frame : { *(.eh_frame .eh_frame.*) } :constants
  .tdata : ALIGN(16) { __tdata_begin = .; *(.tdata .tdata.*) } :constants
  .tbss : { *(.tbss .tbss.*) *(.tcommon) } :constants
  __tdata_size = SIZEOF(.tdata);
  __tls_size = ALIGN(SIZEOF(.tdata) + SIZEOF(.tbss), 16);
  . = ALIGN(4096);
  .data : { *(.data .data.*) __global_pointer$ = . + 0x800; *(.sdata .sdata.*) . = ALIGN(16); } :data
  .bss : { *(.sbss .sbss.*) *(.bss .bss.* COMMON) } :data
  /DISCARD/ : { *(.note.* .comment) }
}
