"""Консоль ОС на экране компьютера: клавиши — на плату, ответ и журнал — на экран. Плата — на кабеле USB или в домашней сети.

Запускать через console.ps1. Выход — Ctrl+]. Плату перезапустили или вынули — программа ждёт её и продолжает.
"""
import codecs
import ctypes
import msvcrt
import sys
import threading
import time
from ctypes import wintypes

import serial

import netline

KEYS = {"H": "\x1b[A", "P": "\x1b[B", ";": "\x1b[11~"}                                    # вверх и вниз — прежние команды, F1 — помощь
SCREEN, KEYBOARD = -11, -10


def console_mode(handle: int, on: int, off: int) -> int:
    """Изменить режим окна консоли Windows; вернуть прежний."""
    kernel = ctypes.windll.kernel32
    kernel.GetStdHandle.restype = wintypes.HANDLE
    place, mode = wintypes.HANDLE(kernel.GetStdHandle(handle)), wintypes.DWORD()
    kernel.GetConsoleMode(place, ctypes.byref(mode))
    kernel.SetConsoleMode(place, mode.value & ~off | on)
    return mode.value


class Cable:
    """Плата на кабеле USB."""

    def __init__(self, port: str) -> None:
        self.name, self.link = port, None

    def open(self) -> None:
        self.link = serial.Serial()
        self.link.port, self.link.timeout, self.link.write_timeout = self.name, 0.05, 1
        self.link.dtr = self.link.rts = False                                           # это кнопки BOOT и RESET платы: не нажимать
        self.link.open()

    def close(self) -> None:
        self.link.close()

    def read(self) -> bytes:
        return self.link.read(max(1, self.link.in_waiting))

    def write(self, text: bytes) -> None:
        self.link.write(text)


class Board:
    def __init__(self, line) -> None:
        self.line, self.ready = line, False

    def listen(self) -> None:
        """Всё, что говорит плата, — на экран."""
        letters, first, told = codecs.getincrementaldecoder("utf-8")("replace"), True, False
        while True:
            try:
                if not self.ready:
                    self.line.open()
                    self.ready = True
                    if isinstance(self.line, netline.NetLine) and netline.saved_code(self.line.name) != self.line.code:
                        netline.save_code(self.line.name, self.line.code)               # подошёл — запомнить
                    if first or told or isinstance(self.line, netline.NetLine):
                        self.line.write(b"\r")                                          # пустая команда: плата покажет приглашение
                    first = told = False
                text = letters.decode(self.line.read())
            except netline.Refused as error:                                            # ждать нечего: код не тот или консоль закрыта
                print(f"\r\nRefused: {error}. Exit: Ctrl+]\r", flush=True)
                return
            except (OSError, serial.SerialException) as error:
                if self.ready:
                    self.line.close()
                self.ready = False
                if first and not told:
                    busy = "PermissionError" in str(error)
                    print(f"{self.line.name} is used by another program. Waiting…" if busy else f"No board on {self.line.name}. Waiting…", flush=True)
                    told = True
                time.sleep(0.3)
                continue
            sys.stdout.write(text)
            sys.stdout.flush()

    def send(self, text: str) -> None:
        try:
            if self.ready:
                self.line.write(text.encode("utf-8", "replace"))
        except (OSError, serial.SerialException):
            pass                                                                        # платы сейчас нет: клавиша пропала


def line_to(place: str):
    """COM15 — кабель; адрес — домашняя сеть."""
    if place.upper().startswith("COM"):
        return Cable(place)
    code = "" if "--new-code" in sys.argv else netline.saved_code(place)
    code = code or input("Code of the board (update lan on shows it): ")
    return netline.NetLine(place, code, netline.FROM_START if "--journal" in sys.argv else netline.NEW_ONLY)


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8", newline="")
    line = line_to(sys.argv[1] if len(sys.argv) > 1 else "COM15")
    print("OS console. F1: commands. Tab: finish a word. Exit: Ctrl+].\r")
    screen = console_mode(SCREEN, 0x0005, 0)                                            # понимать управляющие коды терминала
    keyboard = console_mode(KEYBOARD, 0, 0x0001)                                        # управляющие клавиши читаем сами
    board = Board(line)
    threading.Thread(target=board.listen, daemon=True).start()
    try:
        while (key := msvcrt.getwch()) != "\x1d":
            if key == "\x03":                                                          # Ctrl+C остаётся в окне Windows
                continue
            if key in "\x00\xe0":                                                       # клавиша без буквы — две посылки
                key = KEYS.get(msvcrt.getwch(), "")
            elif "\ud800" <= key < "\udc00":                                            # редкий знак — тоже две: половины одной буквы
                key = (key + msvcrt.getwch()).encode("utf-16", "surrogatepass").decode("utf-16", "replace")
            board.send(key)
    finally:
        console_mode(SCREEN, screen, 0xFFFF)
        console_mode(KEYBOARD, keyboard, 0xFFFF)
        print("\r")


main()
