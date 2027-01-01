"""Служба evo целиком: кто и что может попросить, в каком порядке уходят приказы, кому и когда сообщается о сеансе.

На том конце провода — Evo на Python: она говорит по каналу так же, как OS.SPG, но отвечает, что велит проверка. Сам канал, потери в
линии и настоящую OS.SPG проверяет tests/evo.
"""
import struct
import sys
import threading
import time
import unittest
from pathlib import Path

sys.path[:0] = [str(Path(__file__).resolve().parent.parent / "host")]

import host                                                                             # noqa: E402
from host import ABI, Client, Module, OsError, Service                                  # noqa: E402

A = {name[4:]: value for name, value in ABI.items() if name.startswith("EVO_")}
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}
SD = A["SD"]
HELLO, INPUT, DONE, SECTORS, PULL = 0x47, 0x4A, 0x4C, 0x4B, 0x49


def total(data: bytes) -> int:
    return ~sum(data) & 0xFF


class Evo(Service):
    """Драйвер evospi и компьютер за ним. DMA здесь не нужен: всё идёт обычными обменами."""

    def __init__(self) -> None:
        self.buffer, self.waiting, self.number = bytearray(64), None, 0
        self.lock = threading.Condition()
        self.bytes = b""                                                                # пришедшие, но ещё не целый кадр
        self.portion = b""                                                              # что «принял» DMA
        super().__init__("evospi", "evo.spi", self.driver)

    def driver(self, r, data):
        with self.lock:
            if r.code == A["SPI_WAIT"]:
                self.waiting = r
                self.lock.notify_all()
                return None
            if r.code == A["SPI_PUT"]:
                self.buffer[r.arg[0]:r.arg[0] + len(data)] = data
                self.lock.notify_all()
            if r.code == A["SPI_SEND"]:
                self.block = bytes(data)                                                # блок, выставленный для DMA
            return 0, (), self.portion if r.code == A["SPI_TAKE"] else b""

    def turn(self, data: bytes = b"", flags: int = 0, echo: bytes | None = None) -> int:
        """Один обмен: отдать до 54 байтов и забрать, что есть. echo — что Evo перед этим вернула через DMA: прочитанный блок."""
        self.number = (self.number + 1) & 0xFF
        request = bytes([0xC3, self.number, flags, len(data), 54]) + data
        with self.lock:
            assert self.lock.wait_for(lambda: self.waiting is not None, 5), "служба не ждёт Evo"
            waiting, self.waiting = self.waiting, None
            self.buffer[:len(request) + 1] = request + bytes([total(request)])
            if echo is not None:
                self.portion = echo
            self.reply(waiting, 0, (A["SPI_GOT"], len(echo), 0) if echo is not None else (0, 0, 0), bytes(self.buffer))
            assert self.lock.wait_for(lambda: self.buffer[0] == 0x3C and self.buffer[1] == self.number, 5), "служба не ответила"
            _, _, status, size, taken = self.buffer[:5]
            assert taken == len(data) and self.buffer[5 + size] == total(self.buffer[:5 + size])
            self.bytes += self.buffer[5:5 + size]
            return status

    def say(self, code: int, data: bytes = b"", flags: int = 0) -> None:
        body = bytes([code]) + struct.pack("<H", len(data)) + data
        xor = 0
        for byte in body:
            xor ^= byte
        frame = b"\x5A" + body + bytes([xor])
        for at in range(0, len(frame), 54):
            self.turn(frame[at:at + 54], flags)
            flags = 0

    def hear(self, seconds: float = 5) -> tuple[int, bytes] | None:
        """Следующий кадр от службы."""
        end = time.monotonic() + seconds
        while True:
            if len(self.bytes) >= 4 and len(self.bytes) >= 5 + (size := self.bytes[2] | self.bytes[3] << 8):
                frame, self.bytes = self.bytes[:5 + size], self.bytes[5 + size:]
                return frame[1], frame[4:-1]
            if self.buffer[60] == 0xA5:
                self.turn()
            elif time.monotonic() > end:
                return None
            else:
                time.sleep(0.002)

    def hello(self, version: int = 0x0003, boot: int = SD, protocol: int = 1) -> int:
        self.bytes = b""
        self.say(HELLO, bytes([protocol, version >> 8, version & 255, boot, 1]), 0x81)
        code, answer = self.hear()
        assert code == 0xC7
        return answer[0]

    def order(self) -> tuple[int, int, bytes]:
        """Следующий приказ: код, номер, данные."""
        code, data = self.hear()
        return code, data[0], data[1:]

    def done(self, number: int, result: int = 0, answer: bytes = b"") -> None:
        self.say(DONE, bytes([number, result]) + answer)


