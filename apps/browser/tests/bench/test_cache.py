"""Кэш на диске: что программа спрашивает у сайта второй раз, а что берёт у себя. Сайт здесь свой: он считает просьбы и умеет отвечать «304».

Запуск: python -m unittest test_cache (посредник tools/webcache.py уже работает: он нужен программе для всех остальных имён).
"""
import http.server
import io
import threading
import time
import unittest

from PIL import Image

from test_browser import ALT, CTRL, SHOTS, BrowserTest as Base
from webdesk import WebDesk, host

HOME = "/evo/SYSTEM31/CACHE"
KINDS = "CSS", "JS", "IMG"
SITE = "http://shop.example/"
# Скрипт длиннее 4 КБ: тексты короче на диск не уходят. Функция late понадобится, только когда текста в памяти уже давно нет.
SCRIPT = ("function fill(){ let rows = []; for (let i = 0; i < 400000; i++) { rows.push({at: i, name: 'row ' + i % 7}); if (rows.length > 9000) rows = []; } return rows.length; }\n"
          + "".join(f"function spare{i}(a, b) {{ return a * {i} + b; }}\n" for i in range(400))
          + "function late(){ let sum = 0; for (let i = 0; i < 10; i++) sum += spare399(i, 1); return 'late ' + sum; }\n"
          + "document.title = document.title + ' ' + (fill() > 0);\n"
          + "document.querySelector('#work').onclick = () => { fill(); document.title = 'worked'; history.pushState(null, '', '/worked'); };\n"
          + "document.querySelector('#late').onclick = () => { document.title = late(); history.pushState(null, '', '/done' + location.search); };\n").encode()


def picture() -> bytes:
    out = io.BytesIO()
    Image.effect_noise((160, 120), 90).convert("RGB").save(out, "PNG")
    return out.getvalue()


def page(title: str, other: str) -> bytes:
    return (f"<!DOCTYPE html><title>{title}</title><link rel=stylesheet href=/look.css><body style='margin:0;font:24px Arial'>"
            f"<p style='margin:0;height:100px'><a style='position:absolute;left:100px;top:200px' href=/{other}>Другая страница</a>"
            f"<a id=late style='position:absolute;left:100px;top:300px;cursor:pointer'>Поздний вызов</a>"
            f"<a id=work style='position:absolute;left:100px;top:400px;cursor:pointer'>Работа</a>"
            f"<img src=/noise.png width=120 height=90 style='position:absolute;left:600px;top:200px'><script src=/big.js></script><script src=/secret.js></script>").encode()


class Shop(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self) -> None:
        self.asked, self.files = [], {
            "/one": ("text/html; charset=utf-8", page("Раз", "two"), {"ETag": '"p1"', "Cache-Control": "no-cache"}),
            "/two": ("text/html; charset=utf-8", page("Два", "one"), {"Cache-Control": "no-cache"}),
            "/big.js": ("text/javascript", SCRIPT, {"ETag": '"s1"', "Cache-Control": "max-age=0"}),
            "/secret.js": ("text/javascript", b"window.secret = 1;", {"ETag": '"x1"', "Cache-Control": "no-store"}),
            "/look.css": ("text/css", b"a { color: green }", {"Cache-Control": "public, max-age=3600"}),
            "/noise.png": ("image/png", picture(), {"Last-Modified": "Fri, 25 Dec 2026 22:14:55 GMT", "Cache-Control": "max-age=0", "Set-Cookie": "seen=1"}),
        }
        super().__init__(("127.0.0.1", 0), Answers)
        threading.Thread(target=self.serve_forever, daemon=True).start()


class Answers(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_) -> None:
        pass

    def do_GET(self) -> None:
        kind, body, more = self.server.files.get(self.path.split("?")[0], ("text/plain", b"nothing", {}))
        tag, changed = more.get("ETag"), more.get("Last-Modified")
        same = tag and self.headers.get("If-None-Match") == tag or changed and self.headers.get("If-Modified-Since") == changed
        self.server.asked.append((self.path, 304 if same else 200))
        self.send_response(304 if same else 200)
        for name, value in more.items():
            self.send_header(name, value)
        if not same:
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if not same:
            self.wfile.write(body)


