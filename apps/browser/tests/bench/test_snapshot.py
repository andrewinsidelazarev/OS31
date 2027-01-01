"""Снимок готовой страницы в файловой системе Tang. Свой сервер считает каждый запрос."""
import unittest

import test_browser as base
import test_cache as fixture
from webdesk import WebDesk, host

URL = "http://album.example/album"
DIR = "/tang/SYSTEM31/CACHE/HTML"
# На стенде учтена память Blob за пределами кучи JS.
ALBUM = b"""<!doctype html><title>Album</title><link rel=stylesheet href=/look.css>
<body><div id=gallery></div><script>
document.getElementById("gallery").innerHTML = '<p>Already drawn</p><img src="/noise.png">';
for (let i=0; i<4; i++) URL.createObjectURL(new Blob([new Uint8Array(1 << 20)]));
fetch("/count");
</script>"""


class SnapshotTest(unittest.TestCase):
    record, until, key = base.BrowserTest.record, base.BrowserTest.until, base.BrowserTest.key

    def test_return_without_requests(self):
        shop = fixture.Shop()
        self.addCleanup(shop.server_close)
        self.addCleanup(shop.shutdown)
        shop.files["/album"] = ("text/html; charset=utf-8", ALBUM, {"Cache-Control": "no-cache"})
        shop.files["/count"] = ("application/json", b'{"ok":true}', {"Cache-Control": "private, no-store"})
        self.desk = WebDesk(URL, own={"album.example": shop.server_port})
        self.addCleanup(self.desk.stop)
        disks = self.desk.disks
        disks.attach("tang", {"SYSTEM31": {}})
        disks.ready("tang")
        self.desk.begin()
        self.until(lambda: self.record("history")[:1] == [[URL, "Album"]] and
                   all((path, 200) in shop.asked for path in ("/count", "/noise.png", "/look.css")), "галерея")
        self.desk.quiet()
        self.key("\t", base.ALT)
        self.desk.quiet(0.5)
        browser = self.desk.browser
        full = browser.memory()[0]
        browser.room(full + (320 << 10))
        try:
            self.until(lambda: "HTML parked" in "\n".join(host.journal()), "сохранение", 15)
            self.assertLess(browser.memory()[0], full - (3 << 20))
        finally:
            browser.room(0)
        files = disks.app.list(DIR)
        self.assertEqual(len(files), 2)
        html = disks.app.get(DIR + "/" + next(n for n in files if n.endswith(".html")))
        self.assertIn(b"Already drawn", html)
        self.assertNotIn(b"<script", html)
        self.assertNotIn(b"/count", html)
        shop.asked.clear()
        self.key("\t", base.ALT)
        self.desk.see("Страница из кэша", timeout=15)
        for language, text in [("en", "Page from cache"), ("it", "Pagina dalla cache"), ("ru", "Страница из кэша")]:
            self.desk.settings.put("shell.language", language)
            self.desk.see(text, timeout=4)
        ready = self.until(lambda: next((line for line in host.journal() if "HTML ready" in line), None), "восстановление", 15)
        self.desk.quiet()
        self.assertIn("site JS 0, hits 2, misses 0, images 1", ready)
        self.assertEqual(shop.asked, [])
        self.key("f5")
        self.until(lambda: ("/count", 200) in shop.asked, "явное обновление")
        self.until(lambda: not disks.app.list(DIR), "удаление копии")
