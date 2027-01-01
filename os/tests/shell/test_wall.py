"""Обои: настоящие службы shell, screen, formats с модулями форматов, files и программа «Файлы»; диски — в памяти ПК."""
import io
import time
import unittest

from test_shell import Desk                                                             # он же находит остальные папки проверок
from disks import RealDisks
import host
from host import ABI
from PIL import Image

DARK, LIGHT = (0x10, 0x12, 0x1B), (0xE6, 0xEA, 0xF4)                                      # цвет стола в двух темах
SEA, FOREST = (20, 90, 200), (30, 160, 60)


def plain(color: tuple, kind: str = "JPEG", size: tuple = (1600, 1000)) -> bytes:
    out = io.BytesIO()
    Image.new("RGBA" if len(color) == 4 else "RGB", size, color).save(out, kind, **({"quality": 95} if kind == "JPEG" else {}))
    return out.getvalue()


TREE = {"Море.jpg": plain(SEA), "Лес.png": plain(FOREST, "PNG"), "Стекло.png": plain((0, 0, 0, 0), "PNG", (64, 36)), "Кот.webp": b"RIFF, but not a cat", "Письмо.txt": b"x"}


class WallTest(unittest.TestCase):
    def start(self, wall: str = "", tree: dict | None = None, modules: tuple = (), **settings) -> Desk:
        self.d = Desk(settings={"shell_wallpaper": wall, "shell_folder": "/evo"} | settings, disks={"evo": TREE if tree is None else tree}, real=RealDisks,
                      extra=("explorer", *modules), pictures=True)
        self.addCleanup(self.d.stop)
        self.d.see("Письмо.txt")
        return self.d

    def color(self, wanted: tuple, x: int = 620, y: int = 340, timeout: float = 30) -> None:
        # Обои — тысячи вызовов к подставному Tang, а он на Python: на свободном ПК это секунд пять, на занятом — втрое дольше.
        end = time.monotonic() + timeout
        while (got := self.d.tang.color(x, y)) is None or max(abs(a - b) for a, b in zip(got, wanted)) > 10:
            self.assertLess(time.monotonic(), end, (got, wanted, self.d.tang.lines()))
            time.sleep(0.01)

    def test_from_the_setting(self) -> None:
        d = self.start("/evo/Море.jpg")
        self.color(SEA)
        self.color(SEA, 1240, 20)
        d.see("Письмо.txt", "24.12.2026")                                               # значки и панель — на обоях
        d.settings.put("shell.wallpaper", "/evo/Лес.png")
        self.color(FOREST)
        d.settings.put("shell.wallpaper", "")
        self.color(DARK)
        d.settings.put("screen.theme", "light")
        self.color(LIGHT)

    def test_whole(self) -> None:
        """Целиком: широкая картинка — посередине, сверху и снизу — цвет темы."""
        d = self.start("/evo/Полоса.png", tree=TREE | {"Полоса.png": plain(SEA, "PNG", (1280, 320))}, shell_wallpaper_fit="inside")
        self.color(SEA)
        self.color(DARK, 620, 100)
        d.settings.put("shell.wallpaper.fit", "fill")
        self.color(SEA, 620, 100)

    def test_long_name_breaks_before_the_extension(self) -> None:
        """Имя значка в одну строку не помещается, а пробелов в нём нет: рвётся перед расширением, а не на последней букве."""
        d = self.start(tree=TREE | {"Испорченный.zip": b"PK"})
        d.see("Испорченный", ".zip", hidden=["Испорченный."])

    def test_absent_file(self) -> None:
        """Файла нет — цвет темы, и молча: диск мог быть не вставлен. Вставили — обои на месте."""
        d = self.start("/usb/Море.jpg")
        d.tang.settle()
        self.color(DARK)
        self.assertFalse(any("Не получилось" in line for line in d.tang.lines()))
        d.disks.attach("usb", {"Море.jpg": TREE["Море.jpg"]})
        self.color(SEA)
        d.disks.detach("usb")                                                           # картинка уже прочитана: диск ей не нужен
        time.sleep(2.5)
        self.color(SEA)

    def test_transparent(self) -> None:
        d = self.start("/evo/Стекло.png")
        self.color(DARK)
        d.settings.put("screen.theme", "light")                                         # сквозь прозрачное виден цвет новой темы
        self.color(LIGHT)

    def test_choose_on_the_desk(self) -> None:
        d = self.start()
        d.click("Море.jpg", button=2)
        d.click("Сделать обоями")
        self.color(SEA)
        d.click("Кот.webp", button=2)                                                   # не картинка: сказать и показать цвет темы
        d.click("Сделать обоями")
        d.see("Эта картинка не открывается", "Кот.webp")
        d.keyboard.press("esc")
        d.see(hidden=["Эта картинка"])
        self.color(DARK)
        d.click("Письмо.txt", button=2)
        d.see("Открыть", hidden=["Сделать обоями"])

    def test_choose_in_files(self) -> None:
        d = self.start()
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        client.call(client.open("app.files"), ABI["APP_OPEN"], data="/evo".encode())
        d.see("всего: 5")
        d.keyboard.type("мор")
        d.see("F9", "обои")
        d.keyboard.press("f9")
        self.assertTrue(self.until(lambda: d.settings.values.get("shell.wallpaper", (b"", 0))[0] == "/evo/Море.jpg".encode()), d.settings.values)
        self.color(SEA, 1240, 20)

    def until(self, what, timeout: float = 8) -> bool:
        end = time.monotonic() + timeout
        while not what():
            if time.monotonic() > end:
                return False
            time.sleep(0.01)
        return True

    def test_stays_under_windows(self) -> None:
        """Двум большим окнам и обоям памяти Tang не хватает — память отдаёт окно, которое ниже, а обои остаются на столе
        (решение пользователя 28.12.2026)."""
        d = self.start("/evo/Море.jpg")
        self.color(SEA, 1240, 20)
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk = client.open("screen")
        first = client.call(desk, ABI["SCREEN_OPEN"], 1000, 500, data="Первое".encode())[0][0]
        d.see("Первое")
        self.color(SEA, 1240, 20)                                                       # места хватило обоим
        second = client.call(desk, ABI["SCREEN_OPEN"], 1200, 600, data="Второе".encode())[0][0]
        d.see("Второе")
        self.color(SEA, 1240, 20)                                                       # обои на месте и при двух больших окнах
        client.call(desk, ABI["SCREEN_CLOSE"], first)
        self.color(SEA, 1240, 20)
        client.call(desk, ABI["SCREEN_CLOSE"], second)
        d.see(hidden=["Второе"])
        self.color(SEA)

    def test_screen_again(self) -> None:
        d = self.start("/evo/Море.jpg", screen_size="90")
        self.color(SEA)
        d.settings.put("screen.size", "100")                                            # экран поднят заново, картинка — под новый размер
        self.color(SEA, 1240, 20)
        d.see("Письмо.txt")

    def test_kept_on_the_os_disk(self) -> None:
        """Обои хранятся на диске самой ОС: карту с картинкой вынули — они на месте, и при другом масштабе тоже."""
        d = self.start("/evo/Море.jpg")
        self.color(SEA, 1240, 20)
        def kept() -> bool:
            """Лежит ли копия обоев на диске ОС."""
            try:
                return "wallpaper.raw" in d.disks.app.list("/sys/shell")
            except Exception:                                                           # папки ещё нет
                return False

        self.wait_for(kept)                                                             # готовая картинка — во flash
        size = len(d.disks.app.get("/sys/shell/wallpaper.raw"))
        self.assertGreater(size, 1280 * 720 * 2)                                        # точки во весь экран и заголовок
        d.disks.detach("evo")                                                           # карту вынули
        time.sleep(0.5)
        d.settings.put("screen.size", "90")                                             # экран поднят заново, картинка — из копии, уменьшенная
        self.color(SEA, 1100, 20)
        self.color(SEA, 100, 600)
        d.settings.put("screen.size", "100")
        self.color(SEA, 1240, 20)
        d.settings.put("shell.wallpaper", "")                                           # обои убрали — копия стёрта
        self.color(DARK)
        self.wait_for(lambda: not kept())

    def wait_for(self, what, timeout: float = 20) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end)
            time.sleep(0.05)

    def test_scale_there_and_back(self) -> None:
        """Сменили масштаб и тут же вернули, а диск медленный: картинка для промежуточного размера дочитывается уже на
        прежнем экране. Её лист не должен остаться на нём — иначе обои так и будут меньше экрана."""
        d = self.start("/evo/Море.jpg")
        self.color(SEA, 1240, 620)
        d.disks.disks["evo"][0].set(delay_ms=40)                                        # читать картинку — секунды, как с карты Evo
        d.settings.put("screen.size", "90")
        time.sleep(0.4)
        d.settings.put("screen.size", "100")                                            # назад, пока первое дело ещё читает
        time.sleep(4)
        d.disks.disks["evo"][0].set(delay_ms=0)
        self.color(SEA, 1240, 620)                                                      # обои снова во весь экран: и у правого края, над панелью
        d.settings.put("shell.wallpaper", "/evo/Лес.png")                               # и от прежних ничего не осталось поверх новых
        self.color(FOREST, 1240, 620)
        self.color(FOREST, 100, 100)
        d.see("Письмо.txt")

    def test_scale_with_a_window_open(self) -> None:
        """Размер картинки меняют из «Настроек», и их большое окно открыто: обои возвращаются вместе с прежним размером, не дожидаясь, пока его закроют."""
        d = self.start("/evo/Море.jpg", modules=("preferences",))
        self.color(SEA, 1240, 620)
        d.keyboard.press("win")
        d.click("Настройки")
        d.click("Экран")
        d.see("Размер картинки", hidden=["Начните печатать"])
        for size in ("95", "100", "90", "100"):
            d.settings.put("screen.size", size)
            d.see("Размер картинки", timeout=10)
            time.sleep(1)
            wide, high = 1280 * int(size) // 100, 720 * int(size) // 100
            laid = lambda: any(number > 1 and (s.width, s.height) == (wide, high) for number, s in d.tang.surfaces.items())  # noqa: B023, E731
            self.assertTrue(self.until(laid, 30), size)                                 # на маленьком экране окно закрывает почти весь стол: цвета не видно
            d.tang.settle()                                                             # обои — тысячи вызовов: новый размер не раньше, чем они легли
        self.color(SEA, 1240, 660)


    def test_scale_with_many_windows(self) -> None:
        """То же, а открыты ещё «Файлы» и консоль: обои не пропадают, и того, как они рисуются, не видно."""
        d = self.start("/evo/Море.jpg", modules=("preferences", "terminal"))
        self.color(SEA, 1240, 620)
        for name in ("Файлы", "Консоль"):
            d.keyboard.press("win")
            d.see("Начните печатать")
            d.click(name)
            d.see(hidden=["Начните печатать"])
        d.keyboard.press("win")
        d.click("Настройки")
        d.click("Экран")
        d.see("Размер картинки", hidden=["Начните печатать"])
        for size in ("90", "100"):
            d.settings.put("screen.size", size)
            d.see("Размер картинки", timeout=10)
            wide, high = 1280 * int(size) // 100, 720 * int(size) // 100
            laid = lambda: any(number > 1 and (s.width, s.height) == (wide, high) for number, s in d.tang.surfaces.items())  # noqa: B023, E731
            self.assertTrue(self.until(laid, 30), size)
            d.tang.settle()
        self.color(SEA, 1240, 660)


