/*
 * Интерфейс input, версия 1.5: клавиатуры, мыши, джойстики и геймпады. Даёт служба input.
 *
 * Устройств каждого вида может быть сколько угодно: клавиатура Evo и ещё одна по USB, две мыши, два
 * джойстика. У каждого свой номер, и он стоит в каждом событии. Поэтому программа может слушать все сразу
 * или одно, а игра на двоих — различать игроков. Shift, Ctrl, Alt, Caps Lock, Num Lock и автоповтор у каждой
 * клавиатуры свои; язык ввода — общий, его переключают клавишами с любой из них.
 *
 * Какие языки, в каком порядке и чем их переключать, выбирает человек. Настройки службы:
 *   input.languages   метки языков через пробел, по порядку: en ru. Первый — после включения;
 *   input.switch      сочетание клавиш: ctrl-shift (обычное), alt-shift, gui-space, ctrl-space, rctrl… Как его пишут — modules/common/chord.rs;
 *   input.delay       пауза перед автоповтором, мс, 200–1000; input.rate — повторов в секунду, 2–50;
 *   input.numlock     yes — Num Lock у новых клавиатур включён;
 *   input.own         своя раскладка целиком, метка own. Как её писать — modules/input/layouts/en.txt.
 *
 * С одной стороны — источники: модули, которые знают свои устройства (evoinput — устройства Evo, bluetooth — беспроводные,
 * netinput — клавиатура и мышь компьютера домашней сети). Они сообщают, что нажато и куда сдвинуто. С другой — слушатели. Всё остальное (знак с учётом языка и Shift,
 * автоповтор, раздача) делает служба, одинаково для любых устройств.
 *
 * Права: input.source — быть источником, input — слушать, input.language — сменить язык (кто слушает, тоже может).
 * Программа с диска с правом input слышит одни джойстики и геймпады: клавиши и мышь приходят в её окно (screen.h), а чужие ей ни к чему.
 */
#pragma once
#include "os_abi.h"

enum {
  INPUT_LISTEN = 1,    /* pass — свой порт: туда пойдут события. arg: устройство или 0 — все, нынешние и будущие */
  INPUT_DEVICES = 2,   /* arg: которое по счёту, с нуля; ответ — название (UTF-8); ret: номер, вид, признаки. OS_E_NOT_FOUND — больше нет */
  INPUT_LANGUAGE = 3,  /* arg: 0 — узнать, 1 — поставить (не выбранный человеком — первый из выбранных), 2 — следующий по порядку; язык. ret: язык; out: его метка, с версии 1.3 */
  INPUT_ATTACH = 4,    /* источник: появилось устройство. arg: вид, признаки INPUT_REPEATS, INPUT_COARSE; in — название. ret: номер. pass — порт, если нужен:
                          туда приходит INPUT_EV_LIGHTS о лампочках клавиатуры, а если службу запустят заново — OS_CODE_DISCONNECT */
  INPUT_DETACH = 5,    /* источник: устройства больше нет. arg: номер. Нажатые на нём клавиши отпускаются */
  INPUT_FEED = 6,      /* источник: in — struct input_item подряд */
  /* С версии 1.3. */
  INPUT_LAYOUTS = 7,   /* arg: которая по счёту раскладка из всех, что есть; out: метка, нуль, название на своём языке; ret: язык, место в
                          input.languages с единицы или 0 — не выбран. OS_E_NOT_FOUND — больше нет */
  INPUT_WATCH = 8,     /* pass — свой порт: только о языке, устройствах и (с версии 1.4) о Caps Lock и Num Lock, без нажатого. Права не нужны */
  /* С версии 1.4. */
  INPUT_LOCKS = 9,     /* что включено у клавиатуры, на которой печатали последней (пока не печатали — у первой): ret — её номер
                          (0 — клавиатур нет) и INPUT_LIGHT_NUM, INPUT_LIGHT_CAPS. Права не нужны. Нужно там, где набранного не видно:
                          у поля с паролем пишут, каким языком и с каким Caps Lock человек сейчас печатает */
  /* С версии 1.5. */
  INPUT_CHECK = 10     /* in: файл раскладки. OS_E_BAD_VALUE — это не раскладка: так узнают до того, как записать её в input.own */
};
enum { INPUT_KEYBOARD = 1, INPUT_MOUSE = 2, INPUT_JOYSTICK = 3, INPUT_GAMEPAD = 4 };
enum { INPUT_ENGLISH = 0, INPUT_RUSSIAN = 1 };  /* номера остальных скажет INPUT_LAYOUTS */
enum { INPUT_MARK_SIZE = 8 };  /* метка языка с нулём */
enum { INPUT_NAME_SIZE = 48 };
/* Клавиатура сама повторяет нажатую клавишу, как PS/2, и источник это передаёт. Слушателю повторы всё равно шлёт служба — с той паузой и
 * скоростью, которые выбрал человек. А по чужим она знает, что клавишу ещё держат: замолчала клавиатура — отпускание потерялось. */
