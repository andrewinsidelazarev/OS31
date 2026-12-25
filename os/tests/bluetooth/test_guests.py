"""Служба bluetooth: чужие программы. Объявления, величины через соединение, права и пределы."""
import struct
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE)]

from bench import B, E, KEYBOARD, BluetoothTest, HidLe, LeDevice, OsError, User, advance, part, word   # noqa: E402

LISTEN, DATA = "bluetooth.listen", "bluetooth.data"


def long(short: int) -> bytes:
    return bytes.fromhex("FB349B5F80000080 00100000".replace(" ", "")) + word(short) + b"\0\0"


class Thermometer(LeDevice):
    """Термометр: рассылает температуру всем и отдаёт её через соединение. Сопряжения не просит."""

    def __init__(self, name: str = "TP35 (1234)", heat: int = 215, wet: int = 48) -> None:
        super().__init__(name, 0x300)
        self.heat, self.wet, self.stays = heat, wet, True
        self.service(0x181A)
        self.number = self.value(0x2A6E, 0x12, lambda: struct.pack("<h", self.heat * 10))
        self.goal = self.value(bytes(range(16)), 0x0C, b"\0")
        self.secret = self.value(0x2A6F, 0x02, 0x05)                                    # только сопряжённым
        self.measure(heat)

    def measure(self, heat: int) -> None:
        self.heat = heat
        self.advert = part(1, b"\6") + part(0xFF, b"\xC2" + struct.pack("<h", heat) + bytes((self.wet, 0x2C)))


