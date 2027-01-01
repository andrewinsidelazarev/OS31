"""Списки шрифтов и размеров, шрифты из сети — на стенде ОС: клавишами, мышью и настоящими файлами с сервера на этом ПК."""
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_texts import Bench                                                            # noqa: E402
from textdesk import FACES, FONTS                                                       # noqa: E402
from fontserver import FontServer                                                       # noqa: E402
from host import ABI, OsError                                                           # noqa: E402
from winnet import Net, Tls                                                             # noqa: E402

CTRL, SHIFT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"]
FOLDER = "/evo/SYSTEM31/FONTS"
GEORGIA = {name: (FONTS / name).read_bytes() for name in ("georgia.ttf", "georgiab.ttf", "georgiai.ttf", "georgiaz.ttf")}
STORE = Path(__file__).resolve().parents[2] / "target/catalog"                                          # скачанные файлы настоящего каталога; их может и не быть


class ListsTest(Bench):
    def shop(self, text: str = "раз два три\nвторая строка\n", tail: str = "", lie: dict | None = None, **how):
        """Стол, у которого есть сеть и каталог: в нём Georgia с сервера этого ПК и то, что в tail."""
        self.server = FontServer()
        self.addCleanup(self.server.stop)
        lines = ["version 1000", "font Georgia", "owner Проверка", *(self.server.line("file", name, data, **(lie or {}).get(name, {})) for name, data in GEORGIA.items())]
        nets = {"net": Net(), "tls": Tls()}
        d = self.start(text, own=nets, sheet=not text.startswith("{\\rtf"), extra={"catalog.txt": "\n".join([*lines, tail]).encode(), **how.pop("extra", {})}, **how)
        self.addCleanup(lambda: [net.stop() for net in nets.values()])
        return d

    def files(self) -> list[str]:
        """Файлы шрифтов на карте, кроме тех, что были."""
        return sorted(name for name in self.d.disks.app.list(FOLDER) if name not in FACES and name != "catalog.txt")

    def fonts(self) -> None:
        self.d.keyboard.press("f", CTRL | SHIFT)
        self.d.see(" МБ")
        self.d.tang.settle()

    def press(self, *keys: str) -> None:
        for key in keys:
            self.d.keyboard.press(key)
            time.sleep(0.02)

    def pick_georgia(self) -> None:
        self.fonts()
        self.press("g", "\r")

    # ---- Списки ----

    def test_pick_a_font(self) -> None:
        """Выбрали шрифт — столбец показывает его, буквы стали другой ширины, отмена возвращает прежний."""
        d = self.shop()
        d.see("Liberation Serif")
        d.keyboard.press("a", CTRL)
        self.fonts()
        self.press("up", "\r")                                                          # выше Serif — Sans
        d.see("Liberation Sans", hidden=["Можно скачать", "Liberation Serif"])
        d.keyboard.press("z", CTRL)
        d.see("Liberation Serif", hidden=["Liberation Sans"])
        self.assertEqual(self.saved(), "раз два три\nвторая строка\n")

    def test_font_list_by_letters(self) -> None:
        """Буква ведёт к шрифту на неё; Esc ничего не меняет и ничего не качает."""
        d = self.shop()
        self.fonts()
        self.press("g", "esc")
        d.see("Liberation Serif", hidden=["Можно скачать"])
        self.assertEqual(self.server.asked, [])                                         # само ничего не качается

    def test_sizes(self) -> None:
        d = self.shop()
        d.keyboard.press("p", CTRL | SHIFT)
        d.see("72", "48", "Размер букв  12")
        self.press("1", "0", ",", "5", "\r")                                            # первая цифра заменила «12» целиком
        d.see("Размер  10,5", hidden=["72"])
        d.keyboard.press("p", CTRL | SHIFT)
        d.see("72")
        self.press("3", "\r")                                                           # таких мелких букв не бывает
        d.see("бывает от 4", "до 200", "72")
        self.press("esc")
        d.see("Размер  10,5", hidden=["72"])
        d.click("Размер  10")
        d.click("26")
        d.see("Размер букв  26", hidden=["72"])

    def test_click_outside_only_closes(self) -> None:
        d = self.shop()
        d.keyboard.press("p", CTRL | SHIFT)
        d.see("72")
        d.hand.click(700, 400)
        d.see(hidden=["72"])
        d.keyboard.press("x")                                                           # курсор остался, где был, — в начале
        self.assertEqual(self.saved(), "xраз два три\nвторая строка\n")

    # ---- Скачивание ----

    def test_download(self) -> None:
        """Выбрали шрифт из каталога — он качается, а печатать можно дальше; готов — лёг на карту и появился среди своих."""
        d = self.shop()
        self.server.most = 100_000
        d.keyboard.press("a", CTRL)
        self.pick_georgia()
        d.see("Georgia:", " %", hidden=["Можно скачать"])
        d.keyboard.press("home", CTRL)
        d.keyboard.press("x")
        self.assertTrue(all(name.endswith(".new") for name in self.files()), self.files())
        self.server.most = None
        d.see("Georgia готов")
        self.assertEqual(self.files(), sorted(GEORGIA))
        for name, data in GEORGIA.items():
            self.assertEqual(d.disks.app.get(f"{FOLDER}/{name}"), data)
        self.assertEqual(self.saved(), "xраз два три\nвторая строка\n")
        d.see(hidden=["Georgia готов"])                                                 # сообщение уходит само
        d.keyboard.press("f", CTRL | SHIFT)
        d.tang.settle()
        self.assertFalse(any("Можно скачать" in line for line in d.tang.lines()))       # больше качать нечего: каталог был из одного шрифта
        self.assertEqual(len(self.server.asked), 4)

    def test_cancel(self) -> None:
        """Крестик на плашке: на карте не остаётся ничего; потом тот же шрифт можно скачать снова."""
        d = self.shop()
        self.server.most = 100_000
        self.pick_georgia()
        d.see("Georgia:", " %")
        w, h = d.hand.limit
        self.wait(lambda: self.files())
        d.hand.click(w - 29, h - 148 - 52 + 20)
        d.see(hidden=["Georgia:"])
        self.wait(lambda: not self.files())
        self.server.most = None
        self.pick_georgia()
        d.see("Georgia готов")
        self.assertEqual(self.files(), sorted(GEORGIA))

    def test_cancel_in_the_list(self) -> None:
        d = self.shop()
        self.server.most = 100_000
        self.pick_georgia()
        d.see("Georgia:", " %")
        self.wait(lambda: self.files())
        d.keyboard.press("f", CTRL | SHIFT)                                             # шрифт уже в тексте, поэтому стоит среди первых
        d.see("Georgia:")
        d.tang.settle()
        self.press("delete")
        d.see("МБ", hidden=["Georgia:"])
        self.wait(lambda: not self.files())

    def test_broken_line(self) -> None:
        """Связь оборвалась: на карте чисто, плашка говорит почему, «Повторить» качает снова."""
        d = self.shop()
        self.server.most, self.server.cut = 100_000, True
        self.pick_georgia()
        d.see("обрыв связи", "Повторить")
        self.assertEqual(self.files(), [])
        self.server.most, self.server.cut = None, False
        d.click("Повторить")
        d.see("Georgia готов")
        self.assertEqual(self.files(), sorted(GEORGIA))

    def test_wrong_file(self) -> None:
        """С сервера пришло не то, что в каталоге: на карту не попадает ничего, даже верные начертания."""
        d = self.shop(lie={"georgiaz.ttf": {"told": b"not this"}})
        self.pick_georgia()
        d.see("не тот файл", "Повторить", timeout=15)
        self.assertEqual(self.files(), [])
        d.hand.click(d.hand.limit[0] - 29, d.at("Georgia:")[1])                         # крестик — в той же строке, у правого края
        d.see(hidden=["Повторить"])

    def test_gone(self) -> None:
        d = self.shop()
        del self.server.files["/georgia.ttf"]
        self.pick_georgia()
        d.see("нет на сервере", "Повторить")
        self.assertEqual(self.files(), [])

    def test_strangers_file_stays(self) -> None:
        """На карте уже лежит чужой файл с таким именем: он остаётся, скачанный получает другое."""
        d = self.shop(extra={"georgiab.ttf": b"my own notes"})
        self.pick_georgia()
        d.see("Georgia готов")
        self.assertEqual(d.disks.app.get(f"{FOLDER}/georgiab.ttf"), b"my own notes")
        self.assertEqual(self.files(), sorted([*GEORGIA, "georgiab-2.ttf"]))
        self.assertEqual(d.disks.app.get(f"{FOLDER}/georgiab-2.ttf"), GEORGIA["georgiab.ttf"])

    def test_download_while_a_window_is_open(self) -> None:
        """Шрифт дошёл, пока открыт вопрос или выбор файла: окно не страдает, а шрифт появляется после него."""
        d = self.shop()
        self.server.most = 100_000
        self.pick_georgia()
        d.see("Georgia:", " %")
        d.keyboard.press("o", CTRL)
        d.see("Имя файла")
        self.server.most = None
        self.wait(lambda: self.files() == sorted(GEORGIA))
        d.tang.settle()
        d.see("Имя файла", hidden=["Georgia готов"])
        d.keyboard.press("esc")
        d.see("Georgia готов", hidden=["Имя файла"])

    # ---- Чужие шрифты ----

    @unittest.skipUnless((STORE / "microsoft/arial32.exe").is_file(), "нет скачанного пакета")
    def test_foreign_font(self) -> None:
        pack = (STORE / "microsoft/arial32.exe").read_bytes()
        server = FontServer()
        self.addCleanup(server.stop)
        tail = "\n".join(["font Arial", "owner Microsoft", "ask corefonts.sourceforge.net/eula.htm", server.line("pack", "old/arial32.exe", pack)])
        server.moved["/old/arial32.exe"] = f"http://127.0.0.1:{server.port}/new/arial32.exe"  # SourceForge всегда отсылает на зеркало
        server.files["/new/arial32.exe"] = server.files.pop("/old/arial32.exe")
        d = self.shop(tail=tail)
        self.fonts()
        self.press("a", "\r")
        d.see("Microsoft", "corefonts.sourceforge.net/eula.htm", "Согласен, скачать")
        self.press("\r")                                                                # выбрана «Отмена»
        d.see("Liberation Serif", hidden=["Согласен, скачать"])
        self.assertEqual(server.asked, [])
        self.fonts()
        self.press("a", "\r")
        d.click("Согласен, скачать")
        d.see("Arial готов", hidden=["Согласен, скачать"], timeout=15)
        self.assertEqual([name.lower() for name in self.files()], ["arial.ttf", "arialbd.ttf", "arialbi.ttf", "ariali.ttf"])
        d.see("Arial")
        self.assertEqual(server.asked, ["/old/arial32.exe", "/new/arial32.exe"])

    @unittest.skipUnless((STORE / "free").is_dir(), "нет скачанных шрифтов")
    def test_built_in_catalog(self) -> None:
        """Каталог внутри программы: адреса его строк ведут туда, где лежат те самые файлы (сервер здесь — этот ПК)."""
        server = FontServer()
        self.addCleanup(server.stop)
        base = next(line.split()[1] for line in (Path(__file__).resolve().parents[2] / "fonts.txt").read_text(encoding="utf-8").splitlines() if line.startswith("base "))
        lines = (Path(__file__).resolve().parents[2] / "fonts.txt").read_text(encoding="utf-8").splitlines()
        start = lines.index("font PT Serif")
        wanted = [line.split()[1] for line in lines[start + 1:next(i for i in range(start + 1, len(lines) + 1) if i == len(lines) or lines[i].startswith("font "))] if line.startswith("file ")]
        for path in wanted:
            data = next((STORE / "free").rglob(path.rsplit("/", 1)[1])).read_bytes()
            server.files["/" + (base + path).split("/", 3)[3]] = data
        nets = {"net": Net(), "tls": Tls()}
        for net in nets.values():
            net.names = {base.split("/")[2]: server.port}
        d = self.start(own=nets, sheet=True)
        self.addCleanup(lambda: [net.stop() for net in nets.values()])
        self.fonts()
        names = [line[5:] for line in lines if line.startswith("font P")]
        self.press(*"p" * (names.index("PT Serif") + 1), "\r")
        d.see("PT Serif готов", timeout=15)
        self.assertEqual(self.files(), sorted(path.rsplit("/", 1)[1] for path in wanted))
        self.fonts()                                                                    # и он теперь среди своих, а каталог остался

    def test_no_card_for_writing(self) -> None:
        """Карта закрыта от записи: говорим это, а не молчим."""
        d = self.shop(flags=ABI["BLOCK_FLAG_READ_ONLY"])
        self.pick_georgia()
        d.see("нет карты", "Повторить")


if __name__ == "__main__":
    unittest.main(verbosity=2)
