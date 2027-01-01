"""Игры самой Evo — SPG, hobeta, TRD, SCL — из «Файлов», со стола и из «Пуска»."""
import hashlib
import time

from test_shelf import ShelfCase                                                        # noqa: I001
from host import ABI

SPG, TRD, SCL, HOB = "/evo/GAMES/Elite.spg", "/evo/GAMES/Dizzy.trd", "/evo/GAMES/Saboteur.SCL", "/evo/GAMES/tetris.$C"
BACK = "В ОС вернёт RESET на Evo"
LOST = "Что игра сохранит, при RESET пропадёт"
USUAL = ABI["EVORUN_USUAL"]


def pack(way: int = 0, clock: int = 0, cache: int = 0, memory: int = ABI["EVORUN_128K"]) -> int:
    return way | clock << 8 | cache << 16 | memory << 24


def games() -> dict:
    return {"GAMES": {"Elite.spg": b"elite", "Dizzy.trd": b"dizzy", "Saboteur.SCL": b"saboteur", "tetris.$C": b"tetris", "note.txt": b"?"}}


class GamesTest(ShelfCase):
    def begin(self, evo: dict | None = None, **how):
        return self.start(evo=games() if evo is None else evo, **how)

    def played(self, *all_of_them) -> None:
        """Что запущено и с каким выбором."""
        want = [one if isinstance(one, tuple) else (one, USUAL) for one in all_of_them]
        self.wait(lambda: self.d.evorun.started == want)

    def menu(self) -> None:
        """Открыть «Пуск». Пока окно загрузки не ушло, он не открывается: нажать ещё раз."""
        self.d.keyboard.press("win")
        try:
            self.d.see("Начните печатать", timeout=3)
        except AssertionError:
            super().menu()

    def link(self, path: str, group: str = "games", data: bytes = b"dizzy", choice: int | None = None, number: int = 1) -> dict:
        lines = [path, group, hashlib.sha256(data).hexdigest(), "TITLE", "games"]
        return {f"shell_app_{number}": "\n".join(lines + ([] if choice is None else [f"{choice:08x}"]))}

    def saved(self, path: str) -> int:
        """Какой выбор записан у ярлыка этой дискеты."""
        for key, (value, _) in self.d.settings.values.items():
            fields = value.decode().split("\n")
            if key.startswith("shell.app.") and fields[0] == path:
                return int(fields[5], 16)
        raise AssertionError(self.links())

    # ---- Запуск ----

    def test_first_launch(self) -> None:
        d = self.begin()
        self.ask(SPG)
        d.see("«Elite» запускается в первый раз", "Добавить в программы", "Игры", BACK, hidden=["Частота", LOST])
        d.keyboard.press("\r")
        self.played(SPG)
        self.linked(**{SPG: "games"})
        d.see(hidden=["Загружается"])
        self.menu()
        d.click("Elite")                                                                # знакомая: сразу
        self.played(SPG, SPG)
        self.ask(HOB)
        d.see("«tetris» запускается в первый раз", BACK, hidden=["Частота"])
        d.click("Демо")
        d.click("Запустить")
        self.played(SPG, SPG, HOB)
        self.linked(**{SPG: "games", HOB: "demo"})

    def test_unsaved_disk(self) -> None:
        """Диск Evo не принял последнее записанное: игра не запускается, пока человек не согласится это потерять."""
        d = self.begin()
        d.evorun.refusal = ABI["OS_E_IO"], ABI["EVORUN_E_DISK"], list(d.disks.volumes).index("evo")
        for answer in ("Отмена", "Всё равно запустить"):
            self.ask(HOB)
            d.click("Запустить")
            d.see("Не всё сохранено", "«Карта Evo»", "пропадёт", hidden=["Загружается"])
            self.played()
            d.click(answer)
            d.see(hidden=["Не всё сохранено"])
        self.played(HOB)

    def test_game_on_busy_disk(self) -> None:
        """SHELL_OPEN из «Файлов». Игра на занятом диске, недоступен даже заголовок."""
        from fakes_shell import GuardedDisks
        d = self.begin(real=GuardedDisks)
        d.disks.block()
        d.disks.busy_path = SPG.encode()
        self.ask(SPG)
        d.see("console (PID 14)", "Отложить", "Остановить", hidden=["OS_E_BUSY"])
        self.assertEqual(d.evorun.looked, [])
        d.click("Отложить")
        d.see("Продолжим автоматически")
        d.disks.blocker = None
        d.see("«Elite» запускается в первый раз", BACK)
        self.played()
        d.click("Запустить")
        self.played(SPG)

    def test_guard_does_not_skip_game_options(self) -> None:
        """Отложили уже настроенную дискету. Сохраняются выбор и обычное подтверждение."""
        from fakes_shell import GuardedDisks
        d = self.begin(real=GuardedDisks)
        self.ask(TRD)
        d.click("TR-DOS")
        d.click("7 МГц")
        d.disks.block()
        d.click("Запустить")
        d.see("console (PID 14)", "Остановить", hidden=["Загружается"])
        d.click("Отложить")
        d.see("Продолжим автоматически")
        self.played()
        d.disks.blocker = None
        self.played((TRD, pack(way=1, clock=1)))
        self.assertEqual(d.evorun.stops, 0)

    def test_disk_options(self) -> None:
        d = self.begin()
        self.ask(TRD)
        d.see("«Dizzy» запускается в первый раз", "Начать с", "Диск (boot)", "TR-DOS", "Бейсик 128", "Частота", "3,5 МГц", "14+ МГц", "Память", "1024 КБ", "Кэш", "Включён", BACK, hidden=[LOST])
        d.click("TR-DOS")
        d.click("7 МГц")
        d.click("Включён")
        d.click("512 КБ")
        d.click("Запустить")
        first = pack(way=1, clock=1, cache=1, memory=0)
        self.played((TRD, first))
        self.linked(**{TRD: "games"})
        self.assertEqual(self.saved(TRD), first)
        self.menu()
        d.click("Dizzy")                                                                # из «Пуска» — сразу, с тем же выбором
        self.played((TRD, first), (TRD, first))
        self.ask(TRD)                                                                   # а из «Файлов» — окно, и выбор в нём прежний
        d.see("Как запустить «Dizzy»", "Частота", BACK, hidden=["Добавить в программы"])
        d.click("Бейсик 128")
        d.keyboard.press("\r")
        time.sleep(0.2)
        d.click("Запустить")
        second = pack(way=2, clock=1, cache=1, memory=0)
        self.played((TRD, first), (TRD, first), (TRD, second))
        self.wait(lambda: self.saved(TRD) == second)

    def test_keys_of_the_options(self) -> None:
        d = self.begin()
        self.ask(TRD)
        d.see("Частота")
        for letter, times in (("f", 3), ("m", 3), ("c", 1), ("b", 2), ("f", 1), ("b", 1), ("c", 1)):
            for _ in range(times):
                d.keyboard.press(letter)
        d.keyboard.press("\r")
        self.played((TRD, pack(memory=ABI["EVORUN_AUTO"])))                              # частота и способ прошли круг

    def test_scl_warns(self) -> None:
        d = self.begin(usb1={"disk.trd": b"other"})
        self.ask(SCL)
        d.see("«Saboteur» запускается в первый раз", BACK, LOST)
        d.click("Отмена")
        d.see(hidden=["запускается"])                                                   # иначе щелчок может достаться следующему окну
        self.ask("/usb1/disk.trd")                                                      # TRD не на диске Evo — тоже в памяти
        d.see("«disk» запускается в первый раз", LOST)
        d.keyboard.press("\r")
        self.played("/usb1/disk.trd")

    def test_declined_disk_is_remembered(self) -> None:
        d = self.begin()
        self.ask(TRD)
        d.click("Добавить в программы")
        d.click("14 МГц")
        d.click("Запустить")
        self.played((TRD, pack(clock=2)))
        self.linked(**{TRD: "-"})
        self.ask(TRD)
        d.see("Как запустить «Dizzy»")
        d.keyboard.press("\r")
        self.played((TRD, pack(clock=2)), (TRD, pack(clock=2)))
        self.menu()
        d.see("Консоль", hidden=["Dizzy"])

    def test_modes(self) -> None:
        d = self.begin(settings={"shell_newapps": "add"})
        self.ask(SPG)
        self.played(SPG)
        self.linked(**{SPG: "games"})
        self.ask(TRD)                                                                   # о группе не спрашивают, а как запускать — да
        d.see("Как запустить «Dizzy»", hidden=["Добавить в программы"])
        d.keyboard.press("\r")
        self.played(SPG, TRD)
        self.linked(**{SPG: "games", TRD: "games"})
        d.settings.put("shell.newapps", "no")
        time.sleep(0.3)
        self.ask(HOB)
        self.played(SPG, TRD, HOB)
        self.ask(SCL)
        d.see("Как запустить «Saboteur»")
        d.keyboard.press("\r")
        self.played(SPG, TRD, HOB, SCL)
        self.linked(**{SPG: "games", TRD: "games", SCL: "-"})

    # ---- Загрузка ----

    def test_loading(self) -> None:
        d = self.begin(settings=self.link(TRD))
        d.evorun.hold = True
        self.menu()
        d.click("Dizzy")
        d.see("Загружается «Dizzy»", BACK, "Отмена", hidden=["Начните печатать"])
        d.evorun.state = (320, 640)
        d.keyboard.press("win")                                                         # «Пуск» загрузке не мешает
        d.hand.click(20, 300)                                                           # и нажатие мимо окна её не бросает
        time.sleep(0.5)
        d.see("Загружается «Dizzy»", hidden=["Начните печатать"])
        self.assertEqual(d.evorun.stops, 0)
        d.evorun.finish()
        d.see(hidden=["Загружается", "Не получилось"])
        self.menu()                                                                     # Evo вернули сбросом — стол жив

    def test_loading_is_stopped(self) -> None:
        d = self.begin(settings=self.link(TRD))
        for how in ("Отмена", "esc"):
            with self.subTest(how):
                d.evorun.hold, d.evorun.stops = True, 0
                self.menu()
                d.click("Dizzy")
                d.see("Загружается «Dizzy»")
                d.keyboard.press("esc") if how == "esc" else d.click(how)
                self.wait(lambda: d.evorun.stops and not d.evorun.waiting)
                d.see(hidden=["Загружается", "Не получилось"])
                time.sleep(0.5)
                stops = d.evorun.stops
                time.sleep(0.5)
                self.assertEqual(d.evorun.stops, stops)                                 # больше не просим
        d.evorun.hold = False
        self.menu()
        d.click("Dizzy")
        self.wait(lambda: len(d.evorun.started) == 3)

    def test_refused(self) -> None:
        d = self.begin(settings=self.link(TRD))
        for status, why, detail, words in (("OS_E_NO_MEDIA", "EVORUN_E_NO_EVO", 0, ["Evo не отвечает:", "Dizzy.trd"]),
                                           ("OS_E_ABSENT", "EVORUN_E_OLD_AGENT", 0, ["На диске Evo старая OS.SPG"]),
                                           ("OS_E_IO", "EVORUN_E_ORDER", ABI["EVO_E_SD_SILENT"], ["Evo не справилась с загрузкой:", "Dizzy.trd ("]),
                                           ("OS_E_BUSY", None, 0, ["Сейчас грузится другая игра"]),
                                           ("OS_E_NO_MEDIA", "EVORUN_E_FILE", 0, ["Диска нет на месте:"]),
                                           ("OS_E_NO_MEMORY", None, 0, ["Не хватает памяти:"])):
            with self.subTest(why or status):
                d.evorun.refusal = (ABI[status], ABI[why] if why else 0, detail)
                self.menu()
                d.click("Dizzy")
                d.see("Не получилось", *words, hidden=["Загружается"])
                d.keyboard.press("esc")
                d.see(hidden=["Не получилось"])
        self.assertEqual(d.evorun.started, [])

    def test_bad_files(self) -> None:
        d = self.begin({"GAMES": {"a.spg": b"bad1", "b.spg": b"bad2", "c.spg": b"bad3", "d.trd": b"bad4", "e.$C": b"bad5", "f.$C": b"bad6"}})
        for name, words in (("a.spg", "Это не программа для Evo:"), ("b.spg", "Такой старый SPG"), ("c.spg", "SPG неизвестной версии:"), ("d.trd", "Файл испорчен или обрезан:"),
                            ("e.$C", "не помещается в память Evo:"), ("f.$C", "на место экрана Evo:")):
            with self.subTest(name):
                self.ask("/evo/GAMES/" + name)
                d.see("Не получилось", words, name, hidden=["запускается в первый раз"])
                d.keyboard.press("esc")
                d.see(hidden=["Не получилось"])
        self.assertEqual((d.evorun.started, self.links()), ([], {}))

    # ---- Меню ----

    def test_options_from_the_menu(self) -> None:
        d = self.begin(settings=self.link(TRD, group="=мои", choice=pack(clock=1)))
        self.menu()
        d.click("Dizzy", button=2)
        d.see("Запустить", "Показать в «Файлах»")
        d.click("Параметры запуска…")
        d.see("Как запустить «Dizzy»", "Запомнить", "Запустить", "Отмена")
        d.click("14+ МГц")
        d.click("Запомнить")
        d.see(hidden=["Как запустить"])
        self.wait(lambda: self.saved(TRD) == pack(clock=3))
        self.assertEqual((self.links(), d.evorun.started), ({TRD: "=мои"}, []))
        self.menu()
        d.click("Dizzy")
        self.played((TRD, pack(clock=3)))

    def test_no_options_for_other_files(self) -> None:
        d = self.begin(settings=self.link(SPG, data=b"elite"))
        self.menu()
        d.click("Elite", button=2)
        d.see("Запустить", "Убрать из «Пуска»", hidden=["Параметры запуска"])

    def test_desktop(self) -> None:
        d = self.begin(settings={"shell_folder": "/evo/GAMES"})
        x, y = d.at("Dizzy.trd")
        d.hand.click(x, y)
        d.hand.click(x, y)
        d.see("«Dizzy» запускается в первый раз")
        d.click("Отмена")
        d.click("note.txt", button=2)
        d.see("Открыть", hidden=["Добавить в программы", "Запустить"])
        d.keyboard.press("esc")
        d.click("Elite.spg", button=2)
        d.see("Запустить")
        d.click("Добавить в программы")
        d.see("Добавить «Elite» в программы", "Игры", hidden=[BACK, "Частота"])
        d.keyboard.press("\r")
        self.linked(**{SPG: "games"})
        self.assertEqual(d.evorun.started, [])

    def test_from_files(self) -> None:
        d = self.start(evo=games(), extra=("explorer",))
        self.client.call(self.client.open("app.files"), ABI["APP_OPEN"], data=b"/evo/GAMES")
        d.click("Dizzy", button=2)
        d.see("Запустить", "Добавить в программы", hidden=["Открыть"])
        d.click("Запустить")
        d.see("«Dizzy» запускается в первый раз", "Частота")
        d.keyboard.press("\r")
        self.played(TRD)

    # ---- Пропала ----

    def test_lost_and_found(self) -> None:
        d = self.begin({"GAMES": {"Другая.trd": b"other", "Dizzy.scl": b"wrong"}, "Мои": {"Сад.trd": b"dizzy"}}, settings=self.link(TRD, choice=pack(clock=2)))
        self.menu()
        d.click("Dizzy")
        d.see("«Dizzy» здесь больше нет", "Было здесь: Карта Evo › GAMES", "Удалить ярлык")
        d.click("Найти на дисках")
        self.played(("/evo/Мои/Сад.trd", pack(clock=2)))                                # узнали и под другим именем, и выбор прежний
        self.linked(**{"/evo/Мои/Сад.trd": "games"})
        self.assertFalse([path for path in d.evorun.looked if path.endswith("scl")])    # другие виды файлов не читаем

    def test_another_file(self) -> None:
        d = self.begin({"GAMES": {}, "NEW": {"dizzy.TRD": b"changed"}}, settings=self.link(TRD))
        self.menu()
        d.click("Dizzy")
        d.click("Найти на дисках")
        d.see("Вот что нашлось", "Карта Evo › NEW", "другой файл", hidden=["версия"])
        d.click("Карта Evo › NEW")
        self.played("/evo/NEW/dizzy.TRD")

    def test_disk_is_out(self) -> None:
        d = self.begin(settings=self.link("/usb1/Dizzy.trd"), usb1={"Dizzy.trd": b"dizzy"})
        d.disks.states["usb1"] = ABI["FILES_VOLUME_EMPTY"]
        self.menu()
        d.click("Dizzy")
        d.see("Диска с «Dizzy» нет на месте", "Вставьте диск")
        d.disks.states["usb1"] = ABI["FILES_VOLUME_READY"]
        self.played("/usb1/Dizzy.trd")

    def test_moved(self) -> None:
        d = self.begin({"GAMES": {}, "NEW": {"Dizzy.trd": b"dizzy"}}, settings=self.link(TRD, choice=pack(way=1)))
        self.ask("/evo/NEW/Dizzy.trd")                                                  # та же игра, только переехала
        self.played(("/evo/NEW/Dizzy.trd", pack(way=1)))
        self.linked(**{"/evo/NEW/Dizzy.trd": "games"})
        d.see(hidden=["запускается в первый раз"])
