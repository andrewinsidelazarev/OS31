# Синтез и раскладка ядра ОС (os_top) в Gowin 1.9.11.03 Education. Запуск — из папки сборки, где
# лежат rtl/ (файлы tang/rtl и общие из tang/shared/rtl) и constraints/ — её готовит build_os.sh:
#   gw_sh gowin_os.tcl            → impl/pnr/os_core.fs, .bin
# Переменные до source: place_option (0…2, по умолчанию 0), route_option (0…2, по умолчанию 2).
# С этапа 8 (18.12.2026) ядро занимает 98–99 % CLS, и такт clk_mem зависит от раскладки сильнее, чем
# от правок RTL: на четырёх версиях исходников с мостом flash раскладки 0 и 2 дали 60,95 / 60,27,
# 64,05 / 60,82, 60,47 / 60,83, 58,10 / 60,79 МГц (нужно 60,75). Без моста flash (18.12.2026) —
# 65,42 / 62,44, а после смены одной константы (номер слота 2 → 4) — 60,80 / 61,86: запас — тоже
# лотерея раскладки. С меткой снимка 0xC5 (18.12.2026, образ слота 4 на плате) сошлась только
# раскладка 0 с трассировкой 2: 60,81 МГц; раскладка 2 — 60,01, трассировка 1 не развелась.
# Не сошлось после правок — собрать с другой:
#   set place_option 2; source gowin_os.tcl
# Раскладка 1 совпадает с 2; Gowin Education принимает только 0…2.
if {![info exists place_option]} { set place_option 0 }
if {![info exists route_option]} { set route_option 2 }

set_device GW2AR-LV18QN88C8/I7 -name GW2AR-18C -device_version C
foreach f {os_top os_pll os_core os_cmdq os_gpu os_unpack4 vp_noise_rom os_fast os_draw os_sdf os_path os_paint os_scan os_hdmi_tx os_tmds
           os_sddma os_cplink os_evo_reset fb_clocking ts_clocking fb_link sd_bridge sdram_burst tmds_encoder
           tmds_serializer_gowin os_sdcard cp_spi} {
    add_file rtl/$f.sv
}
add_file constraints/ts_fb_hdmi_top.cst
add_file constraints/os_top.sdc

set_option -output_base_name os_core
# метка VDAC4 для BL616 (docs/next-core.md): «VD4» и личность 0x10 — ядро ОС
set_option -user_code 0x56443410
# ядро ОС — в слоте 4 flash Tang (0x400000); переход (RECONFIG_N) — обратно в слот 0
set_option -multiboot_spi_flash_address 0x00000000
set_option -multi_boot 1
set_option -loading_rate 41.667
set_option -top_module os_top
set_option -verilog_std sysv2017
set_option -include_path {rtl}
set_option -synthesis_tool gowinsynthesis
set_option -use_sspi_as_gpio 1
set_option -use_mspi_as_gpio 1
set_option -use_ready_as_gpio 1
set_option -use_done_as_gpio 1
set_option -use_reconfign_as_gpio 1
set_option -gen_text_timing_rpt 1
set_option -ioreg_in_iob 1
# Явно оставляем включённым штатное размещение выходных регистров в IOB (SCK и MOSI).
set_option -oreg_in_iob 1
set_option -place_option $place_option
set_option -route_option $route_option
run all
