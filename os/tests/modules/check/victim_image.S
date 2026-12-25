    .section .rodata
    .balign 16
    .global victim_begin, victim_end
victim_begin:
    .incbin "victim.elf"
victim_end:
    .balign 16
    .global rusty_begin, rusty_end
rusty_begin:
    .incbin "rusty.elf"
rusty_end:
    .balign 16
    .global enemy_begin, enemy_end
enemy_begin:
    .incbin "enemy.elf"
enemy_end:
    .balign 16
    .global soup_begin, soup_end
soup_begin:
    .incbin "soup.elf"
soup_end:
    .balign 16
    .global appcheck_begin, appcheck_end
appcheck_begin:
    .incbin "appcheck.elf"
appcheck_end:
