"""HTTP на собственном стенде. Сайт видит даже отправки, от которых не дошёл ответ."""
import unittest

import test_browser as base
import test_cache as fixture
from webdesk import WebDesk, host

SITE = "http://http-test.example/"


class Replies(fixture.Answers):
    def do_GET(self):
        if self.path == "/large":
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str((6 << 20) + 1))
            self.send_header("Connection", "close")
            self.end_headers()
            self.close_connection = True
            return
        if self.path == "/form":
            self.server.first = self.client_address
        super().do_GET()

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.server.posts.append(self.client_address)
        self.close_connection = True  # Сервер принял действие. Первая строка ответа потеряна.


class HttpTest(unittest.TestCase):
    type = base.BrowserTest.type
    record, until, key = base.BrowserTest.record, base.BrowserTest.until, base.BrowserTest.key

    def start(self, path):
        shop = self.shop = fixture.Shop()
        self.addCleanup(shop.server_close)
        self.addCleanup(shop.shutdown)
        shop.RequestHandlerClass = Replies
        shop.posts = []
        shop.files["/form"] = ("text/html", b"""<!doctype html><title>Form</title>
            <form method=post action=/send><input name=a value=x>
            <button type=submit style="position:absolute;left:100px;top:200px;width:200px;height:60px">Send</button></form>""", {})
        for page in ("first", "second"):
            shop.files["/" + page] = ("text/html", f"<!doctype html><title>{page}</title><link rel=stylesheet href=/vary.css><link rel=stylesheet href=/fixed.css>".encode(), {})
        for name, vary in (("vary", "Accept-Encoding, Accept-Language"), ("fixed", "Accept-Encoding")):
            shop.files["/" + name + ".css"] = ("text/css", b"body{color:navy}", {"Vary": vary, "Cache-Control": "max-age=3600"})
        self.desk = WebDesk(SITE + path, own={"http-test.example": shop.server_port})
        self.addCleanup(self.desk.stop)
        self.desk.begin()

    def opened(self, path, title):
        self.until(lambda: self.record("history")[:1] == [[SITE + path, title]], path)
        self.desk.quiet(0.5)

    def test_post_sent_once(self):
        self.start("form")
        self.opened("form", "Form")
        self.desk.hand.click(160, 228)
        self.opened("send", "Страница не открылась")
        self.assertEqual(self.shop.posts, [self.shop.first], "одно действие на уже открытом соединении")

    def test_vary(self):
        self.start("first")
        self.opened("first", "first")
        base.BrowserTest.address(self, SITE + "second")
        self.opened("second", "second")
        self.assertEqual(self.shop.asked.count(("/vary.css", 200)), 2)
        self.assertEqual(self.shop.asked.count(("/fixed.css", 200)), 1)

    def test_size_limit(self):
        self.start("large")
        self.opened("large", "Страница не открылась")
        self.assertTrue(any("HTTP size limit:" in line for line in host.journal()))
