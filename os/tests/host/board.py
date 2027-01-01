"""Память платы в модели: один запас страниц на все программы и службы.

Обычно проверка даёт модулю памяти сколько угодно. На плате её 26 МБ на всех, и программу может уронить сосед: 28.12.2026
«Просмотр» разбирал картинку, а упала игравшая рядом «Музыка» — ей не дали двух с половиной килобайтов. Такое видно,
только когда память общая. Board() включает её: страницы раздаются по правилам ядра (kernel/main/share.hpp), а
сколько их нужно, говорит настоящая куча ОС (sdk/heap.c), которая повторяет каждый запрос модуля.

Чего модель не знает сама, сказано числами: сколько страниц занимают код и данные каждой программы и сколько памяти
держат службы, которых в проверке заменяют подделки. Указатели на ПК вдвое длиннее, поэтому мелкие куски здесь
крупнее, чем на плате: ошибка — в сторону строгости.
"""
import ctypes as ct

import host

PAGE = 4096
PAGES = 26 * 1024 * 1024 // PAGE                                                        # kernel/main/main.cpp: память программ и служб
# Страницы кода и данных из файлов .elf сборки 30.12.2026.
IMAGE = {"screen": 152, "shell": 114, "formats": 28, "files": 23, "clipboard": 6, "library": 29, "explorer": 50, "preferences": 86, "music": 97, "viewer": 29,
         "jpeg": 13, "png": 11, "gif": 10, "bmp": 10, "webp": 20, "svg": 35, "wav": 12, "mp3": 19, "flac": 14, "ogg": 23, "aac": 42, "ay": 44, "saa": 13, "sid": 22,
         "opl": 38, "midi": 39, "tracker": 38, "plain": 7}
# Службы, вместо которых в проверке подделки: килобайты по команде modules на плате без дела, 28.12.2026.
OTHERS = {"audio": 232, "bluetooth": 388, "clock": 92, "console": 196, "evo": 184, "evoclock": 76, "evodisk": 1536, "evoinput": 32, "evorun": 180, "ftp": 132,
          "input": 172, "lastlog": 64, "light": 32, "net": 296, "netserial": 156, "netinput": 156, "nettime": 124, "programs": 196, "settings": 120, "smb": 308, "tangdisk": 128,
          "terminal": 188, "tls": 520, "update": 200, "wc": 40, "weather": 228, "wifi": 60, "zifi": 124}
BUSY = 1024                                                                             # сколько они добирают за работой: звук, сеть, погода


def folder(name: str):
    return next(place / name for place in (host.MODULES, host.OS_ROOT / "apps", host.OS_ROOT / "formats") if (place / name / "module.txt").is_file())


def pages(text: str) -> int:
    """«24M» и «48K» из module.txt — в страницах."""
    return int(text[:-1]) * {"K": 1024, "M": 1024 * 1024}[text[-1]] // PAGE


class Board:
    """Включить до того, как запущен первый процесс."""

    def __init__(self, total: int = PAGES, more: int = 0) -> None:
        """more — сколько ещё килобайтов занято чем-то посторонним."""
        self.kernel = host.host()
        self.kernel.host_board_pages.restype = ct.c_uint32
        self.kernel.host_board(total, (sum(OTHERS.values()) + BUSY + more) // 4)
        for name, image in IMAGE.items():
            lines = (folder(name) / "module.txt").read_text(encoding="utf-8").splitlines()
            about = dict(line.split(" ", 1) for line in lines if " " in line and not line.startswith("#"))
            self.kernel.host_size(name.encode(), image, pages(about.get("stack", "8K")), pages(about.get("memory", "24M")), int(about.get("kind") == "program"))
        self.total = total

    def off(self) -> None:
        self.kernel.host_board(0, 0)

    def held(self, name: str = "", most: bool = False) -> int:
        """Килобайты, которые держит процесс; без имени — все вместе. most — наибольшее за всё время."""
        return self.kernel.host_board_pages(int(most), name.encode()) * 4

    def free(self, least: bool = False) -> int:
        return self.total * 4 - self.held(most=least)

    def idle(self, name: str) -> int:
        """Сколько из этого — пустые блоки кучи: ими никто не пользуется, но ядру они не отданы."""
        return self.kernel.host_board_pages(2, name.encode()) * 4

    def _lines(self, what: int) -> list:
        room = ct.create_string_buffer(1 << 20)
        size = self.kernel.host_board_text(what, room, len(room))
        return [line.split(" ") for line in room.raw[:size].decode().splitlines()]

    def refused(self) -> list[tuple]:
        """Кому не дали памяти: имя, сколько байтов просил, сколько килобайтов было свободно, сколько килобайтов уже держал."""
        return [(name, int(asked), int(free) * 4, int(had) * 4) for name, asked, free, had in self._lines(0)]

    def fullest(self) -> dict:
        """Кто сколько килобайтов держал в самый тесный миг."""
        return {name: int(had) * 4 for name, had in sorted(self._lines(1), key=lambda line: -int(line[1]))}