enum { INPUT_REPEATS = 1 };
/* Отсчёты у мыши редкие, для экрана в 256 точек: такая у Evo. На большом экране сдвиг надо умножать. С версии 1.2 */
enum { INPUT_COARSE = 2 };

/* События слушателю. Первое число — всегда номер устройства, последнее — время, мс с включения. */
enum {
  INPUT_EV_KEY = 1,       /* клавиша с признаками INPUT_PRESSED и дальше, знак Unicode или 0 */
  INPUT_EV_MOUSE = 2,     /* сдвиг: x — младшие 16 разрядов, y — старшие, со знаком, y — вниз;
                             колесо — младшие 16 со знаком, больше нуля — от себя; кнопки — разряды 16–23: левая, правая, средняя, «назад»,
                             «вперёд»; боковое колесо — старшие 8 со знаком, больше нуля — вправо */
  INPUT_EV_JOYSTICK = 3,  /* кнопки INPUT_STICK_...; оси: x — младшие 16 со знаком, y — старшие (нет осей — 0) */
  INPUT_EV_LANGUAGE = 4,  /* язык сменили: номер клавиатуры, язык. Номер 0 — не клавишами; изменился и набор языков — тоже это событие */
  INPUT_EV_ATTACHED = 5,  /* появилось устройство: номер, вид, признаки */
  INPUT_EV_DETACHED = 6,  /* устройства не стало: номер, вид */
  INPUT_EV_LOST = 7,      /* программа долго не забирала события, и часть пропала: считать, что всё отпущено */
  INPUT_EV_BUTTON = 8,    /* кнопка геймпада: номер с единицы или INPUT_PAD_…, и признак INPUT_PRESSED, если нажата. Порядок кнопок у каждой
                             модели свой */
  INPUT_EV_AXIS = 9,      /* рычажок или курок геймпада: INPUT_AXIS_…, положение от −32768 до 32767 */
  INPUT_EV_LIGHTS = 10,   /* только источнику: какие лампочки зажечь на клавиатуре, INPUT_LIGHT_… */
  INPUT_EV_LOCKS = 11,    /* с версии 1.4: Caps Lock или Num Lock переключили, либо печатать начали на другой клавиатуре: её номер и
                             INPUT_LIGHT_… Приходит только тем, кто следит (INPUT_WATCH) */
  INPUT_EV_PLACE = 12     /* с версии 1.5: мышь не сдвинула указатель, а назвала место: x — младшие 16 разрядов, y — старшие, оба без знака,
                             доля экрана (0 — левый и верхний край, 65536 был бы за правым и нижним); дальше колесо и кнопки, как у
                             INPUT_EV_MOUSE */
};
/* Клавиша в событии: код клавиши — младшие 8 разрядов, выше — признаки. */
enum {
  INPUT_KEY_CODE = 0xFF,
  INPUT_PRESSED = 0x100,    /* нажата; нет признака — отпущена */
  INPUT_REPEATED = 0x200,  /* автоповтор: клавишу держат */
  INPUT_SHIFT = 0x10000, INPUT_CTRL = 0x20000, INPUT_ALT = 0x40000, INPUT_GUI = 0x80000
};
enum { INPUT_STICK_RIGHT = 1, INPUT_STICK_LEFT = 2, INPUT_STICK_DOWN = 4, INPUT_STICK_UP = 8, INPUT_STICK_FIRE = 16 };
enum { INPUT_PAD_UP = 33, INPUT_PAD_RIGHT = 34, INPUT_PAD_DOWN = 35, INPUT_PAD_LEFT = 36 };  /* крестовина */
enum {
  INPUT_AXIS_X = 64, INPUT_AXIS_Y = 65,      /* левый рычажок: вправо и вниз — больше */
  INPUT_AXIS_Z = 66, INPUT_AXIS_RX = 67, INPUT_AXIS_RY = 68, INPUT_AXIS_RZ = 69,  /* правый рычажок и курки: какие именно — зависит от модели */
  INPUT_AXIS_SLIDER = 70, INPUT_AXIS_DIAL = 71, INPUT_AXIS_RUDDER = 72, INPUT_AXIS_THROTTLE = 73, INPUT_AXIS_GAS = 74, INPUT_AXIS_BRAKE = 75
};
enum { INPUT_LIGHT_NUM = 1, INPUT_LIGHT_CAPS = 2, INPUT_LIGHT_SCROLL = 4 };

