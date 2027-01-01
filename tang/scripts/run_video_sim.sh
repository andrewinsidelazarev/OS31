#!/bin/sh
# Проверка каждой точки RGB565 на выходе os_scan. Полный тракт проверяет run_os_sim.sh.
set -eu
cd "$(dirname "$0")/.."
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/video}
mkdir -p "$OUT"
"${VERILATOR:-verilator}" --binary --timing --timescale 1ns/1ps -Wno-fatal -O3 \
    --Mdir "$OUT" --top-module tb_video rtl/os_scan.sv tb/tb_video.sv
"$OUT/Vtb_video"
