# Ядро ОС для ESP32-S31, ESP-IDF 6.1.1. Собирать через ../tools/build.py: он готовит папку без пробелов в пути.
cmake_minimum_required(VERSION 3.22)
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
idf_build_set_property(MINIMAL_BUILD ON)
set(PROJECT_VER "0.1.0")
project(kernel)