/* Сообщение источника. Клавиша: code — код, x — 1 нажата, 0 отпущена. Мышь: code — кнопки, x, y — сдвиг, wheel —
 * колесо. Боковое колесо мыши — отдельно: kind — INPUT_SIDE_WHEEL, x — сдвиг. Джойстик: code — кнопки, x, y — оси. Геймпад: code —
 * номер кнопки или ось INPUT_AXIS_…, x — 1 нажата, 0 отпущена или положение. kind = 0 — всё на этом устройстве отпущено.
 * Указатель сразу в нужное место: kind — INPUT_PLACE, x, y — доля экрана, как в INPUT_EV_PLACE, code — кнопки, wheel — колесо. Так
 * говорит мышь, которая знает место, а не сдвиг: сенсорный экран, планшет для рисования, компьютер из сети. С версии 1.5 */
enum { INPUT_SIDE_WHEEL = 16, INPUT_PLACE = 17 };
struct input_item { uint32_t device; uint8_t kind, code; uint16_t x, y, wheel; };

enum { INPUT_NET_PORT = 5079 };  /* здесь netinput ждёт компьютер; разговор — в modules/netinput/src/lib.rs */

/* Код клавиши — её место на клавиатуре, а не знак. Числа — из стандарта USB HID (таблица 0x07), поэтому
 * клавиатуре USB перевод не нужен. Здесь — те, которые удобнее назвать словом; буквы A–Z — 4…29, цифры
 * 1–9, 0 — 30…39. Цифровой блок без Num Lock присылает коды стрелок, Home, End и прочих. */
enum {
  INPUT_KEY_A = 4, INPUT_KEY_1 = 30, INPUT_KEY_0 = 39,
  INPUT_KEY_ENTER = 40, INPUT_KEY_ESC = 41, INPUT_KEY_BACKSPACE = 42, INPUT_KEY_TAB = 43, INPUT_KEY_SPACE = 44,
  INPUT_KEY_CAPS = 57, INPUT_KEY_F1 = 58, INPUT_KEY_F12 = 69, INPUT_KEY_PRINT = 70, INPUT_KEY_SCROLL = 71, INPUT_KEY_PAUSE = 72,
  INPUT_KEY_INSERT = 73, INPUT_KEY_HOME = 74, INPUT_KEY_PAGE_UP = 75, INPUT_KEY_DELETE = 76, INPUT_KEY_END = 77,
  INPUT_KEY_PAGE_DOWN = 78, INPUT_KEY_RIGHT = 79, INPUT_KEY_LEFT = 80, INPUT_KEY_DOWN = 81, INPUT_KEY_UP = 82,
  INPUT_KEY_NUM_LOCK = 83, INPUT_KEY_PAD_SLASH = 84, INPUT_KEY_PAD_ENTER = 88, INPUT_KEY_PAD_1 = 89, INPUT_KEY_PAD_DOT = 99,
  INPUT_KEY_MENU = 101,
  INPUT_KEY_LEFT_CTRL = 224, INPUT_KEY_LEFT_SHIFT = 225, INPUT_KEY_LEFT_ALT = 226, INPUT_KEY_LEFT_GUI = 227,
  INPUT_KEY_RIGHT_CTRL = 228, INPUT_KEY_RIGHT_SHIFT = 229, INPUT_KEY_RIGHT_ALT = 230, INPUT_KEY_RIGHT_GUI = 231,
  /* Громкость, музыка и прочие отдельные клавиши. Первые три — из той же таблицы, остальным в ней места нет: свои коды. */
  INPUT_KEY_MUTE = 127, INPUT_KEY_LOUDER = 128, INPUT_KEY_QUIETER = 129,
  INPUT_KEY_PLAY = 232 /* играть или остановить на время */, INPUT_KEY_STOP = 233, INPUT_KEY_PREVIOUS = 234, INPUT_KEY_NEXT = 235, INPUT_KEY_EJECT = 236,
  INPUT_KEY_BRIGHTER = 237, INPUT_KEY_DARKER = 238, INPUT_KEY_BACK = 239, INPUT_KEY_FORWARD = 240, INPUT_KEY_HOME_PAGE = 241,
  INPUT_KEY_SEARCH = 242, INPUT_KEY_MAIL = 243, INPUT_KEY_CALCULATOR = 244, INPUT_KEY_FILES = 245, INPUT_KEY_PLAYER = 246,
  INPUT_KEY_POWER = 247, INPUT_KEY_SLEEP = 248, INPUT_KEY_WAKE = 249
};
