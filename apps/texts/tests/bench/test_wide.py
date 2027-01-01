"""Масштаб «Текстов»: список, режимы «По ширине листа» и «По ширине текста», столбец команд поверх строк, сдвиг вбок."""
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_texts import DESK, PAPER, Bench                                               # noqa: E402
from host import ABI                                                                    # noqa: E402

CTRL, SHIFT, ALT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"], ABI["INPUT_ALT"]
LINE = "раз два три четыре пять шесть семь восемь девять десять одиннадцать двенадцать тринадцать четырнадцать пятнадцать\n"
SLOW = 60                                                                               # проверки идут по многу сразу


class WideTest(Bench):
    def hold(self, key: str, down: bool = True) -> None:
        """Нажать Ctrl или Shift и держать — или отпустить."""
        self.d.keyboard.tell(ABI["INPUT_EV_KEY"], 1, ABI[f"INPUT_KEY_{key}"] | (ABI["INPUT_PRESSED"] if down else 0), 0, 0)

    def test_list(self) -> None:
        """Alt+Z открывает список: стрелки ходят по кругу, Enter выбирает, у выбранного — галочка, выбор помнится."""
        d = self.start(LINE * 60, sheet=True)
        self.assertEqual(self.color(1100, 300), PAPER)
        self.assertEqual(self.color(1180, 300), DESK)                                   # лист стоит между столбцами
        d.keyboard.press("z", ALT)
        d.see("Между столбцами", "По ширине листа", "По ширине текста", "50 %", "200 %")
        d.keyboard.press("esc")
        d.see(hidden=["По ширине листа"])
        d.keyboard.press("z", ALT)
        d.see("По ширине листа")
        d.keyboard.press("down")
        d.keyboard.press("\r")
        d.see("По ширине листа: 161 %")
        self.wait(lambda: self.color(1260, 300) == PAPER)                               # лист — от края до края
        self.wait(lambda: d.settings.text("texts.zoom") == "sheet")
        d.keyboard.press("0", CTRL)
        d.see("Между столбцами: 117 %")
        self.wait(lambda: self.color(1180, 300) == DESK)
        self.wait(lambda: not d.settings.text("texts.zoom"))
        d.keyboard.press("z", ALT)
        d.see("По ширине текста")
        d.keyboard.press("up")                                                          # с первой строки вверх — на последнюю
        d.keyboard.press("\r")
        d.see("200 %")
        self.wait(lambda: d.settings.text("texts.zoom") == "200")

    def test_steps(self) -> None:
        """«+» и «−» проходят и круглые числа, и готовые масштабы; дальше края — не идут и говорят об этом."""
        d = self.start(LINE * 60, sheet=True)
        for said in ("125 %", "150 %", "По ширине листа: 161 %", "175 %", "200 %", "По ширине текста: 206 %"):
            d.keyboard.press("=", CTRL)
            d.see(said)
        d.keyboard.press("=", CTRL)
        d.see("Крупнее уже нельзя")
        d.keyboard.press("-", CTRL)
        d.see("200 %")

    def test_wheel(self) -> None:
        """Ctrl и колесо меняют масштаб; отпустили Ctrl — колесо снова листает."""
        d = self.start(LINE * 200, sheet=True)
        d.hand.to(640, 400)
        self.hold("LEFT_CTRL")
        d.keyboard.move(wheel=1)
        d.see("125 %")
        d.keyboard.move(wheel=-1)
        d.see("Между столбцами: 117 %")
        self.hold("LEFT_CTRL", False)
        d.keyboard.move(wheel=-1)
        time.sleep(0.5)
        self.assertEqual(self.color(1180, 300), DESK)

    def test_column_over_text(self) -> None:
        """Столбец поверх строк не закрепляется, уходит при наборе и колесе, а его подложка не темнеет от перерисовок."""
        d = self.start(LINE * 3, texts_zoom="sheet", sheet=True)                                    # ниже — чистая бумага: видно, как она темнеет
        d.tang.blend = True
        d.see(hidden=["Вставка"], timeout=SLOW)                                         # показал имя файла и ушёл сам
        d.hand.to(1, 400)
        d.see("Вставка", "Сохранён")
        d.tang.settle()
        shadow = self.color(180, 500)
        self.assertNotEqual(shadow, PAPER)                                              # тень у края
        d.hand.to(24, 333)
        d.see("Жирный", "Ctrl+B")
        d.hand.click(56, 253)
        d.see("Можно скачать")
        d.keyboard.press("esc")
        d.see(hidden=["Можно скачать"])
        d.tang.settle()
        self.assertEqual(self.color(180, 500), shadow)
        d.hand.click(27, 27)
        d.see("закрепить его можно при меньшем масштабе")
        d.hand.to(700, 400)
        d.see(hidden=["Вставка"])
        d.hand.to(1, 400)
        d.see("Вставка")
        d.keyboard.press("x")
        d.see(hidden=["Вставка"])
        self.wait(lambda: self.color(180, 500) == PAPER)                                # на месте тени — снова чистая бумага

    def test_pin_returns(self) -> None:
        """Закреплённый столбец на крупном масштабе уходит, а на обычном закрепляется снова."""
        d = self.start(LINE * 60, sheet=True)
        d.hand.click(27, 27)
        d.hand.to(700, 400)
        time.sleep(1.5)
        d.see("Вставка")
        for _ in range(3):
            d.keyboard.press("=", CTRL)
        d.see("По ширине листа: 161 %", hidden=["Вставка"])
        d.keyboard.press("0", CTRL)
        d.see("Между столбцами: 117 %", "Вставка")
        time.sleep(1.5)
        d.see("Вставка")

    def test_corner_steps_aside(self) -> None:
        """Курсор под плитками — плиток нет; ушёл — они на месте."""
        d = self.start(LINE * 60, sheet=True)
        d.keyboard.press("z", ALT)
        d.see("По ширине текста")
        for key in ("down", "down", "\r"):
            d.keyboard.press(key)
        d.see("По ширине текста: 206 %")
        self.wait(lambda: any("Стр. 1 из" in line for line in d.tang.lines(1100, 1280)))
        d.keyboard.press("\r")                                                          # длинные строки — нечётные: такая встанет под плитки
        d.keyboard.press("end")
        for _ in range(12):
            d.keyboard.press("down")
        for _ in range(8):                                                              # плитки низкие: под ними бывает одна строка из двадцати
            d.keyboard.press("down")
            time.sleep(0.5)
            d.tang.settle()
            if not any("Стр." in line for line in d.tang.lines(1100, 1280)):
                break
        else:
            self.fail("плитки не уступили место курсору")
        d.keyboard.press("home")
        self.wait(lambda: any("Стр." in line for line in d.tang.lines(1100, 1280)))

    def test_sideways(self) -> None:
        """Лист шире окна: Shift и колесо двигают его вбок до самого края, а курсор всегда виден."""
        d = self.start(LINE * 60, texts_zoom="200", sheet=True)
        self.assertEqual(self.color(1260, 300), PAPER)
        d.hand.to(640, 400)
        self.hold("LEFT_SHIFT")
        for _ in range(12):
            d.keyboard.move(wheel=-1)
        self.hold("LEFT_SHIFT", False)
        d.tang.settle()
        self.assertEqual(self.color(1260, 300), PAPER)                                  # за край листа не уехали
        d.keyboard.press("home")
        d.keyboard.press("x")
        self.assertTrue(self.saved().startswith("xраз"))


if __name__ == "__main__":
    unittest.main()
