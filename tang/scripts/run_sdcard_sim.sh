#!/bin/sh
# Проверка осциллограмм SPI, кольца и обменов LINK. Временные файлы — в OS_SIM_DIR
# (по умолчанию E:/zx/cache/tmp/oscore/sdcard): на C: стенд ничего не пишет.
set -eu
cd "$(dirname "$0")/.."
IV=${IVERILOG:-iverilog}
VVP=${VVP:-vvp}
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/sdcard}
mkdir -p "$OUT"
export TMP="$OUT" TEMP="$OUT" TMPDIR="$OUT"
"$IV" -g2012 -DSIMULATION -s tb_sdcard -o "$OUT/tb_sdcard.vvp" tb/os_timescale.sv \
    rtl/os_sdcard.sv shared/rtl/fb_sdspi.sv shared/rtl/fb_link.sv tb/sd_strict.sv tb/tb_sdcard.sv
cd "$OUT"
"$VVP" -n tb_sdcard.vvp
"$VVP" -n tb_sdcard.vvp +warm +short
