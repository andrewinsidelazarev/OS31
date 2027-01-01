set(exports "${CMAKE_CURRENT_BINARY_DIR}/exports.S")
idf_component_register(
  SRCS main.cpp entry.S trap.cpp sync.cpp memory.cpp port.cpp process.cpp syscalls.cpp elf.cpp module.cpp board.cpp trial.cpp psram.cpp journal.cpp "${exports}"
  INCLUDE_DIRS "." "../../abi"
  LDFRAGMENTS linker.lf
  PRIV_REQUIRES esp_mm esp_system esp_timer esp_psram esp_partition app_update esp_app_format riscv soc heap esp_rom esp_driver_spi esp_driver_gpio esp_driver_rmt esp_driver_i2s esp_driver_tsens esp_driver_jpeg esp_wifi esp_coex bt esp_event nvs_flash mbedtls esp_hal_wdt esp_hal_mspi esp_hw_support)
idf_build_get_property(python PYTHON)
add_custom_command(OUTPUT "${exports}"
  COMMAND ${python} -B "${CMAKE_CURRENT_LIST_DIR}/exports.py" "${CMAKE_CURRENT_LIST_DIR}/exports.txt" "${exports}"
  DEPENDS exports.py exports.txt)
target_compile_options(${COMPONENT_LIB} PRIVATE $<$<COMPILE_LANGUAGE:CXX>:-Wno-parentheses -Wno-missing-field-initializers>)
target_link_options(${COMPONENT_LIB} INTERFACE "-Wl,-u,esp_ipc_isr_handler" "-Wl,--wrap=esp_panic_handler")
