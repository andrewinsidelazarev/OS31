#!/bin/sh
# Показ ускорителя ядра ОС: сцена 1280×720 → симулятор → картинка PNG.
#   sh "tang/scripts/run_demo.sh"  
# Нужны Icarus Verilog 13 (переменные IVERILOG/VVP или PATH) и Python с Pillow и numpy (PYTHON).
# Всё временное и итог (demo_frame.png, demo_zoom.png) — в OS_SIM_DIR (по умолчанию
# E:/zx/cache/tmp/oscore/demo): на C: показ ничего не пишет.
set -e
cd "$(dirname "$0")/.."
IV=${IVERILOG:-iverilog}
VVP=${VVP:-vvp}
PY=${PYTHON:-python}
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/demo}
mkdir -p "$OUT"
OS=.
ARGS=$("$PY" -I "$OS/scripts/demo_scene.py" make "$OUT")
cp "$OS"/rtl/*.hex "$OUT/"                  # таблицы os_sdf: симулятор читает их из рабочей папки
"$IV" -g2012 -I "$OS/tb" -s tb_demo -o "$OUT/tb_demo.vvp" \
    "$OS/rtl/os_cmdq.sv" "$OS/rtl/os_gpu.sv" "$OS/rtl/os_unpack4.sv" "$OS/rtl/vp_noise_rom.sv" "$OS/rtl/os_fast.sv" "$OS/rtl/os_draw.sv" "$OS/rtl/os_sdf.sv" "$OS/rtl/os_path.sv" "$OS/rtl/os_paint.sv" "$OS/tb/tb_demo.sv"
set -- $ARGS
(cd "$OUT" && "$VVP" -n tb_demo.vvp +dir="$OUT" +$1 +$2)
"$PY" -I "$OS/scripts/demo_scene.py" png "$OUT"
