"""Прокрутка по подготовленной ленте через настоящий клиент, службу экрана и модель Tang."""
import unittest
import test_browser as base
import test_cache as fixture
from webdesk import WebDesk, host

class PanTest(unittest.TestCase):
    record, until, key = base.BrowserTest.record, base.BrowserTest.until, base.BrowserTest.key

    def test_move(self):
        shop = fixture.Shop()
        self.addCleanup(shop.server_close)
        self.addCleanup(shop.shutdown)
        url = "http://album.example/stripes"
        rows = ''.join(f'<div style="background:{color};height:40px"></div>' for color in ['red','blue'] * 25)
        body = '<!doctype html><title>Stripes</title><body style="margin:0">' + rows
        shop.files["/stripes"] = ("text/html; charset=utf-8", body.encode(), {})
        self.desk = WebDesk(url, own={"album.example": shop.server_port})
        self.addCleanup(self.desk.stop)
        self.desk.begin()
        self.until(lambda: self.record("history")[:1] == [[url,"Stripes"]], "открытие полос")
        self.desk.quiet()
        self.until(lambda: any('pan begin' in entry for entry in host.journal()),'запас строк',10)
        self.desk.quiet(.9)
        def screen():
            pane = self.desk.tang
            pane.settle()
            with pane.lock:
                return [{(x,y):s.points.get((x,y)) for x in range(60,1240,40) for y in range(20,720,40)}
                    for s in pane.surfaces.values() if s.width==1280 and s.height==720]
        def good(n):
            return any(all(pixel == (0xF800 if (n + y//40)%2==0 else 31) for (x,y),pixel in dots.items()) for dots in screen())
        def samples():
            return [[s.get((620,y)) for y in range(20,720,40)] for s in screen()]
        self.assertTrue(good(0),samples())
        for n in (1,0):
            if n == 0:
                # После сверки предыдущая лента уже отозвана. Ждём новую,
                # иначе на медленном ПК проверяем резервный COPY вместо PAN.
                self.until(lambda: any("pan begin y=40 " in s for s in host.journal()),"новая лента",15)
            self.key("down" if n else "up")
            self.until(lambda: any(f"pan y={40*n} frames=3 " in entry or
                                   f"pan ui y={40*n} target={40*n} " in entry
                                   for entry in host.journal()), "сдвиг на 40", 10)
            self.desk.quiet(1.4)
            self.assertTrue(good(n),samples())
        self.assertFalse(self.desk.tang.error)

    def test_arrow_while_script_is_busy(self):
        """Кадр должен сдвинуться внутри JS-задачи. После неё шаг не повторяется."""
        self.busy_step(False)

    def test_drag_while_script_is_busy(self):
        """Перетаскивание ЛКМ за полосу работает до возврата из JS.
        Проверяем цвет и сдвиг ещё с нажатой кнопкой, затем уводим мышь.
        """
        self.busy_step(True)

    def busy_step(self,drag):
        import time
        shop = fixture.Shop()
        self.addCleanup(shop.server_close)
        self.addCleanup(shop.shutdown)
        url = "http://album.example/busy"
        rows = ''.join(f'<div style="background:{color};height:40px"></div>' for color in (['red','blue','green'] * 20)[:59 if drag else 60])
        body = '<!doctype html><title>Busy</title><body style="margin:0">' + rows + '''<script>
        addEventListener("keydown", event => {
            if (event.code === "KeyA") setTimeout(() => {
                const end = Date.now() + 3500;
                while (Date.now() < end) {}
                document.title = "Idle";
            }, 120);
        });
        </script>'''
        shop.files["/busy"] = ("text/html; charset=utf-8", body.encode(), {})
        self.desk = WebDesk(url, own={"album.example": shop.server_port})
        self.addCleanup(self.desk.stop)
        self.desk.begin()
        self.until(lambda: self.record("history")[:1] == [[url,"Busy"]], "открытие полос")
        seen = []
        def check(text):
            seen.extend(host.journal())
            return any(text in s for s in seen)
        self.until(lambda: check("pan begin y=0 "), "запас строк", 15)
        self.desk.quiet(1.0)
        def shifted():
            pane = self.desk.tang
            pane.settle()
            with pane.lock:
                return any(s.width == 1280 and s.height == 720 and s.points.get((620, 20)) == 31
                           and s.points.get((620, 100)) == 0xf800 for s in pane.surfaces.values())
        self.key("a")
        time.sleep(0.65)
        y = 40
        if drag:
            # Модель Tang хранит каждую сороковую точку. 12 точек мыши
            # при документе 2360 и ходе 704 дают round(12*2360/704) = 40.
            self.desk.keyboard.place(1270,100)
            self.desk.keyboard.place(1270,100,1)
            time.sleep(.08)
            self.desk.keyboard.place(1190,112,1)
        else:
            self.key("down")
        self.until(lambda: check(f"pan ui y={y} "), "окно сдвинуло ленту", 1.5)
        self.until(shifted, "показан шаг во время JS", 1)
        if drag:
            self.desk.keyboard.place(1190,112)
            self.desk.keyboard.place(650,320)
        self.until(lambda: check("page work ") and check("ms ui=true"), "JS завершился позже сдвига", 8)
        self.until(lambda: check(f"pan settled y={y} "), "сверка положения DOM", 8)
        self.assertTrue(shifted())
        self.assertFalse(self.desk.tang.error)
