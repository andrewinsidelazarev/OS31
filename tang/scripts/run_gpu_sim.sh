#!/bin/sh
# Стенд 2D-ускорителя ядра ОС (os_gpu, os_fast, os_draw, os_sdf, os_path, os_paint) с моделью моста SDRAM и эталоном.
#   sh "tang/scripts/run_gpu_sim.sh" [+seed=N] [+rounds=N]  
# Симулятор: Icarus Verilog 13 (переменные IVERILOG/VVP или PATH). Временные файлы — в OS_SIM_DIR
# (по умолчанию E:/zx/cache/tmp/oscore/gpu): на C: стенд ничего не пишет. Таблицы os_sdf (*.hex)
# копируются туда же: симулятор читает их из рабочей папки.
set -e
cd "$(dirname "$0")/.."
IV=${IVERILOG:-iverilog}
VVP=${VVP:-vvp}
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/gpu}
mkdir -p "$OUT"
OS=.
cp "$OS"/rtl/*.hex "$OUT/"
"$IV" -g2012 -I "$OS/tb" -s tb_gpu -o "$OUT/tb_gpu.vvp" \
    "$OS/rtl/os_cmdq.sv" "$OS/rtl/os_gpu.sv" "$OS/rtl/os_unpack4.sv" "$OS/rtl/vp_noise_rom.sv" "$OS/rtl/os_fast.sv" "$OS/rtl/os_draw.sv" "$OS/rtl/os_sdf.sv" "$OS/rtl/os_path.sv" "$OS/rtl/os_paint.sv" \
    "$OS/tb/tb_gpu.sv"
cd "$OUT"
"$VVP" -n tb_gpu.vvp "$@"
