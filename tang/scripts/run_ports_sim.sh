#!/bin/sh
# Стенд портов ядра ОС (этап 8): os_top с моделями SDRAM, карты microSD и ведущим SPI BL616.
#   sh "tang/scripts/run_ports_sim.sh"     (минуты: ~5 мс работы ядра)
# Симулятор: Icarus Verilog 13 (переменные IVERILOG/VVP или PATH). Временные файлы — в OS_SIM_DIR
# (по умолчанию E:/zx/cache/tmp/oscore/ports): на C: стенд ничего не пишет.
set -e
cd "$(dirname "$0")/.."
IV=${IVERILOG:-iverilog}
VVP=${VVP:-vvp}
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/ports}
mkdir -p "$OUT"
FW=shared
OS=.
cp "$OS"/rtl/*.hex "$OUT/"                  # таблицы os_sdf: симулятор читает их из рабочей папки
"$IV" -g2012 -DSIMULATION -I "$FW/rtl" -I "$OS/tb" -s tb_ports -o "$OUT/tb_ports.vvp" "$OS/tb/os_timescale.sv" \
    "$OS/rtl/os_top.sv" "$OS/rtl/os_core.sv" "$OS/rtl/os_cmdq.sv" "$OS/rtl/os_gpu.sv" "$OS/rtl/os_unpack4.sv" "$OS/rtl/vp_noise_rom.sv" "$OS/rtl/os_pll.sv" "$OS/rtl/os_fast.sv" "$OS/rtl/os_draw.sv" \
    "$OS/rtl/os_sdf.sv" "$OS/rtl/os_path.sv" "$OS/rtl/os_paint.sv" "$OS/rtl/os_scan.sv" "$OS/rtl/os_hdmi_tx.sv" "$OS/rtl/os_tmds.sv" \
    "$OS/rtl/os_sddma.sv" "$OS/rtl/os_cplink.sv" "$OS/rtl/os_evo_reset.sv" "$OS/rtl/os_sdcard.sv" "$FW/rtl/cp_spi.sv" \
    "$FW/rtl/fb_clocking.sv" "$FW/rtl/ts_clocking.sv" "$FW/rtl/fb_link.sv" "$FW/rtl/sd_bridge.sv" \
    "$FW/rtl/sdram_burst.sv" "$FW/rtl/tmds_encoder.sv" "$FW/rtl/tmds_serializer_gowin.sv" \
    "$FW/tb/sdram_model.sv" "$FW/tb/sd_card_model.sv" "$OS/tb/tb_ports.sv"
cd "$OUT"
"$VVP" -n tb_ports.vvp
