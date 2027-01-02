#!/bin/sh
# Память программ счёта ускорителя: rtl/os_gpu_steps.hex из функции dec в rtl/os_gpu.sv (256 слов по 35 разрядов).
#   sh tang/scripts/gen_gpu_steps.sh
# Запускать после каждой правки dec. Стенды сверяют образ с dec сами и со старым образом не работают.
# Симулятор: Icarus Verilog 13 (переменные IVERILOG/VVP или PATH). Временные файлы — в OS_SIM_DIR.
set -e
cd "$(dirname "$0")/.."
OUT=${OS_SIM_DIR:-E:/zx/cache/tmp/oscore/steps}
mkdir -p "$OUT"
# от первой константы программ до конца функции dec
awk '/localparam logic \[3:0\] R_EX0/ {on=1} on {print} on && /function automatic \[34:0\] dec/ {last=1} last && /endfunction/ {exit}' \
    rtl/os_gpu.sv > "$OUT/dec.svh"
"${IVERILOG:-iverilog}" -g2012 -I "$OUT" -s gen_gpu_steps -o "$OUT/gen_gpu_steps.vvp" tb/gen_gpu_steps.sv
(cd "$OUT" && "${VVP:-vvp}" -n gen_gpu_steps.vvp)
cp "$OUT/os_gpu_steps.hex" rtl/os_gpu_steps.hex
echo "rtl/os_gpu_steps.hex: $(wc -l < rtl/os_gpu_steps.hex) слов"
