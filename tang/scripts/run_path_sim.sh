#!/bin/sh
# Стенд блока контуров (этап 4): tb/tb_path.sv с rtl/os_path.sv.
#   sh tang/scripts/run_path_sim.sh [+seed=N] [+paths=N]  
# Временные файлы и картинка path_demo.pgm — в OS_SIM_DIR (по умолчанию E:/zx/cache/tmp/oscore/path).
set -e
cd "$(dirname "$0")/.."
IV=${IVERILOG:-iverilog}
VVP=${VVP:-vvp}
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/path}
OS=.
mkdir -p "$OUT"
"$IV" -g2012 -I "$OS/tb" -s tb_path -o "$OUT/tb_path.vvp" "$OS/rtl/os_path.sv" "$OS/tb/tb_path.sv"
cd "$OUT"
"$VVP" -n tb_path.vvp "$@"
