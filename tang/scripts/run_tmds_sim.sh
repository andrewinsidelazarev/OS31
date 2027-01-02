#!/bin/sh
# Кодировщик TMDS в два такта против общего tmds_encoder: символы должны совпасть в каждом такте.
#   sh tang/scripts/run_tmds_sim.sh
set -eu
cd "$(dirname "$0")/.."
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/tmds}
mkdir -p "$OUT"
"${VERILATOR:-verilator}" --binary --timing --timescale 1ns/1ps -Wno-fatal -O3 \
    --Mdir "$OUT" --top-module tb_tmds rtl/os_tmds.sv shared/rtl/tmds_encoder.sv tb/tb_tmds.sv
"$OUT/Vtb_tmds"