class CacheTest(unittest.TestCase):
    record, until, key = Base.record, Base.until, Base.key

    def start(self, address: str = SITE + "one", **settings) -> None:
        self.shop = Shop()
        self.addCleanup(self.shop.server_close)
        self.addCleanup(self.shop.shutdown)
        self.desk = WebDesk(address, own={"shop.example": self.shop.server_port}, **settings)
        self.addCleanup(self.desk.stop)
        if settings.get("programs_cache") == "usb":
            self.desk.disks.attach("usb", {})
            self.desk.disks.ready("usb")
        self.desk.begin()

    def opened(self, address: str, title: str) -> None:
        self.until(lambda: self.record("history")[:1] == [[SITE + address, title]], f"ждали {address}")
        self.desk.quiet(0.6)

    def asked(self) -> dict:
        found, self.shop.asked = self.shop.asked, []
        return {path: status for path, status in found}

    def kept(self, *kinds: str) -> list[str]:
        """Файлы кэша этих видов, а не названо ни одного — всех."""
        app, found = self.desk.disks.app, []
        for kind in kinds or KINDS:
            try:
                found += [f"{HOME}/{kind}/{folder}/{name}" for folder in app.list(f"{HOME}/{kind}") for name in app.list(f"{HOME}/{kind}/{folder}")]
            except host.OsError:
                pass
        return found

    def small(self) -> list[str]:
        """Готовые уменьшенные картинки."""
        return [path for path in self.kept("IMG") if not path.endswith(".part") and self.desk.disks.app.get(path).startswith(b"TSafari dots")]

    def dot(self) -> tuple:
        """Точка посреди картинки страницы, как её видно на экране."""
        name = f"dot-{self._testMethodName}"
        self.desk.shot(SHOTS, name)
        with Image.open(SHOTS / f"{name}.png") as screen:
            return screen.convert("RGB").getpixel((660, 245))

    def test_second_visit(self) -> None:
        self.start()
        self.opened("one", "Раз true")
        first = self.asked()
        self.assertEqual({path: first.get(path) for path in ("/one", "/big.js", "/look.css", "/noise.png", "/secret.js")}, dict.fromkeys(("/one", "/big.js", "/look.css", "/noise.png", "/secret.js"), 200))
        self.until(self.small, "ждали уменьшенную картинку")
        self.assertEqual([len(self.kept(kind)) for kind in KINDS], [1, 1, 2], "стиль, скрипт, картинка и она же уменьшенная; тайный скрипт хранить запрещено, а сами страницы не храним")
        self.desk.hand.click(150, 215)
        self.opened("two", "Два true")
        second = self.asked()
        self.assertEqual(second.get("/big.js"), 304)
        self.assertEqual(second.get("/noise.png"), 304)
        self.assertEqual(second.get("/secret.js"), 200)
        self.assertNotIn("/look.css", second, "годен ещё час: спрашивать нечего")
        self.key("left", ALT)
        self.opened("one", "Раз true")
        self.assertEqual(self.asked().get("/one"), 200)

    def painted(self) -> None:
        """Перекрасить уменьшенную картинку там, где она лежит: по цвету на экране видно, откуда взяты точки."""
        self.start()
        self.opened("one", "Раз true")
        path = self.until(self.small, "ждали уменьшенную картинку")[0]
        app = self.desk.disks.app
        data = app.get(path)
        self.assertEqual(len(data), 64 + 120 * 90 * 2)
        app.remove(path)
        app.put(path, data[:64] + b"\x00\xf8" * (120 * 90))                             # 0xF800 — красный

    def test_small_picture(self) -> None:
        """Уменьшенную картинку второй раз не разбираем: точки берутся с диска."""
        self.painted()
        self.desk.hand.click(150, 215)
        self.opened("two", "Два true")
        self.assertEqual(self.dot(), (255, 0, 0))

    def test_changed_picture(self) -> None:
        """Сайт сменил картинку: прежние точки не годятся."""
        self.painted()
        out = io.BytesIO()
        Image.new("RGB", (160, 120), (0, 0, 255)).save(out, "PNG")
        self.shop.files["/noise.png"] = "image/png", out.getvalue(), {"ETag": '"n2"'}
        self.desk.hand.click(150, 215)
        self.opened("two", "Два true")
        self.assertEqual(self.dot(), (0, 0, 255))
        self.until(lambda: len(self.small()) == 2, "ждали новую уменьшенную картинку")

    def test_changed_file(self) -> None:
        self.start()
        self.opened("one", "Раз true")
        kind, body, more = self.shop.files["/big.js"]
        self.shop.files["/big.js"] = kind, body + b"document.title += ' new';\n", more | {"ETag": '"s2"'}
        self.asked()
        self.desk.hand.click(150, 215)
        self.opened("two", "Два true new")
        self.assertEqual(self.asked().get("/big.js"), 200)
        self.key("left", ALT)
        self.opened("one", "Раз true new")
        self.assertEqual(self.asked().get("/big.js"), 304)

    def worked(self) -> None:
        """Памяти осталось мало, а страница поработала: тексты скриптов ушли из памяти."""
        self.desk.browser.room(self.desk.browser.memory()[0] + (1500 << 10))
        self.desk.hand.click(150, 415)
        self.opened("worked", "worked")

    def test_text_read_back(self) -> None:
        """Текста скрипта в памяти нет: функцию, которую позвали впервые, движок читает с диска."""
        self.start()
        self.opened("one", "Раз true")
        self.worked()
        self.desk.hand.click(150, 315)
        self.opened("done", "late 17965")

    def test_disk_gone(self) -> None:
        """Извлекаем диск кэша. TSafari.app с историей остаётся на карте Evo."""
        self.start(programs_cache="usb")
        self.opened("one", "Раз true")
        self.assertTrue(self.desk.disks.app.list("/usb/SYSTEM31/CACHE/JS"))
        self.worked()
        self.desk.disks.detach("usb")
        self.desk.hand.click(150, 315)
        time.sleep(1)
        self.asked()
        self.desk.hand.click(150, 215)
        self.opened("two", "Два true")
        self.assertEqual(self.asked().get("/big.js"), 200)
        self.assertEqual([row[1] for row in self.record("history")], ["Два true", "worked", "Раз true"], "поздний вызов обошёлся без диска: значит, текст лежал в памяти")

    def test_next_start(self) -> None:
        """Программу закрыли и открыли снова: кэш на месте."""
        self.start()
        self.opened("one", "Раз true")
        self.desk.browser.stop()
        self.asked()
        self.desk.address = SITE + "two"
        self.desk.open()
        self.opened("two", "Два true")
        self.assertEqual({path: status for path, status in self.asked().items() if path != "/favicon.ico"}, {"/two": 200, "/big.js": 304, "/noise.png": 304, "/secret.js": 200})

    def test_tidy(self) -> None:
        """Диск почти полон: давнее выброшено, недописанное тоже, а нужное сейчас лежит."""
        old = {f"ab{number:014x}": bytes(1 << 20) for number in range(9)}
        self.start(tree={"SYSTEM31": {"CACHE": {"JS": {"ab": old | {"~1.part": b"half"}}, "library.txt": b"library 2"}}})
        self.opened("one", "Раз true")
        self.assertEqual([name for name in self.kept() if "/ab/" in name], [])
        self.assertGreaterEqual(len(self.kept()), 1)
        self.assertEqual(self.desk.disks.app.get(f"{HOME}/library.txt"), b"library 2", "чужое в этой папке не трогаем")

    def key(self, key: str, mods: int = 0) -> None:
        self.desk.keyboard.press(key, mods)

    def address(self, address: str) -> None:
        self.key("l", CTRL)
        time.sleep(0.4)
        for sign in address + "\r":
            self.key(sign)

    def test_clear(self) -> None:
        """«Очистить кэш» на странице настроек: спрашивает, стирает своё и не трогает чужого, а потом кэш собирается заново."""
        self.start(tree={"SYSTEM31": {"CACHE": {"library.txt": b"library 2"}}})
        self.opened("one", "Раз true")
        self.until(lambda: len(self.kept()) >= 2, "файлы в кэше")
        # Смотрим на показанный кадр ниже панели. Пока стенд рисует новый кадр, число точек на экране может не меняться.
        def screen():
            return {at: color for at, color in self.desk.tang.seen("points").items() if at[1] > 140}

        self.desk.tang.settle(4)
        page = screen()
        self.address("about:settings")
        time.sleep(4)
        self.desk.quiet(1.0)
        self.until(lambda: screen() != page, "открылись настройки")
        self.desk.tang.settle(4)
        settings = screen()
        # Даём стенду показать каждый переход фокуса. Если один Tab потеряется, Enter нажмёт «Отмена».
        for _ in range(4):                                                              # поле, «Сохранить», «Отмена», «Очистить кэш»
            self.key("\t")
            self.desk.quiet(0.4)
            self.desk.tang.settle(4)
        self.key("\r")
        time.sleep(4)
        self.desk.quiet(1.0)
        self.desk.tang.settle(4)
        self.assertNotIn(screen(), (page, settings), "открылся вопрос об очистке")
        self.assertGreaterEqual(len(self.kept()), 2, "до ответа ничего не стёрто")
        self.key("\t")
        self.desk.quiet(0.4)
        self.desk.tang.settle(4)
        self.key("\r")                                                                  # «Да»
        self.until(lambda: self.kept() == [], "кэш пуст")
        self.assertEqual(self.desk.disks.app.get(f"{HOME}/library.txt"), b"library 2", "чужое в этой папке не трогаем")
        self.desk.quiet(0.4)
        self.address(SITE + "two")
        self.opened("two", "Два true")
        self.until(lambda: len(self.kept()) >= 2, "кэш собирается заново")

    def test_slow_disk(self) -> None:
        """Диск Ево медленный: кэша на нём не заводим."""
        self.start(flags=host.ABI["BLOCK_FLAG_SLOW"])
        self.opened("one", "Раз true")
        self.assertEqual(self.kept(), [])


del Base  # unittest уже нашёл эти проверки в test_browser.py

if __name__ == "__main__":
    unittest.main()
