"""Обои: настоящие службы shell, screen, pictures, files и программа «Файлы»; диски — в памяти ПК."""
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
    def start(self, wall: str = "", tree: dict | None = None, **settings) -> Desk:
        self.d = Desk(settings={"shell_wallpaper": wall, "shell_folder": "/evo"} | settings, disks={"evo": TREE if tree is None else tree}, real=RealDisks, extra=("explorer",))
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
        d.see("сделать обоями")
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

    def test_gives_way_to_windows(self) -> None:
        """Окну не хватает памяти Tang — на столе остаётся цвет темы, а когда окно закрыли, обои возвращаются сами."""
        d = self.start("/evo/Море.jpg")
        self.color(SEA, 1240, 20)
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk = client.open("screen")
        first = client.call(desk, ABI["SCREEN_OPEN"], 1000, 500, data="Первое".encode())[0][0]
        d.see("Первое")
        self.color(SEA, 1240, 20)                                                       # места хватило обоим
        second = client.call(desk, ABI["SCREEN_OPEN"], 1200, 600, data="Второе".encode())[0][0]
        self.color(DARK, 1240, 20)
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


if __name__ == "__main__":
    unittest.main()
