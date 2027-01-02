#!/bin/sh
# Распаковщик UPLOAD4: каждая точка против простой модели, все силы сглаживания, паузы и обрыв.
# Verilator, как в run_video_sim.sh: Icarus считает большую таблицу зерна слишком долго.
#   sh tang/scripts/run_unpack4_sim.sh
set -eu
cd "$(dirname "$0")/.."
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/unpack4}
mkdir -p "$OUT"
"${VERILATOR:-verilator}" --binary --timing --timescale 1ns/1ps -Wno-fatal -O3 \
    --Mdir "$OUT" --top-module tb_unpack4 rtl/os_unpack4.sv rtl/vp_noise_rom.sv tb/tb_unpack4.sv
"$OUT/Vtb_unpack4"
