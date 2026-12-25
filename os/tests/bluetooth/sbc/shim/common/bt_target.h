/* Чтобы собрать на ПК кодек SBC из ESP-IDF, с которым сверяется наш: то, что он ждёт от прошивки. */
#pragma once
#include <stdbool.h>
#include <stdint.h>
#define SBC_ENC_INCLUDED 1
#define SBC_DEC_INCLUDED 1
#ifndef TRUE
#define TRUE 1
#define FALSE 0
#endif
typedef uint8_t UINT8;
typedef uint16_t UINT16;
typedef uint32_t UINT32;
typedef uint8_t BOOLEAN;
#define BT_BLE_DYNAMIC_ENV_MEMORY 0
#define ALLOC_FROM_MEM(...)
#define APPL_TRACE_EVENT(...)
