#!/bin/sh
# Стенд сброса Evo (F12 → слот 0): os_evo_reset.sv с укороченными порогами, секунды.
#   sh "tang/scripts/run_evo_sim.sh"      
# Симулятор: Icarus Verilog 13 (переменные IVERILOG/VVP или PATH). Временные файлы — в OS_SIM_DIR
# (по умолчанию E:/zx/cache/tmp/oscore/simevo): на C: стенд ничего не пишет.
set -e
cd "$(dirname "$0")/.."
IV=${IVERILOG:-iverilog}
VVP=${VVP:-vvp}
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/simevo}
mkdir -p "$OUT"
OS=.
"$IV" -g2012 -s tb_evo -o "$OUT/tb_evo.vvp" "$OS/rtl/os_evo_reset.sv" "$OS/tb/tb_evo.sv"
cd "$OUT"
"$VVP" -n tb_evo.vvp
