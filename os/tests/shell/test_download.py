"""Файл по ссылке в «Файлах»: программа explorer, настоящие службы files, clipboard, screen и shell, а сервер — на этом ПК."""
import threading
import time
import unittest

from test_shell import Desk                                                             # первой: она же говорит, где лежит стенд
from disks import RealDisks
import host
from host import ABI
from stations import Station
from winnet import Net

CTRL = ABI["INPUT_CTRL"]


class DownloadTest(unittest.TestCase):
    def setUp(self) -> None:
        self.site = Station(bytes(4000))
        self.addCleanup(self.site.stop)
        clipboard = host.Module("clipboard")
        self.addCleanup(clipboard.stop)
        self.other = host.Client("program", host.PROGRAM)
        self.addCleanup(self.other.stop)
        self.clips = self.other.open("clipboard")
        self.d = Desk(disks={"evo": {"MUSIC": {"старый.txt": b"1"}}}, extra=("explorer",), own={"net": Net()}, real=lambda **trees: RealDisks(None, **trees))
        self.addCleanup(self.d.stop)
        self.d.see("Диск ОС")
        self.explorer = self.d.parts[-1]
        client = host.Client("opener", host.PROGRAM)
        self.addCleanup(client.stop)
        client.call(client.open("app.files"), ABI["APP_OPEN"], data=b"/evo/MUSIC")
        self.d.see("старый.txt")

    def wait(self, what, timeout: float = 15) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, self.d.tang.lines())
            time.sleep(0.01)

    def names(self) -> list:
        return sorted(self.d.disks.app.list("/evo/MUSIC"))

    def ask(self, link: str) -> None:
        """Ссылку скопировали где-то ещё, а здесь нажали Ctrl+V и Enter."""
        self.other.call(self.clips, ABI["CLIPBOARD_PUT"], ABI["CLIPBOARD_TEXT"], data=link.encode())
        self.d.keyboard.press("v", CTRL)
        self.d.see("Скачать по ссылке", "Скачать", "Куда:")
        self.d.keyboard.press("\r")

    def test_by_link(self) -> None:
        song = bytes(range(256)) * 900
        self.ask(self.site.file("/get?id=7", song, name="Песня.pt3"))
        self.d.see("Песня.pt3", hidden=["Скачать по ссылке"])
        self.wait(lambda: self.names() == ["Песня.pt3", "старый.txt"])
        self.assertEqual(self.d.disks.app.get("/evo/MUSIC/Песня.pt3"), song)
        self.ask(self.site.url("/get?id=7"))                                            # второй раз: прежний файл остаётся, новому — своё имя
        self.wait(lambda: self.names() == ["Песня (2).pt3", "Песня.pt3", "старый.txt"])

    def test_cursor_on_the_new_file(self) -> None:
        """Скачанное сразу под курсором; а если человек тем временем занялся другим файлом, курсор остаётся на нём."""
        self.d.keyboard.press("end")
        self.ask(self.site.file("/one", b"1", name="А.txt"))
        self.d.see("А.txt")
        self.d.keyboard.press("f2")                                                     # имя в вопросе — имя файла под курсором
        self.d.see("Новое имя", "А", "Готово")
        self.d.keyboard.press("esc")
        self.d.see("А.txt", hidden=["Новое имя"])

    def test_link_is_edited_with_arrows(self) -> None:
        """Стрелки в поле ссылки ходят по ссылке, а не по кнопкам."""
        song = b"abc"
        link = self.site.file("/song", song, name="Песня.pt3")
        self.other.call(self.clips, ABI["CLIPBOARD_PUT"], ABI["CLIPBOARD_TEXT"], data=(link[:-1] + "Xg").encode())
        self.d.keyboard.press("v", CTRL)
        self.d.see("Скачать по ссылке")
        self.d.keyboard.press("end")                                                    # вся ссылка выделена; снимаем выделение
        self.d.keyboard.press("left")
        self.d.keyboard.press("\b")
        self.d.keyboard.press("\r")
        self.wait(lambda: "Песня.pt3" in self.names())

    def broken(self, song: bytes, again) -> list:
        """Сервер обрывает первую передачу посередине; `again` отвечает на следующие. Ответ — о чём его просили."""
        asked = []

        def serve(who) -> tuple:
            asked.append((who.headers.get("Range"), who.headers.get("If-Range")))
            if len(asked) == 1:
                who.wfile.write(f"HTTP/1.1 200 OK\r\nETag: \"one\"\r\nContent-Length: {len(song)}\r\n\r\n".encode() + song[:100_000])
                raise OSError                                                           # и закрыл соединение
            return again(who)

        self.site.answers["/a.bin"] = serve
        return asked

    def test_goes_on_after_a_break(self) -> None:
        song = bytes(i * 7 & 255 for i in range(250_000))
        asked = self.broken(song, lambda _: (206, {"Content-Range": f"bytes 100000-{len(song) - 1}/{len(song)}", "Content-Length": len(song) - 100_000, "ETag": '"one"'}, song[100_000:]))
        self.ask(self.site.url("/a.bin"))
        self.wait(lambda: self.names() == ["a.bin", "старый.txt"])
        self.assertEqual(self.d.disks.app.get("/evo/MUSIC/a.bin"), song)
        self.assertEqual(asked, [(None, None), ("bytes=100000-", '"one"')])

    def test_another_file_after_a_break(self) -> None:
        """Пока связи не было, файл на сервере заменили: половинки разных файлов вместе не складываем."""
        old, new = bytes(250_000), b"new" * 30_000
        self.broken(old, lambda _: (200, {"Content-Length": len(new), "ETag": '"two"'}, new))
        self.ask(self.site.url("/a.bin"))
        self.wait(lambda: self.names() == ["a.bin", "старый.txt"])
        self.assertEqual(self.d.disks.app.get("/evo/MUSIC/a.bin"), new)

    def slow(self, song: bytes) -> threading.Event:
        go = threading.Event()
        self.addCleanup(go.set)

        def serve(who) -> tuple:
            who.wfile.write(f"HTTP/1.1 200 OK\r\nContent-Length: {len(song)}\r\n\r\n".encode() + song[:70_000])
            go.wait(20)
            who.wfile.write(song[70_000:])
            raise OSError

        self.site.answers["/slow.bin"] = serve
        return go

    def test_stop(self) -> None:
        self.slow(bytes(200_000))
        self.ask(self.site.url("/slow.bin"))
        self.wait(lambda: "slow.bin.part" in self.names())                              # недокачанное за готовое себя не выдаёт
        self.d.click("старый.txt", button=2)
        self.d.see("Остановить загрузку")
        self.d.click("Остановить загрузку")
        self.wait(lambda: self.names() == ["старый.txt"])

    def test_window_is_closed(self) -> None:
        """Окно закрыли, а файл всё равно скачивается до конца; потом программа кончается сама."""
        song = b"abc" * 60_000
        go = self.slow(song)
        self.ask(self.site.url("/slow.bin"))
        self.wait(lambda: "slow.bin.part" in self.names())
        self.d.keyboard.press("f4", ABI["INPUT_ALT"])
        self.d.see(hidden=["старый.txt"])
        go.set()
        self.wait(lambda: self.names() == ["slow.bin", "старый.txt"])
        self.assertEqual(self.d.disks.app.get("/evo/MUSIC/slow.bin"), song)
        self.wait(lambda: host.host().host_threads(self.explorer.pointer) == 0)

    def test_refusals(self) -> None:
        self.site.answers["/none"] = 404, {}, b""
        self.ask(self.site.url("/none"))
        self.d.see("По этой ссылке ничего нет")
        self.d.keyboard.press("\r")
        self.site.answers["/closed"] = 403, {}, b""
        self.ask(self.site.url("/closed"))
        self.d.see("Сервер не отдаёт этот файл всем")
        self.d.keyboard.press("\r")
        self.site.answers["/huge"] = 200, {"Content-Length": 1 << 40}, b""
        self.ask(self.site.url("/huge"))
        self.d.see("На диске не хватает места")
        self.assertEqual(self.names(), ["старый.txt"])


if __name__ == "__main__":
    unittest.main()
