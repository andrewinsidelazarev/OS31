#!/bin/sh
# Стенд блока круглых фигур (этап 3): tb/tb_sdf.sv с rtl/os_sdf.sv.
#   sh tang/scripts/run_sdf_sim.sh [+seed=N] [+shapes=N]  
# Временные файлы и картинка sdf_demo.pgm — в OS_SIM_DIR (по умолчанию E:/zx/cache/tmp/oscore/sdf).
set -e
cd "$(dirname "$0")/.."
IV=${IVERILOG:-iverilog}
VVP=${VVP:-vvp}
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/sdf}
OS=.
mkdir -p "$OUT"
cp "$OS/rtl/os_sdf_sqrt.hex" "$OS/rtl/os_sdf_prof.hex" "$OUT/"
"$IV" -g2012 -I "$OS/tb" -s tb_sdf -o "$OUT/tb_sdf.vvp" "$OS/rtl/os_sdf.sv" "$OS/tb/tb_sdf.sv"
cd "$OUT"
"$VVP" -n tb_sdf.vvp "$@"
