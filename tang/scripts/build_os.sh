#!/bin/sh
# Сборка ядра ОС в Gowin: копия исходников в папку без пробелов (OS_BUILD_DIR, по умолчанию
# E:/zx/cache/tmp/oscore/build) и gw_sh там. Запуск:
#   sh tang/scripts/build_os.sh
# Gowin — 1.9.11.03 Education (1.9.12 не принимает лицензию). TMP/TEMP — на E:.
set -e
cd "$(dirname "$0")/.."
B=${OS_BUILD_DIR:-E:/zx/cache/tmp/oscore/build}
GW=${GW_SH:-C:/Gowin/Gowin_V1.9.11.03_Education_x64/IDE/bin/gw_sh.exe}
export TMP=E:/zx/cache/tmp TEMP=E:/zx/cache/tmp
rm -rf "$B/rtl" "$B/constraints" "$B/impl"
mkdir -p "$B/rtl" "$B/constraints"
cp rtl/*.sv "$B/rtl/"
# таблицы os_sdf ($readmemh): Gowin ищет файл и в папке проекта, и рядом с исходником — кладём в обе
cp rtl/*.hex "$B/rtl/"
cp rtl/*.hex "$B/"
for f in fb_clocking ts_clocking fb_link sd_bridge sdram_burst tmds_encoder tmds_serializer_gowin \
         fb_sdspi cp_spi; do
    cp "shared/rtl/$f.sv" "$B/rtl/"
done
# выводы — как у ядер FT812 и видео: TMDS с DRIVE=4 (31.10.2026)
sed 's/\(IO_PORT "tmds_.*\)DRIVE=8/\1DRIVE=4/' shared/constraints/ts_fb_hdmi_top.cst > "$B/constraints/ts_fb_hdmi_top.cst"
cp constraints/os_top.sdc "$B/constraints/"
cp scripts/gowin_os.tcl "$B/"
cd "$B"
"$GW" gowin_os.tcl > gowin.log 2>&1
echo "код gw_sh: $?"
