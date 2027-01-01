"""Служба clipboard: настоящая служба, а программы, которые кладут и берут, — из Python."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from host import ABI, Client, Module, OsError                                           # noqa: E402

C = {name[10:]: value for name, value in ABI.items() if name.startswith("CLIPBOARD_")}  # noqa: E741
TEXT, FILES, CUT = C["TEXT"], C["FILES"], C["CUT"]


class Program(Client):
    """Программа с буфером обмена: кладёт, берёт и слушает о переменах."""

    def __init__(self, name: str = "program") -> None:
        super().__init__(name, host.PROGRAM, "")                                        # прав у неё нет: буфер открыт всем
        self.link = self.open("clipboard")

    def put(self, kind: int, text: str) -> int:
        return self.call(self.link, C["PUT"], kind, data=text.encode())[0][0]

    def get(self, kind: int = 0, room: int = 65536) -> tuple[int, int, int, str]:
        (have, size, number, _), data = self.call(self.link, C["GET"], kind, room=room)
        return have, size, number, data.decode()

    def watch(self) -> int:
        port = self.port()
        self.call(self.link, C["WATCH"], give=port)
        return port

    def news(self, port: int) -> list:
        out = []
        while got := self.receive(port, 200):
            out.append((got[0].code, got[0].arg[0], got[0].arg[1]))
        return out


class ClipboardTest(unittest.TestCase):
    def setUp(self) -> None:
        self.service = Module("clipboard")
        self.a, self.b = Program("files"), Program("console")

    def tearDown(self) -> None:
        for part in (self.a, self.b, self.service):
            part.stop()

    def test_text_goes_from_one_program_to_another(self) -> None:
        self.assertEqual(self.b.get(), (0, 0, 0, ""))                                   # после включения буфер пуст
        first = self.a.put(TEXT, "Привет, OS31")
        self.assertEqual(self.b.get(), (TEXT, len("Привет, OS31".encode()), first, "Привет, OS31"))
        self.assertEqual(self.b.get(TEXT)[3], "Привет, OS31")
        self.assertEqual(self.b.get(FILES)[0], 0)                                       # файлов там нет
        second = self.b.put(TEXT, "другое")                                             # новое заменяет прежнее целиком
        self.assertEqual((second, self.a.get()[3]), (first + 1, "другое"))
        self.b.put(TEXT, "")                                                            # пустое — очистить
        self.assertEqual(self.a.get()[:2], (0, 0))

    def test_files_and_cut(self) -> None:
        paths = "/evo/GAMES/Elite.spg\n/evo/Письмо.txt"
        self.a.put(FILES | CUT, paths)
        have, size, _, text = self.b.get(FILES)
        self.assertEqual((have, text), (FILES | CUT, paths))                            # вырезано: вставка переместит
        self.assertEqual(self.b.get(TEXT)[3], paths)                                    # как текст — те же пути: в консоль или в поле
        self.a.put(FILES, paths)
        self.assertEqual(self.b.get()[0], FILES)

    def test_news(self) -> None:
        port = self.b.watch()
        number = self.a.put(TEXT, "раз")
        self.assertEqual(self.b.news(port), [(C["EV_CHANGED"], TEXT, number)])
        self.a.put(TEXT, "")
        self.assertEqual(self.b.news(port), [(C["EV_CHANGED"], 0, number + 1)])

    def test_refusals(self) -> None:
        for kind, data in ((3, b"x"), (TEXT | CUT, b"x"), (FILES | 0x200, b"/a"), (TEXT, b"\xff\xfe")):   # не тот вид, не та пометка, не UTF-8
            with self.assertRaises(OsError) as refused:
                self.a.call(self.a.link, C["PUT"], kind, data=data)
            self.assertEqual(refused.exception.status, ABI["OS_E_BAD_VALUE"], (kind, data))
        with self.assertRaises(OsError) as refused:
            self.a.call(self.a.link, C["PUT"], TEXT, data=b"x" * (C["LIMIT"] + 1))
        self.assertEqual(refused.exception.status, ABI["OS_E_TOO_BIG"])
        self.a.put(TEXT, "x" * C["LIMIT"])                                              # ровно предел — можно
        have, size, _, text = self.b.get(TEXT, room=16)                                 # места в ответе мало — придёт начало
        self.assertEqual((have, size, text), (TEXT, C["LIMIT"], "x" * 16))
        self.assertEqual(self.b.get()[0], TEXT)                                         # отказы прежнего не испортили


if __name__ == "__main__":
    unittest.main()
