/*
 * Интерфейс led, версия 1.0: цветной светодиод платы. Даёт драйвер led. Что значат цвета, решает служба light.
 */
#pragma once
#include "os_abi.h"

enum { LED_SET = 1 /* arg0: цвет 0xRRGGBB, 0 — погасить */ };
