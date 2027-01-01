"""Стол, на котором есть все службы, о которых рассказывают «Настройки», и сама программа."""
import re
import time

import host
from fakes_preferences import JOURNAL, Apps, Audio, Bluetooth, Clock, Input, NetTime, Simple, Tls, Update, Weather
from host import ABI
from test_shell import NOW, SHELL, Desk

ROOT = SHELL.parent
OPTIONS = re.findall(r'Tab \{ name: "(\w+)".*?rows: &\[(.*?)\]', (ROOT / "common/options.rs").read_text(encoding="utf-8"), re.S)
TABS = [name for name, _ in OPTIONS]
ROWS = {name: re.findall(r'"([\w.]+)"', rows) for name, rows in OPTIONS}
START = {"shell_language": "ru", "input_languages": "ru en", "clock_zone": "Rome", "smb_user": "anna", "smb_password": "x", "net_name": "os31"}


class Prefs(Desk):
    def __init__(self, settings: dict | None = None, without=(), **how) -> None:
        self.input, self.audio, self.air, self.internet, self.tls, self.update = Input(), Audio(), Bluetooth(), NetTime(), Tls(), Update()
        self.journal, self.slots = Simple("journal", lambda request: b"" if request.arg[0] else JOURNAL), Simple("slots")
        self.degrees = 474                                                              # десятые доли градуса, как отвечает датчик
        self.thermometer = Simple("thermometer", ret=lambda: self.degrees & 0xFFFFFFFF)
        self.lastlog, self.time, self.apps_service, self.weather = Simple("lastlog"), Clock(NOW), Apps(), Weather()
        more = [self.audio, self.air, self.internet, self.tls, self.update, self.journal, self.slots, self.lastlog, self.weather, self.thermometer]
        for part in without:
            part = getattr(self, part)
            part.stop()
            more.remove(part)
        super().__init__(settings=START | (settings or {}), own={"clock": self.time, "keyboard": self.input, "programs": self.apps_service}, more=more, extra=("preferences",), **how)
        self.input.settings = self.weather.settings = self.settings
        self.window = self.parts[-1]
        self.client = host.Client("program", host.PROGRAM)

    def stop(self) -> None:
        self.client.stop()
        super().stop()

    def ask(self, what: str) -> None:
        self.client.call(self.client.open("app.settings"), ABI["APP_OPEN"], data=what.encode())

    def show(self, tab: str) -> None:
        self.see("Карта Evo")
        self.ask(tab)
        self.see("Дальше")

    def scroll(self, by: int) -> None:
        """Прокрутить колесом: оборот — три строки."""
        self.hand.to(700, 400)
        for _ in range(abs(by) // 120):
            self.input.move(wheel=-1 if by > 0 else 1)

    def press(self, row: str, button: str) -> None:
        """Нажать кнопку в той же строке, что и название."""
        self.see(row, button)
        end = time.monotonic() + 8
        while True:
            self.tang.settle()
            rows = [at for at in self.places(row) if at[0] > self.left()]
            near = [at for at in self.places(button) if at[0] > self.left() + 200 and any(-14 < at[1] - y < 34 for _, y in rows)]
            if near:
                break
            assert time.monotonic() < end, (row, button, self.tang.lines())
            time.sleep(0.02)
        self.hand.click(near[0][0] + 6, near[0][1] - 4)

    def title(self) -> str:
        """Название вкладки крупными буквами: без промежутков, потому что модель экрана расставляет их в крупном тексте по-своему."""
        self.tang.settle()
        first = self.left() + 60
        return "".join(letter for row in self.tang.rows() for x, y, letter in row if first < x < first + 460 and 60 < y < 100).replace(" ", "")

    def yes(self) -> None:
        """Ответить «Да»: эти же две буквы есть и в других словах, поэтому — те, что на одной строке с «Нет»."""
        self.see("Нет")
        self.tang.settle()
        x, y = [at for at in self.places("Да") if any(abs(at[1] - no[1]) < 3 and at[0] < no[0] for no in self.places("Нет"))][-1]
        self.hand.click(x + 6, y - 4)

    def switch(self, row: str) -> None:
        """Выключатель стоит у правого края строки."""
        found = []
        while not found:
            self.see(row)
            self.tang.settle()
            found = [at for at in self.places(row) if at[0] > self.left()]
        _, y = found[-1]
        self.hand.click(self.edge() - 30, y + 6)

    def gear(self, row: str) -> None:
        """Шестерёнка стоит слева от выключателя строки."""
        found = []
        while not found:
            self.see(row)
            self.tang.settle()
            found = [at for at in self.places(row) if at[0] > self.left()]
        _, y = found[-1]
        self.hand.click(self.edge() - 88, y + 6)

    def left(self) -> int:
        """Левый край содержимого вкладки: левее — список вкладок."""
        return self.edge() + 22 + 18 - min(1280 * int(self.settings.text("screen.size") or 100) // 100 - 32, 1120) + 250

    def edge(self) -> int:
        """Правый край управления: крайняя буква или место выключателя."""
        width = 1280 * int(self.settings.text("screen.size") or 100) // 100
        client = min(width - 32, 1120)
        return (width - client) // 2 + client - 22 - 18
