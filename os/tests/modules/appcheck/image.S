    .section .rodata
    .balign 16
    .global guest_begin, guest_end
guest_begin:
    .incbin "guest.elf"
guest_end:
