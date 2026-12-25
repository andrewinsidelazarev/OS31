/*
 * Интерфейс evo.sound, версия 1.0: музыка на звуковых картах Evo. Даёт служба evosound.
 *
 * Два способа.
 *   ПОТОК: проигрыватель сам разбирает файл и присылает записи в регистры микросхем со временем между ними.
 *   Играет их Evo по своему прерыванию, запас — секунды, поэтому диски и сеть песне не мешают.
 *   МОДУЛЬ: General Sound получает файл MOD целиком и играет его сама.
 *
 * Карты одни, поэтому и хозяин у них один: SOUND_OPEN и SOUND_GS_OPEN чужому отвечают OS_E_FULL, пока
 * первый не закончит (SOUND_CLOSE) или не исчезнет.
 *
 * Evo отказала — OS_E_IO, почему — в ret[0] (EVO_E_...). После этого музыку открывают заново.
 */
#pragma once
#include "evo.h"

enum {
  SOUND_CARDS = 1,     /* ret: какие карты нашлись (EVO_CARD_...), сколько микросхем AY, страниц памяти General Sound */
  SOUND_OPEN = 2,      /* arg: чьи регистры понадобятся (EVO_CARD_...), единиц времени в секунде, единиц в обычном шаге песни.
                          Прежний звук прекращается, микросхемы сбрасываются. Поток — на паузе */
  SOUND_MEMORY = 3,    /* arg: адрес; in — звуки в память MoonSound. До первой SOUND_PLAY */
  SOUND_PUT = 4,       /* in — struct sound_item подряд. Ответ — когда все приняты: нет места — вызов ждёт. На паузе
                          места не прибавится, пока не позовут SOUND_PLAY. Вторая сразу — OS_E_FULL */
  SOUND_PLAY = 5,      /* играть; после паузы регистры восстанавливаются */
  SOUND_PAUSE = 6,
  SOUND_CLOSE = 7,     /* замолчать и отдать карты */
  SOUND_STATE = 8,     /* ret: состояние SOUND_IS_..., место в мс (у модуля — позиция и строка: позиция * 64 + строка),
                          сколько тиков музыки не хватило, свободно записей в очереди; ошибка — в старших 16 разрядах состояния (EVO_E_...) */
  SOUND_GS_OPEN = 9,   /* General Sound: сейчас пойдёт модуль */
  SOUND_GS_DATA = 10,  /* in — кусок файла */
  SOUND_GS_START = 11  /* модуль весь: играть. Дальше — SOUND_PAUSE, SOUND_PLAY, SOUND_CLOSE, SOUND_STATE */
};
enum { SOUND_IS_CLOSED = 0, SOUND_IS_PAUSED = 1, SOUND_IS_PLAYING = 2, SOUND_IS_FINISHED = 3, SOUND_IS_FAILED = 4 };

/* Запись потока. Обычная: микросхема, регистр, значение. SOUND_WAIT: до следующих записей пройдёт reg + value * 256 +
 * extra * 65536 единиц времени. SOUND_END: песня кончилась. */
struct sound_item { uint8_t chip, reg, value, extra; };
enum {
  SOUND_AY0 = 0, SOUND_AY1 = 1,        /* AY и TurboSound */
  SOUND_FM0 = 2, SOUND_FM1 = 3,        /* TurboSound FM (YM2203): и FM, и её AY */
  SOUND_SAA = 4,                       /* SAA1099 */
  SOUND_OPL0 = 5, SOUND_OPL1 = 6,      /* MoonSound: FM, банки 0 и 1 */
  SOUND_WAVE = 7,                      /* MoonSound: волновая часть */
  SOUND_WAIT = 0xF0, SOUND_END = 0xFF
};
