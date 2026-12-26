"""Имя NetBIOS службы smb (modules/smb/src/names.rs): по нему Проводник Windows находит плату — «\\\\OS31».

Windows шлёт вопрос «у кого такое имя?» на порт 137 UDP; здесь вопросы шлёт проверка, а отвечает настоящая служба.
"""
import socket
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from smbbench import SmbTest                                                            # noqa: E402

NB, NBSTAT = 0x20, 0x21                                                                 # вопросы: адрес имени и имена машины
MAC = b"\x02\x11\x22\x33\x44\x55"                                                       # сетевая карта стенда (host/winnet.py)


def encoded(name: bytes, kind: int) -> bytes:
    """Имя NetBIOS в посылке: 15 знаков и номер службы, каждый байт — двумя буквами от «A» до «P»."""
    raw = b"*" + bytes(15) if name == b"*" else name.ljust(15, b" ") + bytes([kind])
    return bytes([32]) + bytes(letter for byte in raw for letter in (0x41 + (byte >> 4), 0x41 + (byte & 15))) + b"\0"


def question(name: bytes, kind: int = 0x20, what: int = NB, number: int = 0x1234, flags: int = 0x0110, count: int = 1) -> bytes:
    """Вопрос, как его шлёт Windows: «искать, спрашиваю всех»."""
    return struct.pack(">HHHHHH", number, flags, count, 0, 0, 0) + encoded(name, kind) + struct.pack(">HH", what, 1)


class NamesTest(SmbTest):
    def ask(self, packet: bytes, wait: float = 3) -> bytes | None:
        """Послать службе и ждать ответа; None — не ответила."""
        self.until(lambda: 137 in self.net.ports)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as asker:
            asker.bind(("127.0.0.1", 0))
            asker.settimeout(wait)
            asker.sendto(packet, ("127.0.0.1", self.net.ports[137]))
            try:
                return asker.recvfrom(2048)[0]
            except (socket.timeout, ConnectionError):                                   # порт закрыт — Windows говорит об этом ошибкой
                return None

    def test_address_of_the_name(self) -> None:
        for name, kind, number in ((b"OS31", 0x20, 0x1234), (b"os31", 0x20, 0x0001), (b"OS31", 0x00, 0xFFFF)):  # сервер файлов и сама машина
            with self.subTest(name=name, kind=kind):
                answer = self.ask(question(name, kind, number=number))
                self.assertIsNotNone(answer)
                head = struct.unpack_from(">HHHHHH", answer)
                self.assertEqual(head, (number, 0x8500, 0, 1, 0, 0))                    # ответ хозяина имени, один
                self.assertEqual(answer[12:46], encoded(name, kind))                    # имя — как спросили
                kind_, class_, seconds, size, flags = struct.unpack_from(">HHIHH", answer, 46)
                self.assertEqual((kind_, class_, seconds, size, flags), (NB, 1, 300000, 6, 0))
                self.assertEqual((answer[58:62], len(answer)), (bytes([127, 0, 0, 1]), 62))  # адрес платы

    def test_names_of_the_machine(self) -> None:
        for name, kind in ((b"*", 0), (b"OS31", 0x00)):                                 # так спрашивает nbtstat -A и так — по имени
            with self.subTest(name=name):
                answer = self.ask(question(name, kind, what=NBSTAT, flags=0x0000))
                self.assertIsNotNone(answer)
                self.assertEqual(struct.unpack_from(">HHHHHH", answer), (0x1234, 0x8400, 0, 1, 0, 0))
                kind_, class_, seconds, size = struct.unpack_from(">HHIH", answer, 46)
                self.assertEqual((kind_, class_, seconds, size, answer[56]), (NBSTAT, 1, 0, 1 + 2 * 18 + 46, 2))
                names = [answer[57 + 18 * i:75 + 18 * i] for i in range(2)]
                self.assertEqual(names, [b"OS31".ljust(15) + bytes([0x00, 0x04, 0x00]), b"OS31".ljust(15) + bytes([0x20, 0x04, 0x00])])
                self.assertEqual((answer[93:99], answer[99:], len(answer)), (MAC, bytes(40), 139))

    def test_only_our_name_and_only_questions(self) -> None:
        silent = {
            "чужое имя": question(b"OTHER"),
            "наше имя с хвостом": question(b"OS311"),
            "другая служба (главный в домене)": question(b"OS31", 0x1B),
            "это ответ, а не вопрос": question(b"OS31", flags=0x8500),
            "регистрация имени, а не поиск": question(b"OS31", flags=0x2910),
            "вопросов два": question(b"OS31", count=2),
            "класс не IN": question(b"OS31")[:-2] + b"\x00\x03",
            "вид вопроса не NB": question(b"OS31", what=0x01),
            "звёздочка, но спрашивают адрес": question(b"*", 0, what=NB),
            "обрывок": question(b"OS31")[:30],
            "буквы не от A до P": question(b"OS31")[:13] + b"ZZ" + question(b"OS31")[15:],
            "мусор": bytes(range(64)),
            "пусто": b"",
        }
        for why, packet in silent.items():
            with self.subTest(why):
                self.assertIsNone(self.ask(packet, wait=0.3))
        self.assertIsNotNone(self.ask(question(b"OS31")))                               # после всего этого служба жива

    def test_closed_share_has_no_name(self) -> None:
        self.assertIsNotNone(self.ask(question(b"OS31")))
        self.settings.put("smb.open", "no")                                             # доступ закрыли: порт 137 закрыт тоже
        self.until(lambda: self.ask(question(b"OS31"), wait=0.3) is None)
        del self.net.ports[137]
        self.settings.put("smb.open", "yes")
        self.until(lambda: 137 in self.net.ports)
        self.assertIsNotNone(self.ask(question(b"OS31")))


if __name__ == "__main__":
    import unittest
    unittest.main()
