"""Браузер и память, которая на плате одна на всех: он занимает почти всю, но отдаёт, когда её не хватает другой программе.

Память здесь — как на плате: board.py из проверок ОС считает страницы по правилам ядра (kernel/main/share.hpp).
"""
import http.server
import io
import sys
import threading
import time
import unittest

from test_browser import SITE, BrowserTest
from webdesk import OS, host

sys.path.append(str(OS / "tests" / "host"))
from board import Board                                                                 # noqa: E402
from PIL import Image                                                                   # noqa: E402

CLOSED = "the page is closed for now"
LOST = "an answer from the network is lost"
MB = 1 << 20
# Страница берёт всё, что дают, и просит список; через шесть секунд лишнее ей уже не нужно. Что она получила, скажет адрес,
# на который она уйдёт.
TIGHT = b"""<!doctype html><title>?</title><p>...</p><script>
let held = []; try { for (;;) held.push(new Uint8Array(1 << 18).fill(1)); } catch { held.pop(); }
setTimeout(() => { held = null; }, 6000);
fetch('/list').then(answer => answer.text()).then(text => { location.href = '/got/' + text.length; }, () => { location.href = '/lost'; });
</script>"""

# А эта сорит: тридцать раз просит список, и к каждому ответу успевает наделать мусора почти на всю свою память.
LITTER = b"""<!doctype html><title>?</title><p>...</p><script>
(async () => {
    for (let n = 0; n < 30; n++) {
        const answer = fetch('/list').then(answer => answer.text());
        for (let i = 0; i < 7; i++) { new Uint8Array(1 << 20).fill(1); await new Promise(run => setTimeout(run, 3)); }
        const size = (await answer).length;
        if (size !== 1 << 21) { location.href = '/lost/' + n + '/' + size; return; }
    }
    location.href = '/got/all';
})().catch(why => { location.href = '/lost/' + encodeURIComponent(why); });
</script>"""


# Таймер держит ссылку на массив дольше, чем браузер ждёт места для ответа.
STUCK = TIGHT.replace(b'6000', b'60000')


GALLERY = b"""<!doctype html><title>Pictures</title><p>Gallery</p><script>
fetch('/begin').then(() => {
    for (let i=0; i<6; i++) {
        const image = document.createElement('img');
        image.src = '/picture/' + i;
        document.body.appendChild(image);
    }
});
</script>"""


class Tight(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_) -> None:
        pass

    def do_GET(self) -> None:
        pages = {"/gallery": (GALLERY, "text/html"), "/list": (b"x" * 2 * MB, "text/plain"), "/": (TIGHT, "text/html"), "/litter": (LITTER, "text/html"), "/stuck": (STUCK, "text/html")}
        body, kind = pages.get(self.path, (b"<!doctype html><title>End</title><p>End", "text/html"))
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
# Страницы кода и данных готовой программы (tools/board), стека и предел из module.txt.
IMAGE, STACK, LIMIT = 420, 16, 6144


def picture() -> bytes:
    out = io.BytesIO()
    Image.effect_noise((1600, 900), 60).convert("RGB").save(out, "JPEG", quality=80)
    return out.getvalue()


