"""«Просмотр»: настоящие shell, screen, files, formats с модулями форматов и сама программа; диски — в памяти ПК.

На плате «Просмотр» — приложение на диске ОС, и запускает его оболочка. Здесь его код запущен заранее: он говорит оболочке
«я показываю файлы», и дальше всё идёт как на плате, когда программа уже работает, — файл приходит ей событием.
"""
import io
import time
import unittest

from test_shell import Desk                                                             # он же находит остальные папки проверок
from disks import RealDisks
import formatbench
import host
from host import ABI
from PIL import Image

SEA, FOREST = (20, 90, 200), (30, 160, 60)
LETTER = ("Первая строка письма.\nВторая строка: в ней слово маяк.\n\nЧетвёртая, тоже со словом Маяк, и ещё раз маяк.\n"
          + "".join(f"Строка номер {number}\n" for number in range(5, 61)))


def noise(width: int, height: int) -> bytes:
    """Картинка, которая почти не сжимается: файл большой, и читается он долго."""
    out = io.BytesIO()
    Image.effect_noise((width, height), 90).convert("RGB").save(out, "PNG")
    return out.getvalue()


def plain(color: tuple, kind: str = "JPEG", size: tuple = (1600, 1000)) -> bytes:
    out = io.BytesIO()
    Image.new("RGB", size, color).save(out, kind, **({"quality": 95} if kind == "JPEG" else {}))
    return out.getvalue()


TREE = {"Море.jpg": plain(SEA), "Лес.png": plain(FOREST, "PNG"), "Письмо.txt": LETTER.encode("cp1251"), "Пусто.txt": b"", "a.bin": b"\0\1\2" * 50}


