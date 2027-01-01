# Временные ограничения ядра ОС (os_top). Gowin не принимает перенос строки через обратную косую
# черту: каждая команда — одной строкой.
#
# Первичные такты: кварц Tang 27 МГц, LINK_SCK от ESP (до 40 МГц) и SCK BL616 (26,67 МГц; с запасом
# — 30 МГц, как у ядра FT812; с этапа 8). Входы Evo и FT812 ядро ОС не тактирует.
create_clock -name clk27    -period 37.037 -waveform {0 18.518} [get_ports {clk27}]
create_clock -name link_sck -period 25.000 -waveform {0 12.500} [get_ports {link_sck}]
create_clock -name cp_sck   -period 33.333 -waveform {0 16.667} [get_ports {cp_sck}]

# PLL 1: TMDS 27 × 55 / 4 = 371,25 МГц; точки ÷5 = 74,25 МГц (CLKDIV)
create_generated_clock -name clk_serial -source [get_ports {clk27}] -multiply_by 55 -divide_by 4 [get_pins {pll_xtal/pll/CLKOUT}]
create_generated_clock -name pixel_clk -source [get_pins {pll_xtal/pll/CLKOUT}] -divide_by 5 [get_pins {clkdiv/divider/CLKOUT}]
# PLL 2: контроллер SDRAM 27 × 9 / 2 = 121,5 МГц; clk_mem ÷2 = 60,75 МГц (CLKOUTD той же PLL)
create_generated_clock -name clk_sd -source [get_ports {clk27}] -multiply_by 9 -divide_by 2 [get_pins {pll_sd/pll/CLKOUT}]
create_generated_clock -name clk_mem -source [get_pins {pll_sd/pll/CLKOUT}] -divide_by 2 [get_pins {pll_sd/pll/CLKOUTD}]

# Домены связаны только переключателями через 2–3 триггера, двухклоковыми буферами (строки
# вывода, окно RX карты, буфер чтения BL616) и мостом sd_bridge (clk_mem и clk_sd — одна PLL, их
# пути Gowin проверяет: группа общая). Поля событий cp_spi держатся до следующего события (не
# раньше 8 тактов SCK), домен clk_mem берёт их после переключателя через три триггера.
set_clock_groups -asynchronous -group [get_clocks {clk_mem clk_sd}] -group [get_clocks {pixel_clk clk_serial}] -group [get_clocks {link_sck}] -group [get_clocks {cp_sck}]

# Асинхронные входы: LINK, CS и MOSI BL616 (их берут триггеры по cp_sck — путь от вывода внешний).
# SD: SCK и MOSI выходят через триггеры одного clk_mem, меняются вместе на спаде SCK.
# До выборки картой минимум 16,46 нс минус перекос двух выходов и дорожек (см. README.md).
# MISO идёт только в IDDR. Фаза возврата от карты заранее неизвестна. S31 выбирает одну
# из четырёх проб с шагом 8,23 нс по CRC. Статический входной бюджет для всех четырёх
# сразу невозможен. Исключён лишь участок от площадки до IDDR, за ним обычный clk_mem.
set_false_path -from [get_ports {link_cs_n link_io[*] cp_cs_n cp_mosi}]
set_false_path -from [get_ports {sd_miso}]

# Сброс сериализаторов TMDS снимается раз после захвата PLL — статический
set_false_path -to [get_pins {serializer/ser0/RESET serializer/ser1/RESET serializer/ser2/RESET serializer/serclk/RESET}]

report_timing -setup -max_paths 20 -max_common_paths 1 -from_clock [get_clocks {clk_mem}] -to_clock [get_clocks {clk_mem}]
report_timing -setup -max_paths 20 -max_common_paths 1 -from_clock [get_clocks {clk_sd}] -to_clock [get_clocks {clk_sd}]
report_timing -setup -max_paths 20 -max_common_paths 1 -from_clock [get_clocks {pixel_clk}] -to_clock [get_clocks {pixel_clk}]
report_timing -setup -max_paths 20 -max_common_paths 1 -from_clock [get_clocks {clk_sd}] -to_clock [get_clocks {clk_mem}]
report_timing -setup -max_paths 20 -max_common_paths 1 -from_clock [get_clocks {clk_mem}] -to_clock [get_clocks {clk_sd}]

# Дополнительные отчёты: регистры SCK и MOSI в ячейках IOT6[B] и IOT17[A], LINK и BL616.
report_timing -setup -max_paths 5 -to [get_pins {core/sdspi/sd_sck*/D core/sdspi/sd_mosi*/D}]
report_timing -hold -max_paths 5 -to [get_pins {core/sdspi/sd_sck*/D core/sdspi/sd_mosi*/D}]
report_timing -setup -max_paths 5 -from_clock [get_clocks {link_sck}] -to_clock [get_clocks {link_sck}]
report_timing -setup -max_paths 5 -from_clock [get_clocks {cp_sck}] -to_clock [get_clocks {cp_sck}]
report_timing -hold -max_paths 25 -max_common_paths 1