class MemoryTest(unittest.TestCase):
    # Берём только помощников. При наследовании unittest запустил бы здесь ещё и все проверки браузера.
    start, record, until, opened = BrowserTest.start, BrowserTest.record, BrowserTest.until, BrowserTest.opened
    key, type, address = BrowserTest.key, BrowserTest.type, BrowserTest.address

    def board(self, more: int = 0, address: str = SITE + "heavy.html", **settings) -> Board:
        """`more` — сколько килобайтов занято ещё чем-то: так соседу становится тесно."""
        host.forget()                                                                   # убираем порты уже остановленных служб прошлого запуска
        board = Board(more=more)
        self.addCleanup(board.off)
        board.kernel.host_size(b"browser", IMAGE, STACK, LIMIT, 1)
        self.start(address, tree={"0.jpg": picture()}, **settings)
        return board

    def neighbour(self, path: str = "/evo/0.jpg") -> host.Module:
        """Человек открыл картинку в «Просмотре»: её окно встаёт поверх браузера."""
        client = host.Client("program", host.PROGRAM, "programs files")
        self.addCleanup(client.stop)
        viewer = host.Module("viewer", folder=host.OS_ROOT / "apps" / "viewer")
        time.sleep(0.5)
        client.call(client.open("shell"), host.ABI["SHELL_OPEN"], data=path.encode())
        self.desk.see("1 из 1", hidden=["Читаем", "Не хватило памяти"], timeout=25)
        return viewer

    def test_neighbour_gets_the_memory(self) -> None:
        """Страница заняла почти всё, а человек открыл картинку. Картинка видна, страница закрылась, а потом открылась снова."""
        board = self.board()
        self.opened("heavy.html", "Тяжёлая")
        had = board.held("browser")
        viewer = self.neighbour()
        self.assertIn(CLOSED, "\n".join(host.journal()))
        self.assertLess(board.held("browser"), had - 5000)
        self.assertEqual(viewer.faults(), 0, host.journal())
        viewer.stop()
        self.until(lambda: board.held("browser") > had - 1500, "страница открылась снова")
        self.desk.quiet(0.5)
        self.assertEqual(self.record("history")[:1], [[SITE + "heavy.html", "Тяжёлая"]])
        self.desk.hand.click(150, 212)
        self.opened("second.html", "Вторая")

    def test_background_page_waits_for_focus(self) -> None:
        """Страница в фоне и места почти не осталось. Только возвращение в браузер разрешает снова загружать сайт."""
        self.start(SITE + "heavy.html")
        self.opened("heavy.html", "Тяжёлая")
        self.key("\t", host.ABI["INPUT_ALT"])
        self.desk.quiet(0.5)
        browser = self.desk.browser
        full = browser.memory()[0]
        browser.room(full + (320 << 10))
        self.until(lambda: CLOSED in "\n".join(host.journal()), "освобождение памяти в фоне", 10)
        time.sleep(1.0)
        self.assertLess(browser.memory()[0], full - 4 * MB)
        browser.room(0)
        self.key("\t", host.ABI["INPUT_ALT"])
        self.until(lambda: browser.memory()[0] >= full - 2 * MB, "повторное открытие при возврате")
        self.assertEqual(self.record("history")[:1], [[SITE + "heavy.html", "Тяжёлая"]])

    def test_enough_for_both(self) -> None:
        """Памяти хватает обоим — страница остаётся на месте."""
        self.board(address=SITE + "index.html")
        self.opened("index.html", "Первая")
        viewer = self.neighbour()
        viewer.stop()
        self.assertNotIn(CLOSED, "\n".join(host.journal()))
        self.desk.quiet(0.5)
        self.desk.hand.click(150, 215)
        self.opened("second.html", "Вторая")

    def test_answer_waits_for_the_memory(self) -> None:
        """Ответ сервера пришёл, когда странице тесно. Он ждёт, пока она уберёт лишнее, а не пропадает."""
        self.board(address=SITE + "index.html", own=self.server())
        self.opened("index.html", "Первая")
        self.address("http://tight.example/")
        self.until(lambda: self.record("history")[:1] == [[f"http://tight.example/got/{2 * MB}", "End"]], "список пришёл")
        self.assertNotIn(LOST, "\n".join(host.journal()))
        self.assertEqual(self.hits, 1, "готовый ответ не надо запрашивать второй раз")

    def test_answer_fails_when_memory_never_returns(self) -> None:
        """Места всё ещё нет. fetch завершается ошибкой, пустой список с успешным статусом недопустим."""
        self.board(address=SITE + "index.html", own=self.server())
        self.opened("index.html", "Первая")
        self.address("http://tight.example/stuck")
        start = time.monotonic()
        self.until(lambda: self.record("history")[:1] == [["http://tight.example/lost", "End"]], "отказ вместо пустого списка", 45)
        self.assertGreaterEqual(time.monotonic() - start, 14)
        self.assertEqual(self.hits, 1)

    def test_answer_among_the_litter(self) -> None:
        """Память страницы полна мусора. Ответ сервера заставляет убрать его, а не превращается в пустой: так на zxart.ee пропадал список программ."""
        self.start(SITE + "index.html", own=self.server())
        self.opened("index.html", "Первая")
        self.desk.browser.room(16 * MB)
        self.address("http://tight.example/litter")
        self.until(lambda: self.record("history")[:1] == [["http://tight.example/got/all", "End"]], "все тридцать ответов целы", 60)

    def test_pictures_share_the_last_megabyte(self) -> None:
        """На последние полтора мегабайта не начинаем сразу четыре картинки. Все шесть доходят до сервера по разу."""
        self.start("http://tight.example/gallery", own=self.server())
        self.until(self.begin_waiting.is_set, "сценарий галереи")
        self.desk.quiet(0.5)
        browser = self.desk.browser
        browser.room(browser.memory()[0] + (1536 << 10))
        self.begin_gallery.set()
        self.until(lambda: len(self.finished) == 6, "шесть картинок", 25)
        self.assertEqual(sorted(self.finished), [f"/picture/{i}" for i in range(6)])
        self.assertEqual(self.parallel, 1)
        browser.room(0)

    def server(self) -> dict:
        """Сайт, который отвечает сам: имя и порт для стола."""
        self.hits = self.current = self.parallel = 0
        self.finished = []
        self.begin_waiting = threading.Event()
        self.begin_gallery = threading.Event()
        lock = threading.Lock()

        class Counted(Tight):
            def do_GET(handler) -> None:
                if handler.path == "/begin":
                    self.begin_waiting.set()
                    self.begin_gallery.wait(15)
                if handler.path.startswith("/picture/"):
                    with lock:
                        self.current += 1
                        self.parallel = max(self.parallel, self.current)
                    time.sleep(0.25)
                    with lock:
                        self.current -= 1
                        self.finished.append(handler.path)
                    data = b'<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32"/></svg>'
                    handler.send_response(200)
                    handler.send_header("Content-Type", "image/svg+xml")
                    handler.send_header("Content-Length", str(len(data)))
                    handler.end_headers()
                    handler.wfile.write(data)
                    return
                if handler.path == "/list":
                    self.hits += 1
                super().do_GET()

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Counted)
        server.daemon_threads = True
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return {"tight.example": server.server_address[1]}


del BrowserTest                                                                         # чужие проверки здесь не повторяем

if __name__ == "__main__":
    unittest.main()