class SystemFolderTest(unittest.TestCase):
    """Системные папки SYSTEM31/… ОС молча не создаёт: если такой папки нет ни на одном диске, она спрашивает человека."""

    def start(self, **settings) -> Desk:
        self.d = Desk(settings=settings, disks={"evo": TREE}, real=RealDisks, extra=("explorer",))
        self.addCleanup(self.d.stop)
        self.program = host.Client("program", host.PROGRAM)
        self.addCleanup(self.program.stop)
        self.shell = self.program.open("shell")
        return self.d

    def ask(self, kind: bytes) -> None:
        self.program.call(self.shell, ABI["SHELL_FOLDER"], data=kind)

    def refused(self, kind: bytes) -> str:
        with self.assertRaises(host.OsError) as caught:
            self.ask(kind)
        return host.ERRORS[caught.exception.status]

    def test_ask_and_make(self) -> None:
        d = self.start()
        d.see("Карта Evo")
        self.ask(b"FONTS")
        d.see("Нет папки SYSTEM31/FONTS", "В ней лежат шрифты.", "Создать", "Отмена")
        time.sleep(0.5)
        self.assertNotIn("SYSTEM31", d.disks.app.list("/sys"))                            # пока человек не ответил, на дисках ничего нового
        self.assertNotIn("SYSTEM31", d.disks.app.list("/evo"))
        d.hand.click(*d.at("Создать"))
        d.see("Создать на диске")
        d.tang.settle()
        title = d.tang.where("Создать на диске")
        rows = {name: min((at for at in d.places(name) if at[1] > title[1]), key=lambda at: at[1]) for name in ("Диск ОС", "Карта Evo")}
        self.assertLess(rows["Диск ОС"][1], rows["Карта Evo"][1])                       # диск самой ОС — первым
        d.hand.click(rows["Карта Evo"][0] + 4, rows["Карта Evo"][1] - 4)
        end = time.monotonic() + 8
        while "SYSTEM31" not in d.disks.app.list("/evo"):
            self.assertLess(time.monotonic(), end)
            time.sleep(0.02)
        self.assertIn("FONTS", d.disks.app.list("/evo/SYSTEM31"))
        self.assertNotIn("SYSTEM31", d.disks.app.list("/sys"))
        self.assertEqual(self.refused(b"FONTS"), "OS_E_EXISTS")                         # папка уже есть — спрашивать не о чем

    def test_cancel_and_wrong_names(self) -> None:
        d = self.start()
        d.see("Карта Evo")
        for kind in (b"fonts", b"", b"A/B", b"X" * 17, b"\xFF"):
            self.assertEqual(self.refused(kind), "OS_E_BAD_VALUE", kind)
        self.ask(b"CACHE")
        d.see("Нет папки SYSTEM31/CACHE", "копии программ")
        d.hand.click(*d.at("Отмена"))
        d.see(hidden=["Нет папки"])
        time.sleep(0.5)
        self.assertNotIn("SYSTEM31", d.disks.app.list("/sys"))
        self.assertNotIn("SYSTEM31", d.disks.app.list("/evo"))

    def test_needed_file(self) -> None:
        """Файл, которого в ОС нет: спрашивают только о том, который она знает откуда взять, и не спрашивают, если он уже лежит."""
        d = self.start()
        d.see("Карта Evo")
        need = lambda name: self.program.call(self.shell, ABI["SHELL_NEED"], data=name)
        for name, why in ((b"OTHER.ROM", "OS_E_NOT_FOUND"), (b"", "OS_E_NOT_FOUND"), (b"\xFF", "OS_E_BAD_VALUE")):
            with self.assertRaises(host.OsError) as caught:
                need(name)
            self.assertEqual(host.ERRORS[caught.exception.status], why, name)
        need(b"YRW801.ROM")
        d.see("Нет файла YRW801.ROM", "Скачать", "Отмена")
        d.hand.click(*d.at("Отмена"))
        d.see(hidden=["Нет файла"])
        self.assertNotIn("SYSTEM31", d.disks.app.list("/evo"))
        for folder in ("/evo/SYSTEM31", "/evo/SYSTEM31/SOUNDFONTS"):
            d.disks.app.path("FOLDER", folder)
        d.disks.app.put("/evo/SYSTEM31/SOUNDFONTS/yrw801.rom", b"!")
        with self.assertRaises(host.OsError) as caught:
            need(b"YRW801.ROM")
        self.assertEqual(host.ERRORS[caught.exception.status], "OS_E_EXISTS")

    def test_no_format_modules(self) -> None:
        """Обои заданы, а модулей форматов нет вовсе: вместо «не картинка» ОС говорит, чего не хватает, и предлагает папку."""
        d = self.start(shell_wallpaper="/evo/Море.jpg", shell_folder="/evo")
        d.see("Нет папки SYSTEM31/FORMATS", "В ней лежат модули", "Создать")


if __name__ == "__main__":
    unittest.main()