class Later:
    """Вызов в своём потоке: результат — через result()."""

    def __init__(self, function, *args, **more) -> None:
        self.value = self.error = None

        def run() -> None:
            try:
                self.value = function(*args, **more)
            except Exception as error:                                                  # noqa: BLE001
                self.error = error
        self.thread = threading.Thread(target=run, daemon=True)
        self.thread.start()

    def result(self):
        self.thread.join(10)
        assert not self.thread.is_alive(), "вызов не закончился"
        if self.error is not None:
            raise self.error
        return self.value


class OrdersTest(unittest.TestCase):
    def setUp(self) -> None:
        host.forget()
        self.evo = Evo()
        self.module = Module("evo")
        self.disk = Client("disk", host.SERVICE, "evo")
        self.service = self.disk.open("evo")

    def tearDown(self) -> None:
        self.disk.stop()
        self.module.stop()
        self.evo.stop()
        self.assertEqual(self.module.faults(), 0)

    def state(self) -> list:
        return self.disk.call(self.service, A["STATE"])[0][:3]

    def later(self, code: int, *args, **more) -> Later:
        return Later(self.disk.call, self.service, code, *args, **more)

    def order(self, code: int, data: bytes = b"", session: int = 0, room: int = 1024) -> Later:
        return self.later(A["ORDER"], code, session, data=data, room=room)

    def refused(self, call, error: str, result: int = 0) -> OsError:
        with self.assertRaises(OsError) as caught:
            call()
        self.assertEqual((caught.exception.status, (caught.exception.ret or [0])[0]), (E[error], result))
        return caught.exception

    def test_session(self) -> None:
        port = self.disk.port()
        self.disk.call(self.service, A["WATCH"], give=port)
        self.assertEqual(self.state()[0], 0)
        self.assertEqual(self.evo.hello(0x0102, A["SMUC_MASTER"]), 0)
        first = self.state()[0]                                                         # с чего начать, решают часы: у прежнего запуска службы номера были другие
        self.assertEqual(self.state(), [first, A["SMUC_MASTER"], 0x0102])
        self.assertNotEqual(first, 0)
        request, _ = self.disk.receive(port, 5000)
        self.assertEqual((request.code, list(request.arg)[:2]), (A["CHANGED"], [first, A["SMUC_MASTER"]]))
        self.assertEqual(self.evo.hello(), 0)
        self.assertEqual(self.state(), [first + 1, SD, 0x0003])
        self.assertEqual(self.evo.hello(protocol=2), 1)                                 # чужой протокол
        self.assertEqual(self.state()[0], 0)
        self.assertEqual([list(self.disk.receive(port, 5000)[0].arg)[0] for _ in range(2)], [first + 1, 0])
        self.evo.say(0x48)
        self.assertEqual(self.evo.hear(), (0xC8, b"\1"))                                # «ESP тебя не знает»

    def test_who_may_ask(self) -> None:
        guest = Client("guest", host.PROGRAM, "")
        service = guest.open("evo")
        self.evo.hello()
        self.assertEqual(guest.call(service, A["STATE"])[0][0], self.state()[0])
        for code in ("ORDER", "READ", "WRITE", "STORE", "INPUT"):
            self.refused(lambda: guest.call(service, A[code], A["ORDER_CELLS_GET"], data=b"\0"), "DENIED")
        self.refused(lambda: guest.call(service, 77), "NO_OPERATION")
        self.refused(lambda: guest.call(service, A["WATCH"]), "BAD_VALUE")
        guest.stop()
        for args, data in (((A["ORDER"], A["ORDER_READ"]), b""), ((A["ORDER"], A["ORDER_WRITE"]), b""), ((A["ORDER"], A["ORDER_START"] + 1), b""), ((A["ORDER"], A["ORDER_PORTS"]), bytes(1024)),
                           ((A["READ"], A["SERIAL"], 0, 1), b""), ((A["READ"], A["DEVICES"], 0, 1), b""), ((A["READ"], SD, 0, 0), b""), ((A["READ"], SD, 0, 16), b""), ((A["READ"], SD, 0, 2), b""),
                           ((A["WRITE"], SD, 0, 2), bytes(512)), ((A["WRITE"], SD, 0, 0), b""), ((A["STORE"], SD, 0, 2), bytes(512)), ((A["STORE"], SD, 0, 0), b"")):
            self.refused(lambda: self.disk.call(self.service, *args, data=data, room=1023), "BAD_VALUE")
        self.refused(lambda: self.disk.call(self.service, A["WRITE"], SD, 0, 16, data=bytes(16 * 512)), "TOO_BIG")
        self.refused(lambda: self.disk.call(self.service, A["STORE"], SD, 0, 16, data=bytes(16 * 512)), "TOO_BIG")
        self.assertIsNone(self.evo.hear(0.1))                                           # до Evo ничего из этого не дошло

    def test_order_and_answer(self) -> None:
        self.refused(self.order(A["ORDER_CELLS_GET"], b"\0").result, "IO", A["E_SESSION"])
        self.evo.hello()
        call = self.order(A["ORDER_CELLS_GET"], b"\xB2\xB0", self.state()[0])
        code, number, data = self.evo.order()
        self.assertEqual((code, data), (A["ORDER_CELLS_GET"], b"\xB2\xB0"))
        self.evo.done(number, 0, b"\0\1")
        self.assertEqual(call.result()[1], b"\0\1")
        call = self.order(A["ORDER_PORTS"], b"\1", room=1)
        self.evo.done(self.evo.order()[1], 0, b"abc")
        self.assertEqual(call.result()[1], b"a")
        call = self.order(A["ORDER_PORTS"], b"\1")
        self.evo.done(self.evo.order()[1], A["E_WAIT"], b"abc")
        self.refused(call.result, "IO", A["E_WAIT"])
        self.refused(self.order(A["ORDER_CELLS_GET"], b"\0", 7).result, "IO", A["E_SESSION"])       # не тот сеанс

    def test_sectors(self) -> None:
        self.evo.hello()
        call = self.later(A["READ"], A["NEMO_MASTER"], 0x12345, 2, 0, room=1024)
        code, number, data = self.evo.order()
        self.assertEqual((code, data), (A["ORDER_READ"], struct.pack("<BIB", A["NEMO_MASTER"], 0x12345, 2)))
        sums = struct.pack("<2H", 0xA55A + 256, 0xA55A + 512)
        self.sectors(number, 0x12345, b"\1\0" * 256 + b"\2\0" * 256, sums)
        self.assertEqual(call.result()[1], b"\1\0" * 256 + b"\2\0" * 256)
        call = self.later(A["WRITE"], SD, 9, 1, self.state()[0], data=b"w" * 512)
        code, number, data = self.evo.order()
        self.assertEqual((code, data), (A["ORDER_WRITE"], struct.pack("<BIB", SD, 9, 1)))
        self.evo.say(PULL, bytes([2, 0, 0, number]))
        self.assertEqual(self.evo.hear(), (0xC9, b"w" * 512))
        self.evo.done(number)
        call.result()

    def test_store(self) -> None:
        """Записать и сверить. OS.SPG 0.5 — один приказ: она сама просит блоки (запрос с признаком 20: [номер приказа][номер блока]),
        а потом присылает то, что прочитала с диска. Совпало с тем, что просили записать, — исполнено, нет — «записалось не то»."""
        self.evo.hello(0x0005)
        data = bytes(range(256)) * 2 + bytes(reversed(range(256))) * 2
        nemo = A["NEMO_MASTER"]
        for back, result in ((data, 0), (data[:700] + b"?" + data[701:], A["E_VERIFY"])):
            call = self.later(A["STORE"], nemo, 9, 2, 0, data=data)
            code, number, body = self.evo.order()
            self.assertEqual((code, body), (A["ORDER_STORE"], struct.pack("<BIB", nemo, 9, 2)))
            self.assertEqual(self.evo.turn(bytes([number, 0]), 0x20) & 0x0A, 0x02)                  # блок 0 выставлен
            self.assertEqual(self.evo.block[:512], data[:512])
            self.assertEqual(self.evo.turn(bytes([number, 1]), 0x20, echo=b"x" * 512) & 0x0A, 0x0A)    # вернулся не таким — он же ещё раз
            self.assertEqual(self.evo.block[:512], data[:512])
            self.assertEqual(self.evo.turn(bytes([number, 1]), 0x20, echo=data[:512]) & 0x0A, 0x02)    # дошёл — выставлен блок 1
            self.assertEqual(self.evo.block[:512], data[512:])
            self.assertEqual(self.evo.turn(bytes([number, 2]), 0x20, echo=data[512:]) & 0x0A, 0)       # «за последним» блока нет: дошёл и он
            self.sectors(number, 9, back, b"")                                                      # прочитанное с диска, сумм нет
            if result:
                self.refused(call.result, "IO", result)
            else:
                call.result()
        self.assertEqual(self.evo.turn(bytes([number, 0]), 0x20) & 0x0A, 0)                         # приказа уже нет — нет и блоков
        call = self.later(A["STORE"], nemo, 9, 1, 0, data=data[:512])                               # блок трижды вернулся не таким
        number = self.evo.order()[1]
        self.assertEqual(self.evo.turn(bytes([number, 0]), 0x20) & 0x0A, 0x02)
        for want in (0x0A, 0x0A, 0x08):
            self.assertEqual(self.evo.turn(bytes([number, 1]), 0x20, echo=b"y" * 512) & 0x0A, want)
        self.evo.done(number, A["E_PULL"])                                                          # и Evo отказывается от приказа
        self.refused(call.result, "IO", A["E_PULL"])

    def test_sd_store(self) -> None:
        """На обеих картах проверяем целиком эхо, затем прочитанное с карты. В 0.8 окно 8 КБ, в 0.9 — 16 КБ."""
        for version, count in ((8, 16), (9, 32)):
            with self.subTest(version=version):
                self.evo.hello(version)
                self.sd_store(count)

    def sd_store(self, count: int) -> None:
        data = bytes(range(256)) * (2 * count)
        self.refused(lambda: self.disk.call(self.service, A["STORE"], A["NEMO_MASTER"], 0, 16, data=data[:8192]), "TOO_BIG")
        self.refused(lambda: self.disk.call(self.service, A["STORE"], SD, 0, count + 1, data=data + bytes(512)), "TOO_BIG")
        for device, back in ((SD, data), (A["SD2"], data[:-1] + b"?")):
            call = self.later(A["STORE"], device, 0x123456, count, 0, data=data)
            code, number, body = self.evo.order()
            self.assertEqual((code, body), (A["ORDER_STORE_SD"], struct.pack("<BIB", device, 0x123456, count)))
            ask = bytes([number]) + body
            confirm = ask[:-1] + b"\0"
            self.assertFalse(self.evo.turn(confirm, 0x40) & 0x20)                            # без передачи данных разрешения нет
            self.assertFalse(self.evo.turn(bytes([number, 0]), 0x20) & 2)                   # старый формат не подходит
            self.assertEqual(self.evo.turn(ask, 0x40) & 0x7E, 2)
            self.assertEqual(self.evo.block, data + bytes(4))
            self.assertEqual(self.evo.turn(confirm, 0x40, echo=data[:-1]) & 0x7E, 0x0A)      # оборвалось перед последним байтом
            self.assertEqual(self.evo.turn(confirm, 0x40, echo=data) & 0x7E, 0x20)
            self.evo.number -= 1
            self.assertEqual(self.evo.turn(confirm, 0x40) & 0x7E, 0x20)                     # потерялся ответ
            self.sectors(number, 0x123456, back, b"")
            if back == data:
                call.result()
            else:
                self.refused(call.result, "IO", A["E_VERIFY"])
            self.evo.number -= 1
            self.assertFalse(self.evo.turn(confirm, 0x40) & 0x20)                            # номер от PORTION_DONE, ответ чужой
            self.assertFalse(self.evo.turn(ask, 0x40) & 2)
            self.assertFalse(self.evo.turn(confirm, 0x40, echo=data) & 0x20)

    def test_store_sd_series(self) -> None:
        """Между полными порциями по 16 КиБ приходят короткие. DMA выдаёт только данные текущего приказа."""
        self.evo.hello(9)
        for i in range(66):
            count = 16 if i % 11 == 0 else 32
            data = bytes([i]) * (count * 512)
            call = self.later(A["STORE"], SD, i * 32, count, 0, data=data)
            _, number, body = self.evo.order()
            ask = bytes([number]) + body
            self.assertEqual(self.evo.turn(ask, 0x40) & 0x7E, 2)
            self.assertEqual(self.evo.block, data + bytes(4))
            self.assertEqual(self.evo.turn(ask[:-1] + b"\0", 0x40, echo=data) & 0x7E, 0x20)
            self.sectors(number, i * 32, data, b"")
            call.result()

    def test_sd_store_needs_confirmation(self) -> None:
        """Данные до выдачи разрешения на запись не принимаются даже с верным номером и адресом."""
        self.evo.hello(8)
        data = b"x" * 512
        call = self.later(A["STORE"], SD, 9, 1, 0, data=data)
        _, number, body = self.evo.order()
        ask = bytes([number]) + body
        self.assertEqual(self.evo.turn(ask, 0x40) & 0x7E, 2)
        self.assertFalse(self.evo.turn(ask[:2] + struct.pack("<IB", 10, 0), 0x40, echo=data) & 0x20)
        self.sectors(number, 9, data, b"")
        self.evo.done(number, A["E_PULL"])
        self.refused(call.result, "IO", A["E_PULL"])

    def test_store_with_an_older_agent(self) -> None:
        """OS.SPG до 0.5 приказа STORE не знает: с ней — приказ записи и приказ чтения, сверяет служба."""
        self.evo.hello()
        nemo, data = A["NEMO_MASTER"], b"\1\0" * 256
        for back, total_, result in ((data, 256, 0), (b"\2\0" * 256, 512, A["E_VERIFY"])):
            call = self.later(A["STORE"], nemo, 9, 1, 0, data=data)
            code, number, body = self.evo.order()
            self.assertEqual((code, body), (A["ORDER_WRITE"], struct.pack("<BIB", nemo, 9, 1)))
            self.evo.say(PULL, bytes([2, 0, 0, number]))
            self.assertEqual(self.evo.hear(), (0xC9, data))
            self.evo.done(number)
            code, number, body = self.evo.order()
            self.assertEqual((code, body), (A["ORDER_READ"], struct.pack("<BIB", nemo, 9, 1)))
            self.sectors(number, 9, back, struct.pack("<H", 0xA55A + total_))
            if result:
                self.refused(call.result, "IO", result)
            else:
                call.result()

    def sectors(self, number: int, first: int, data: bytes, sums: bytes) -> None:
        """Больше килобайта кадром не передать: служба ждёт порцию через DMA. Здесь её заменяет драйвер: порция «пришла»."""
        body = data + sums
        ask = bytes([SECTORS]) + struct.pack("<H", len(body)) + struct.pack("<BI", number, first)
        self.assertTrue(self.evo.turn(ask, 0x10) & 0x10)
        self.evo.portion = body
        self.evo.number = (self.evo.number + 1) & 0xFF
        request = bytes([0xC3, self.evo.number, 0x08, 0, 54])
        with self.evo.lock:
            self.assertTrue(self.evo.lock.wait_for(lambda: self.evo.waiting is not None, 5))
            waiting, self.evo.waiting = self.evo.waiting, None
            self.evo.buffer[:6] = request + bytes([total(request)])
            self.evo.reply(waiting, 0, (A["SPI_GOT"], -(-len(body) // 512) * 512, 0), bytes(self.evo.buffer))
            self.assertTrue(self.evo.lock.wait_for(lambda: self.evo.buffer[0] == 0x3C and self.evo.buffer[1] == self.evo.number, 5))
            self.assertTrue(self.evo.buffer[2] & 0x20)

    def test_quick_orders_go_before_disks(self) -> None:
        self.evo.hello()
        first = self.order(A["ORDER_SYNC"], bytes([SD]))
        _, number, _ = self.evo.order()
        slow = [self.order(A["ORDER_FETCH"], bytes([SD, index]) + bytes(10)) for index in (0, )]
        time.sleep(0.1)
        slow.append(self.order(A["ORDER_INFO"], bytes([SD])))
        time.sleep(0.1)
        quick = [self.order(A["ORDER_CELLS_GET"], b"\0"), self.order(A["ORDER_PUT"], b"\x10\0\0x")]
        time.sleep(0.1)
        seen = []
        for _ in range(5):
            self.evo.done(number)
            if len(seen) < 4:
                code, number, _ = self.evo.order()
                seen.append(code)
        self.assertEqual({*seen[:2]}, {A["ORDER_CELLS_GET"], A["ORDER_PUT"]})
        self.assertEqual(seen[2:], [A["ORDER_FETCH"], A["ORDER_INFO"]])
        for call in [first, *slow, *quick]:
            call.result()

    def test_old_agent_does_not_run_programs(self) -> None:
        self.evo.hello(0x0002)
        for name in ("PUT", "FETCH", "CALL", "START"):
            self.refused(self.order(A[f"ORDER_{name}"], bytes(12)).result, "IO", A["E_ORDER"])
        self.assertIsNone(self.evo.hear(0.1))
        self.assertNotEqual(self.state()[0], 0)                                         # разговор при этом не кончился

    def test_started_program_ends_the_session(self) -> None:
        port = self.disk.port()
        self.disk.call(self.service, A["WATCH"], give=port)
        for code, silent in ((A["ORDER_START"], False), (A["ORDER_RUN_WC"], False), (A["ORDER_START"], True)):
            self.evo.hello()
            self.assertEqual(list(self.disk.receive(port, 5000)[0].arg)[:2], [self.state()[0], SD])
            call = self.order(code, bytes(4))
            order = self.evo.order()
            if silent:                                                                  # ответ пропал: считаем, что ушла
                for _ in range(10):
                    host.advance(5000)
                    time.sleep(0.12)
                self.refused(call.result, "IO", A["E_TIMEOUT"])
            else:
                self.evo.done(order[1])
                call.result()
            self.assertEqual(self.state()[0], 0)
            self.assertEqual(list(self.disk.receive(port, 5000)[0].arg)[:2], [0, SD])
        self.evo.hello()
        call = self.order(A["ORDER_START"], bytes(4))
        self.evo.done(self.evo.order()[1], A["E_ORDER"])                                # отказ: OS.SPG осталась
        self.refused(call.result, "IO", A["E_ORDER"])
        self.assertNotEqual(self.state()[0], 0)

    def test_text_does_not_take_the_monitor_from_tang(self) -> None:
        self.evo.hello()

        def order(code: int, data: bytes, result: int = 0) -> None:
            call = self.order(code, data)
            self.evo.done(self.evo.order()[1], result)
            call.result()
        text, screen = A["ORDER_TEXT"], A["ORDER_SCREEN"]
        order(text, b"\0\7")
        order(screen, b"\1")
        self.refused(self.order(text, b"\0\7").result, "IO", A["E_ORDER"])
        order(screen, b"\0")
        order(text, b"\0\7")
        with self.assertRaises(OsError):
            order(screen, b"\1", A["E_ORDER"])                                          # не вышло — монитор у Evo
        order(text, b"\0\7")
        order(screen, b"\1")
        self.evo.hello()                                                                # сброс Evo: монитор снова у неё
        order(text, b"\0\7")

    def test_input(self) -> None:
        def frames(answer) -> tuple:
            (next_one, missed, *_), data = answer
            out = []
            while data:
                size = data[0] | data[1] << 8
                out.append(data[2:2 + size])
                data = data[2 + size:]
            return next_one, missed, out
        self.refused(lambda: self.disk.call(self.service, A["INPUT"], room=64), "TOO_BIG")
        call = self.later(A["INPUT"], room=2048)
        time.sleep(0.1)
        self.evo.say(INPUT, b"\0\0\0\0\x1C")                                            # сеанса нет — и ввода нет
        self.evo.hello()
        next_one, missed, got = frames(call.result())
        self.assertEqual((missed, got), (0, [b""]))                                     # новый сеанс: все клавиши отпущены
        call = self.later(A["INPUT"], next_one, room=2048)
        self.evo.say(INPUT, b"\1\2\3\4" + bytes(range(100)))
        next_one, missed, got = frames(call.result())
        if len(got) < 2:
            next_one, missed, more = frames(self.disk.call(self.service, A["INPUT"], next_one, room=2048))
            got += more
        self.assertEqual(got, [b"\1\2\3\4" + bytes(range(59)), b"\1\2\3\4" + bytes(range(59, 100))])
        for index in range(70):
            self.evo.say(INPUT, bytes([index, 0, 0, 0]))
        time.sleep(0.1)
        next_one, missed, got = frames(self.disk.call(self.service, A["INPUT"], next_one, room=2048))
        self.assertEqual((missed, got), (6, [bytes([index, 0, 0, 0]) for index in range(6, 70)]))
        other = Client("other", host.SERVICE, "evo")                                    # ждёт и уходит: мест он не занимает
        Later(other.call, other.open("evo"), A["INPUT"], room=2048)
        time.sleep(0.1)
        other.stop()
        call = self.later(A["INPUT"], next_one, room=70)
        self.evo.say(INPUT, b"\7\0\0\0")
        self.assertEqual(frames(call.result())[2], [b"\7\0\0\0"])


if __name__ == "__main__":
    unittest.main()