class ViewerTest(unittest.TestCase):
    def start(self, tree: dict = TREE) -> Desk:
        self.d = Desk(disks={"evo": tree}, real=RealDisks, pictures=(*formatbench.PICTURES, "plain"))
        self.addCleanup(self.d.stop)
        self.d.see("Карта Evo")
        self.viewer = host.Module("viewer", folder=host.OS_ROOT / "apps" / "viewer")
        self.addCleanup(self.stop_viewer)
        self.program = host.Client("program", host.PROGRAM, "programs files")
        self.addCleanup(self.program.stop)
        self.shell = self.program.open("shell")
        time.sleep(0.5)                                                                 # программа успевает сказать оболочке, что показывает файлы
        return self.d

    def stop_viewer(self) -> None:
        self.assertEqual(self.viewer.faults(), 0, host.journal())
        self.viewer.stop()

    def show(self, path: str) -> None:
        """Как Enter или двойной щелчок по файлу: открыть его просит оболочку."""
        self.program.call(self.shell, ABI["SHELL_OPEN"], data=path.encode())

    def color(self, wanted: tuple, x: int = 640, y: int = 300, timeout: float = 30) -> None:
        end = time.monotonic() + timeout
        while (got := self.d.tang.color(x, y)) is None or max(abs(a - b) for a, b in zip(got, wanted)) > 10:
            self.assertLess(time.monotonic(), end, (got, wanted, self.d.tang.lines()))
            time.sleep(0.01)

    def test_tab_goes_as_we_read(self) -> None:
        """Tab обходит кнопки сверху вниз и слева направо: первой — «Перенос», за ней «Крупно», а F11 с края окна — последней."""
        d = self.start()
        self.show("/evo/Письмо.txt")
        d.see("Первая строка письма.", "F11")
        d.keyboard.press("\t", ABI["INPUT_SHIFT"])                                      # с конца
        d.keyboard.press("\r")
        self.d.see(hidden=["Просмотр"])                                                 # весь экран: заголовка окна нет
        d.keyboard.press("esc")
        d.see("Просмотр", "Первая строка письма.")

    def test_without_a_file(self) -> None:
        """«Просмотр» выбрали в списке программ, файла нет: окно говорит, как сюда попадают файлы, а не стоит пустым."""
        d = self.start()
        d.see("Просмотр", "Файл не выбран", "Откройте картинку или текст в «Файлах»")
        self.show("/evo/Лес.png")
        d.see("Лес.png", "1 из 2", hidden=["Файл не выбран"])

    def test_pictures(self) -> None:
        d = self.start()
        self.show("/evo/Лес.png")
        d.see("Просмотр", "Лес.png", "1600 × 1000", "1 из 2", "Сделать обоями", "F11")
        d.keyboard.press("f11")                                                         # на весь экран: рамки и заголовка нет
        self.color(FOREST)
        d.keyboard.press("right")                                                       # следующая картинка той же папки
        self.color(SEA)
        d.keyboard.press("esc")                                                         # Esc возвращает в окно
        d.see("Просмотр", "Море.jpg", "2 из 2", hidden=["Лес.png"])
        d.keyboard.press("right")                                                       # дальше некуда
        d.keyboard.press("left")
        d.see("Лес.png", "1 из 2", hidden=["Море.jpg"])
        d.keyboard.press("pgdn")                                                        # «страница» у картинок — соседняя картинка
        d.see("Море.jpg", "2 из 2", hidden=["Лес.png"])
        d.keyboard.press("pgup")
        d.see("Лес.png", "1 из 2", hidden=["Море.jpg"])
        d.click("Сделать обоями")
        end = time.monotonic() + 8
        while d.settings.text("shell.wallpaper") != "/evo/Лес.png":
            self.assertLess(time.monotonic(), end)
            time.sleep(0.02)

    def test_torn_picture(self) -> None:
        """Половина файла: видно, что прочиталось, и сказано, что это не вся картинка."""
        whole = plain(SEA)
        d = self.start({"Море.jpg": whole, "Половина.jpg": whole[:len(whole) // 2]})
        self.show("/evo/Половина.jpg")
        d.see("Половина.jpg", "Повреждён, видна часть", "1600 × 1000")
        self.show("/evo/Море.jpg")
        d.see("Море.jpg", "1600 × 1000", hidden=["Файл повреждён"])
        d.keyboard.press("f9")                                                          # обои — той же клавишей, что и в «Файлах»
        end = time.monotonic() + 8
        while d.settings.text("shell.wallpaper") != "/evo/Море.jpg":
            self.assertLess(time.monotonic(), end)
            time.sleep(0.02)

    def test_full_screen_while_reading(self) -> None:
        """F11 нажали, пока файл ещё читается: нажатие не пропадает — картинка появится сразу на весь экран."""
        d = self.start()
        disk = d.disks.disks["evo"][0]
        disk.set(delay_ms=40)
        self.show("/evo/Море.jpg")
        d.see("Читаем")
        d.keyboard.press("f11")
        d.see("Читаем", hidden=["Просмотр"])
        disk.set(delay_ms=0)
        self.color(SEA, y=10)
        d.keyboard.press("esc")
        d.see("Просмотр", "Море.jpg")

    def test_reading_is_seen(self) -> None:
        """Снимок с медленного диска: под именем файла — сколько уже прочитано, и число только растёт. Прочитали — полосы нет."""
        d = self.start({"Шум.png": noise(700, 500)})
        disk = d.disks.disks["evo"][0]
        disk.set(delay_ms=12)
        self.show("/evo/Шум.png")
        d.see("Читаем", "Шум.png")
        seen, end = [], time.monotonic() + 40
        while not any("700 × 500" in line for line in d.tang.lines()):
            self.assertLess(time.monotonic(), end, d.tang.lines())
            seen += [int(line[:-2]) for line in d.tang.lines() if line.endswith(" %") and line[:-2].isdigit()][:1]
            if len(set(seen)) > 6:
                disk.set(delay_ms=0)
            time.sleep(0.05)
        self.assertEqual(seen, sorted(seen))
        self.assertGreater(len(set(seen)), 4, seen)
        self.assertFalse([line for line in d.tang.lines() if line.endswith(" %") and line[:-2].isdigit()])

    def test_leafing_with_little_memory(self) -> None:
        """Шесть больших картинок подряд, а памяти программе — столько, сколько ей остаётся на плате."""
        colors = [(200 - 30 * at, 60 + 25 * at, 40 + 40 * (at % 3)) for at in range(6)]
        d = self.start({f"{at}.jpg": plain(color) for at, color in enumerate(colors)})
        self.viewer.room(5 << 20)                                                       # нынешняя, следующая — и всё
        self.show("/evo/0.jpg")
        d.see("1 из 6")
        for at in range(1, 6):                                                          # вперёд — в окне
            d.keyboard.press("right")
            d.see(f"{at}.jpg", f"{at + 1} из 6", timeout=20)
            d.tang.settle()
        d.keyboard.press("f11")
        self.color(colors[5])
        for at in reversed(range(5)):                                                   # назад — на весь экран
            d.keyboard.press("left")
            self.color(colors[at])
        self.assertLess(self.viewer.memory()[0], 4 << 20)                               # недавних осталось столько, чтобы хватило следующей

    def test_little_memory_smaller_picture(self) -> None:
        """Целиком картинка не помещается: программа берёт её мельче, а для полного экрана потом просит ещё раз."""
        d = self.start()
        self.show("/evo/Лес.png")
        d.see("Лес.png", "1 из 2")
        d.tang.settle()
        whole = self.viewer.memory()[0]
        self.viewer.room(whole + 50_000)                                                # и прежнюю картинку отпустит — целиком новой не хватит
        d.keyboard.press("right")
        d.see("Море.jpg", "2 из 2", hidden=["Не хватило памяти", "Читаем"])
        d.tang.settle()
        self.assertLess(self.viewer.memory()[0], whole - 400_000)
        self.viewer.room(0)
        d.keyboard.press("f11")
        self.color(SEA)
        end = time.monotonic() + 10
        while self.viewer.memory()[0] < whole - 100_000:                                # теперь она в полный размер
            self.assertLess(time.monotonic(), end, self.viewer.memory())
            time.sleep(0.02)
        d.tang.settle()
        self.color(SEA)

    def test_no_memory_is_not_a_crash(self) -> None:
        """Места нет и под самую маленькую: программа об этом говорит и пробует ещё раз, когда попросят."""
        d = self.start()
        self.viewer.room(self.viewer.memory()[0] + 100_000)
        self.show("/evo/Лес.png")
        d.see("Не хватило памяти", "Лес.png", "Повторить")
        self.viewer.room(0)
        d.click("Повторить")
        d.see("1 из 2", hidden=["Не хватило памяти"])
        d.keyboard.press("f11")
        self.color(FOREST)

    def test_text(self) -> None:
        d = self.start()
        self.show("/evo/Письмо.txt")
        d.see("Просмотр", "Письмо.txt", "Первая строка письма.", "CP1251", "Строка 1 из 60", "Перенос", "Крупно", "Поиск", "По странице")
        d.keyboard.press("pgdn")
        d.see(hidden=["Первая строка письма."])
        d.keyboard.press("home")
        d.see("Первая строка письма.", "Строка 1 из 60")
        d.keyboard.press("pgdn")
        d.see("Строка 17 из 60", hidden=["Первая строка письма."])
        d.keyboard.press("f11")                                                         # текст — тоже на весь экран: рамки и заголовка нет
        d.see("Письмо.txt", "CP1251", "В окно", "Строка 17 из 60", hidden=["Просмотр", "Первая строка письма."])   # читаем с того же места
        d.keyboard.press("esc")                                                         # Esc возвращает в окно
        d.see("Просмотр", "Весь экран", "Строка 17 из 60")
        d.keyboard.press("home")
        d.see("Первая строка письма.", "Строка 1 из 60")
        d.keyboard.press("f", ABI["INPUT_CTRL"])                                         # поиск
        d.see("Найти в тексте")
        d.keyboard.type("маяк")
        d.see("1 из 3", "Дальше", "Назад", "Закрыть поиск")                              # большие и маленькие буквы не различаются
        d.keyboard.press("\r")
        d.see("2 из 3")
        d.keyboard.press("\r")
        d.keyboard.press("\r")
        d.see("1 из 3", "Строка 2 из 60")                                               # после последнего — снова первое; строка — та, где найдено
        d.click("Дальше")
        d.see("2 из 3", "Строка 4 из 60")
        d.keyboard.press("\r")                                                          # кнопку нажали мышью, а Enter по-прежнему листает
        d.see("3 из 3")
        d.keyboard.press("\r")
        d.see("1 из 3")
        d.keyboard.type("ъ")
        d.see("Ничего не найдено")
        d.keyboard.press("esc")
        d.see("По странице", hidden=["Ничего не найдено"])
        d.click("CP1251")                                                               # список кодировок
        d.see("UTF-8", "CP866", "KOI8-R", "Выбрать")
        d.click("CP866")
        d.see("CP866", hidden=["Первая строка письма.", "KOI8-R"])                       # в чужой кодировке — уже не слова

    def test_search_in_another_encoding(self) -> None:
        """Сменили кодировку, пока что-то искали: ищется то же слово, но уже в новом тексте."""
        d = self.start()
        self.show("/evo/Письмо.txt")
        d.see("Первая строка письма.", "CP1251")
        d.keyboard.press("f", ABI["INPUT_CTRL"])
        d.keyboard.type("маяк")
        d.see("1 из 3")
        d.click("CP1251")
        d.click("CP866")
        d.see("CP866", "Ничего не найдено", hidden=["1 из 3"])
        d.click("CP866")
        d.click("CP1251")
        d.see("CP1251", "1 из 3", "Первая строка письма.")

    def test_theme_keeps_the_place(self) -> None:
        """Сменилась тема: текст остаётся на том же месте, в той же кодировке и с тем же поиском."""
        d = self.start()
        self.show("/evo/Письмо.txt")
        d.see("Первая строка письма.")
        d.click("CP1251")
        d.click("KOI8-R")
        d.see("KOI8-R", hidden=["Первая строка письма."])
        d.keyboard.press("pgdn")
        d.see("Строка 17 из 60")
        d.settings.put("screen.theme", "light")
        time.sleep(1)
        d.see("KOI8-R", "Строка 17 из 60")

    def test_replaced_picture(self) -> None:
        """Пока смотрели соседнюю картинку, файл заменили другим: вернулись к нему — на экране новый."""
        d = self.start()
        self.show("/evo/Лес.png")
        d.see("Лес.png", "1 из 2")
        d.keyboard.press("f11")
        self.color(FOREST)
        d.keyboard.press("right")
        self.color(SEA)
        d.disks.app.put("/evo/Лес.png", plain((210, 40, 40), "PNG", (800, 500)))
        d.keyboard.press("left")
        self.color((210, 40, 40))

    def test_neighbours_in_the_menu(self) -> None:
        d = self.start()
        self.show("/evo/Лес.png")
        d.see("1 из 2")
        d.hand.click(640, 300, button=2)
        d.see("Следующая", hidden=["Предыдущая"])
        d.click("Следующая")
        d.see("Море.jpg", "2 из 2")

    def test_one_window(self) -> None:
        d = self.start()
        self.show("/evo/Письмо.txt")
        d.see("Первая строка письма.")
        titles = sum("Просмотр" in line for line in d.tang.lines())                      # заголовок окна и его кнопка на панели
        self.show("/evo/Море.jpg")                                                      # второй файл — в том же окне
        d.see("Море.jpg", "2 из 2", hidden=["Первая строка письма."])
        self.assertEqual(sum("Просмотр" in line for line in d.tang.lines()), titles)
        self.show("/evo/Пусто.txt")
        d.see("Файл пуст", "Пусто.txt")
        d.keyboard.press("esc")                                                         # Esc закрывает окно — программа кончается
        d.see(hidden=["Просмотр", "Файл пуст"])


if __name__ == "__main__":
    unittest.main()