class GuestTest(BluetoothTest):
    def refused(self, why: str, call, *args, **more) -> None:
        with self.assertRaises(OsError) as error:
            call(*args, **more)
        self.assertEqual(error.exception.status, E[why])

    def test_thermometer(self) -> None:
        """То, ради чего это сделано: приложение слушает термометр и не просит ничего лишнего."""
        heat = self.air.add(Thermometer())
        self.ready()
        app = User("thermo", LISTEN, watch=False)
        number = app.ask("LISTEN", B["BY_NAME"], 10, data=b"TP35", give=app.news)[0][0]
        self.assertEqual(app.event(B["HEARD"])[1:3], (number, 0))
        self.until(lambda: any(r["data"] == heat.advert for r in app.take(number)), "объявления нет")
        heat.measure(-34)
        advance(11_000)                                                                 # дальше — вспышками
        got = []
        self.until(lambda: got.extend(r for r in app.take(number) if r["data"] == heat.advert) or got, "нового объявления нет", step=100)
        self.assertEqual((got[0]["peer"], got[0]["signal"], got[0]["value"]), (heat.peer, -50, 0))
        scans = [data[0] for code, data in self.air.commands if code == 0x200C]
        self.assertGreater(scans.count(1), 1)
        app.ask("CLOSE", number)
        self.refused("BAD_HANDLE", app.ask, "TAKE", number)
        self.until(lambda: not self.air.scanning, "слушает дальше", step=100)
        count = len(self.air.commands)
        advance(5000)
        self.until(lambda: True)
        self.assertLessEqual(len(self.air.commands), count + 1)

    def test_whose_adverts(self) -> None:
        heat = Thermometer()
        other = LeDevice("Shelly", advert=part(0x16, word(0xFCD2) + b"\x40\1\2"))
        self.air.add(heat)
        self.air.add(other)
        self.ready()
        app = User("app", LISTEN, watch=False)
        wants = {(B["BY_ALL"], b""): {heat.peer, other.peer}, (B["BY_ADDRESS"], heat.peer): {heat.peer}, (B["BY_NAME"], b"Sh"): {other.peer}, (B["BY_SERVICE"], word(0xFCD2)): {other.peer}}
        numbers = {app.ask("LISTEN", by, 5, data=sample)[0][0]: want for (by, sample), want in wants.items()}
        self.refused("FULL", app.ask, "LISTEN", B["BY_ALL"], 0)                         # у одной программы — не больше четырёх
        for number, want in numbers.items():
            got = set()
            self.until(lambda: got.update(r["peer"] for r in app.take(number)) or got >= want, f"не всё услышано: {want}")
            self.assertEqual(got, want)
        second = User("other", LISTEN, watch=False)
        self.refused("BAD_HANDLE", second.ask, "TAKE", next(iter(numbers)))             # чужой номер
        second.ask("LISTEN", B["BY_COMPANY"], 0, data=b"\xC2\xD7")
        for by, sample in ((B["BY_ADDRESS"], b"123"), (B["BY_NAME"], b""), (B["BY_SERVICE"], b"1"), (9, b""), (B["BY_ALL"], b"x")):
            self.refused("BAD_VALUE", second.ask, "LISTEN", by, 0, data=sample)
        self.refused("BAD_VALUE", second.ask, "LISTEN", B["BY_ALL"], 31)

    def test_nobody_takes(self) -> None:
        """Программа слушает, но не забирает: старое пропадает, и она это узнает."""
        heat = self.air.add(Thermometer())
        self.ready()
        app = User("app", LISTEN, watch=False)
        number = app.ask("LISTEN", B["BY_ALL"], 30, give=app.news)[0][0]
        self.until(lambda: self.air.scanning, "не слушает")
        for turn in range(100):
            with self.air.lock:
                self.air.scanning = True
                self.air.advertise(heat, bytes((2, 0xFF, turn)))
        got, lost, last = [], 0, None
        def done() -> bool:
            nonlocal lost, last
            ret, data = app.ask("TAKE", number, room=4096)
            lost += ret[1]
            got.extend(data[at + 18] for at in range(0, len(data) - 19, 20) if data[at + 14:at + 18] == b"\3\0\2\xFF")
            return bool(got) and got[-1] == 99
        self.until(done, "последнего объявления нет")
        self.assertEqual(sum(1 for _ in iter(lambda: app.receive(app.news, 0), None)) > 0, True)
        if lost:
            self.assertGreaterEqual(lost + len(got), 100)
        self.refused("BAD_HANDLE", app.ask, "TAKE", number + 1)

    def test_values(self) -> None:
        """Соединение: таблица величин, чтение, запись, «присылай сам»."""
        heat = self.air.add(Thermometer())
        self.ready()
        app = User("app", DATA, watch=False)
        link, count = app.ask("OPEN", data=heat.peer, give=app.news)[0][:2]
        self.assertEqual(count, 5)
        rows = app.ask("VALUES", link, 0, room=4 * 36)[1] + app.ask("VALUES", link, 4, room=4 * 36)[1]
        rows = [(rows[at:at + 16], rows[at + 16:at + 32], int.from_bytes(rows[at + 32:at + 34], "little"), rows[at + 34]) for at in range(0, len(rows), 36)]
        self.assertIn((long(0x2A6E), long(0x181A), heat.number, 0x12), rows)
        self.assertIn((bytes(range(16)), long(0x181A), heat.goal, 0x0C), rows)
        self.assertEqual(app.ask("READ", link, heat.number, room=20)[1], word(2150))
        app.ask("WRITE", link, heat.goal, 0, data=b"\x19")
        app.ask("WRITE", link, heat.goal, 1, data=b"\x1A")
        self.until(lambda: [e[2] for e in heat.log if e[:2] == ("запись", heat.goal)] == [b"\x19", b"\x1A"], "не записано")
        self.refused("DENIED", app.ask, "READ", link, heat.secret, room=20)             # устройство хочет сопряжения
        self.refused("NOT_FOUND", app.ask, "READ", link, 1, room=20)                    # номера нет в таблице
        heat.notify(heat.number, b"no")
        app.ask("FOLLOW", link, heat.number, 1)
        heat.notify(heat.number, word(2160))
        self.assertEqual(app.event(B["HEARD"])[1:3], (link, 0))
        got = []
        self.until(lambda: got.extend(app.take(link)) or got, "величину не прислали")
        self.assertEqual([(r["value"], r["data"]) for r in got], [(heat.number, word(2160))])
        app.ask("FOLLOW", link, heat.number, 0)
        self.assertEqual(heat.table[heat.number][1], b"\0\0")
        heat.leave()
        self.assertEqual(app.event(B["HEARD"])[1:3], (link, 1))
        self.refused("STOPPED", app.ask, "TAKE", link, room=100)
        self.refused("STOPPED", app.ask, "READ", link, heat.number, room=20)
        app.ask("CLOSE", link)

    def test_shared_link(self) -> None:
        """Две программы читают одно устройство через одну связь; ушла последняя — связь закрыта."""
        heat = self.air.add(Thermometer())
        self.ready()
        one, two = User("one", DATA, watch=False), User("two", DATA, watch=False)
        first, second = one.ask("OPEN", data=heat.peer)[0][0], two.ask("OPEN", data=heat.peer, give=two.news)[0][0]
        self.assertEqual(sum(code == 0x200D for code, _ in self.air.commands), 1)
        one.ask("FOLLOW", first, heat.number, 1)
        two.ask("FOLLOW", second, heat.number, 1)
        one.stop()                                                                      # упала, не попрощавшись
        heat.notify(heat.number, word(1))
        got = []
        self.until(lambda: got.extend(two.take(second)) or got, "вторая не получает")
        self.assertIsNotNone(heat.handle)
        two.ask("CLOSE", second)
        self.until(lambda: heat.handle is None, "связь никому не нужна, но держится")

    def test_keys_are_not_for_programs(self) -> None:
        """Программа с правом читать данные не подслушает клавиатуру."""
        keys = HidLe("Keys", 0x3C1, KEYBOARD, (1,), 1)
        self.pair(keys)
        app = User("spy", DATA, watch=False)
        link, count = app.ask("OPEN", data=keys.peer, give=app.news)[0][:2]
        rows = app.ask("VALUES", link, 0, room=20 * 36)[1]
        self.assertEqual(count, len(rows) // 36)
        self.assertEqual({rows[at + 16:at + 32] for at in range(0, len(rows), 36)}, {long(0x1800), long(0x180F)})
        self.refused("NOT_FOUND", app.ask, "FOLLOW", link, keys.inputs[1], 1)
        self.refused("NOT_FOUND", app.ask, "READ", link, keys.inputs[1], room=20)
        self.type(keys, "p")
        self.assertEqual(self.listener.keys(2)[0], (19, True, "p"))
        self.assertEqual(app.take(link), [])
        self.assertEqual(app.ask("READ", link, keys.battery_row, room=20)[1], b"\x57")
        app.ask("CLOSE", link)
        self.type(keys, "p")                                                            # программа ушла, а клавиатура осталась
        self.assertEqual(self.listener.keys(2)[0], (19, True, "p"))

    def test_rights(self) -> None:
        self.ready()
        nobody, app = User("nobody", "", watch=False), User("app", f"{LISTEN} {DATA}", watch=False)
        self.assertEqual(nobody.state()[0], B["READY"])
        self.assertEqual(nobody.details()["address"].hex(), "564433221102")
        for user, names in ((nobody, ("LISTEN", "OPEN", "VALUES", "READ", "WRITE", "FOLLOW")), (app, ())):
            for name in (*names, "SWITCH", "WATCH", "DEVICES", "SEARCH", "PAIR", "ANSWER", "FORGET"):
                self.refused("DENIED", user.ask, name, data=bytes(7))
        self.refused("NO_OPERATION", self.user.ask, "SWITCH") if False else None
        self.refused("BAD_VALUE", self.user.ask, "PAIR", data=b"12")
        self.refused("BAD_VALUE", app.ask, "OPEN", data=bytes(6) + b"\7")
        self.refused("NO_OPERATION", app.ask, "OPEN", data=bytes(7))                    # Classic
        self.refused("BAD_HANDLE", app.ask, "READ", 5, 1)

    def test_limits(self) -> None:
        """Одна программа не займёт все связи; занятые возвращаются, когда программа уходит."""
        devices = [self.air.add(Thermometer(f"T{n}")) for n in range(4)]
        self.ready()
        one, two = User("one", DATA, watch=False), User("two", DATA, watch=False)
        one.ask("OPEN", data=devices[0].peer)
        one.ask("OPEN", data=devices[1].peer)
        self.refused("FULL", one.ask, "OPEN", data=devices[2].peer)
        two.ask("OPEN", data=devices[2].peer)
        self.refused("FULL", two.ask, "OPEN", data=devices[3].peer)
        self.assertIsNone(devices[3].handle)
        one.stop()
        self.until(lambda: devices[0].handle is None and devices[1].handle is None, "связи ушедшей программы держатся")
        two.ask("OPEN", data=devices[3].peer)

    def test_strange_tables(self) -> None:
        """Таблица величин с ошибками: отказ или связь, но не беда."""
        import random
        chance = random.Random(6)
        self.ready()
        app = User("app", DATA, watch=False)
        for turn in range(12):
            device = Thermometer(f"S{turn}")
            answer = device.send
            def lie(channel: int, data: bytes, size: int = 27, answer=answer) -> None:
                data = bytearray(data)
                for _ in range(chance.randrange(3)):
                    data[chance.randrange(len(data))] = chance.randrange(256)
                answer(channel, bytes(data)[:chance.choice((len(data), len(data), len(data) - 1))], size)
            device.send = lie
            self.air.add(device)
            try:
                link = app.ask("OPEN", data=device.peer, timeout=1500)[0][0]
                app.ask("CLOSE", link)
            except OsError as error:
                if error.status == E["TIMEOUT"]:
                    advance(21_000)
            device.near = False
            device.leave()
        self.until(lambda: self.user.state() == (B["READY"], 0, 0), "служба не ответила")
        good = self.air.add(Thermometer("Good"))
        self.until(lambda: app.ask("OPEN", data=good.peer)[0][0], "хорошее устройство не открылось")


if __name__ == "__main__":
    unittest.main()
