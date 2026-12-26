"""Связь с Evo: сеанс, приказы, потери и ошибки. Код — службы evo (канал и приказы) против настоящего OS.SPG.

Запуск — run.py; одна проверка: E:\\zx\\esp\\pio-venv\\Scripts\\python.exe -m unittest test_link.LinkTest.имя
"""
import random
import struct
import unittest

from bench import OK, PARAM, PULL_LOST, SECOND, SESSION, TIMEOUT, Services
from machine import NEMO_M, RS232, SD1, SMUC_M, EvoTest
from os_model import CELLS_GET, INFO, PORTS, SCREEN


class LinkTest(EvoTest):
    def test_session_begins_with_hello(self) -> None:
        e, f = self.machine(SD1)
        self.assertEqual((f.session, f.state()["boot"]), (1, SD1))
        self.assertIn("OS.SPG 0.4 connected, boot device 0", f.logs)
        f.run(3)
        self.assertEqual([c for c, _ in f.got].count(0x47), 1)
        self.assertGreaterEqual([c for c, _ in f.got].count(0x48), 2)
        self.assertEqual({p for c, p in f.sent if c == 0xC8}, {b"\0"})
        self.assertEqual(self.screen(e), [])

    def test_no_orders_without_a_session(self) -> None:
        e, f = self.machine(SD1, start=False)
        self.assertEqual(f.order(SCREEN, b"\0"), (SESSION, b""))
        self.assertEqual(f.read(SD1, 0, 1)[0], SESSION)
        self.assertEqual(f.sent, [])

    def test_orders_of_every_kind(self) -> None:
        e, f = self.machine(SD1, SMUC_M)
        for device in (SD1, SMUC_M):
            result, data = f.read(device, 100, 15)
            self.assertEqual(result, OK)
            self.assertEqual(data, b"".join(e.disk[device].read(100 + i) for i in range(15)))
        data = random.Random(1).randbytes(7 * 512)
        self.assertEqual(f.write(SMUC_M, 50, data, 0), OK)
        self.assertEqual(b"".join(e.disk[SMUC_M].data[50 + i] for i in range(7)), data)
        result, info = f.order(INFO, bytes([SMUC_M]))
        self.assertEqual((result, info), (OK, b"\2" + e.smuc.disks[0].identity))
        self.assertEqual(f.order(CELLS_GET, b"\xB2"), (OK, bytes([SD1])))
        self.assertEqual(f.order(SCREEN, b"\1")[0], OK)
        self.assertEqual(e.outs[0x00AF][-1], 4)
        self.assertEqual(f.order(SCREEN, b"\0")[0], OK)
        self.assertEqual(e.outs[0x00AF][-1], 0)
        self.assertEqual(f.read(RS232, 0, 1)[0], 0xD1)
        self.assertEqual(f.read(SD1, 0, 0)[0], PARAM)
        self.assertEqual(f.read(SD1, 0, 16)[0], PARAM)
        stats = f.stats()
        self.assertEqual((stats["repeats"], stats["timeouts"], stats["bad_sums"], stats["stale"]), (0, 0, 0, 0))

    def test_order_number_never_is_zero(self) -> None:
        e, f = self.machine(SD1)
        for _ in range(260):
            self.assertEqual(f.order(CELLS_GET, b"\xB2")[0], OK)
        numbers = [p[0] for c, p in f.sent if c == CELLS_GET]
        self.assertEqual(numbers, [i % 255 + 1 for i in range(260)])

    def test_lost_order_is_sent_again(self) -> None:
        e, f = self.machine(SD1)
        for call in (lambda: f.order(CELLS_GET, b"\xB2")[0], lambda: f.read(SD1, 5, 3)[0],
                     lambda: f.write(SD1, 5, b"\x11" * 1536, 0)):
            f.drop_next, before, at = 1, f.stats()["repeats"], e.now
            self.assertEqual(call(), OK)
            self.assertEqual(f.stats()["repeats"], before + 1)
            self.assertLess(e.now - at, 2.5 * SECOND)

    def test_lost_answer(self) -> None:
        """Пропал ответ: приказ повторён с тем же номером, OS.SPG не исполняет его второй раз."""
        e, f = self.machine(SD1)
        lost = []

        def mangle(command: int, payload: bytes):
            if command == 0x4C and not lost:
                lost.append(payload)
                return None
            return payload
        f.mangle = mangle
        e.outs.clear()
        self.assertEqual(f.order(PORTS, bytes([1, 0x34, 0x12, 0x56, 2, 0x1F, 0])), (OK, b"\xFF"))
        self.assertEqual(len(lost), 1)
        self.assertEqual(e.outs[0x34], [0x56])              # записан в порт один раз
        numbers = [p[0] for c, p in f.sent if c == PORTS]
        self.assertEqual(numbers, [numbers[0]] * 2)

    def test_lost_portion_of_read_and_of_write(self) -> None:
        e, f = self.machine(SD1)
        lost = []

        def lose(code):
            def mangle(command: int, payload: bytes):
                if command == code and len(lost) < 1:
                    lost.append(1)
                    return None
                return payload
            return mangle
        f.mangle = lose(0x4B)
        self.assertEqual(f.read(SD1, 40, 15), (OK, b"".join(e.disk[SD1].read(40 + i) for i in range(15))))
        lost.clear()
        f.mangle = None
        f.mangle_out = lose(0xC9)                       # ответ на PULL: OS.SPG скажет D4 — записи не было
        data = random.Random(2).randbytes(9 * 512)
        self.assertEqual(f.write(SD1, 40, data, 0), 0xD4)
        self.assertEqual(f.write(SD1, 40, data, 0), OK)
        self.assertEqual(b"".join(e.disk[SD1].data[40 + i] for i in range(9)), data)

    def test_agent_gone(self) -> None:
        """OS.SPG не отвечает совсем: приказ возвращается с ошибкой, а не висит вечно."""
        e, f = self.machine(SD1)
        f.mangle = lambda command, payload: None if command == 0x4C else payload
        at = e.now
        self.assertEqual(f.order(CELLS_GET, b"\xB2")[0], TIMEOUT)
        self.assertAlmostEqual((e.now - at) / SECOND, 7, delta=0.2)
        self.assertEqual(f.stats()["repeats"], 3)
        f.mangle = None
        self.assertEqual(f.order(CELLS_GET, b"\xB2"), (OK, bytes([SD1])))     # опоздавшие ответы не помешали

    def test_reset_of_evo_during_an_order(self) -> None:
        """Сброс Evo посреди приказа: он кончается сразу, а не через 45 секунд; сеанс — новый."""
        e, f = self.machine(SD1)
        f.mangle = lambda command, payload: None if command == 0x4B else payload     # порция не дошла…
        at, resets = e.now, []

        def reset() -> None:
            if not resets and e.now - at > SECOND // 2:
                resets.append(e.now)
                e.slave.select(False)
                e.rx.clear(), e.tx.clear()
                e.start_agent(self.code)                # …и в этот миг нажали сброс
        f.on_wait = reset
        self.assertEqual(f.read(SD1, 0, 15)[0], SESSION)
        self.assertLess(e.now - at, 2 * SECOND)
        self.assertEqual(f.session, 2)
        f.on_wait = f.mangle = None
        self.assertEqual(f.read(SD1, 0, 15)[0], OK)

    def test_long_writing_keeps_the_session(self) -> None:
        """Копирование на диск Evo: приказы записи идут секунды подряд, а раз в секунду OS.SPG спрашивает, жива ли ESP. Ответ на
        этот вопрос не должен пропасть за секторами, которых она в это время ждёт: три пропажи подряд — и OS.SPG здоровается заново,
        а запись обрывается. Так было на плате 27.12.2026: файл с карты SD на диск Nemo — «Диска нет на месте»."""
        e, f = self.machine(SD1, NEMO_M)
        data = random.Random(5).randbytes(15 * 512)
        end, sector = e.now + 25 * SECOND, 2000
        while e.now < end:                                  # как драйвер дисков: записал и перечитал; до исправления хватало 16 секунд
            self.assertEqual(f.write(NEMO_M, sector, data), OK)
            self.assertEqual(f.read(NEMO_M, sector, 15), (OK, data))
            sector += 15
        self.assertEqual(f.session, 1)
        self.assertEqual([c for c, _ in f.got].count(0x47), 1, "OS.SPG поздоровалась заново")
        self.assertGreaterEqual([c for c, _ in f.got].count(0x48), 10)   # и спрашивала она всё это время
        stats = f.stats()
        self.assertEqual((stats["repeats"], stats["timeouts"]), (0, 0))

    def test_esp_restarted(self) -> None:
        """Служба evo перезапустилась: на ALIVE отвечает «не знаю вас» — OS.SPG здоровается снова."""
        e, f = self.machine(SD1)
        g = Services(e, boot=0x33)
        e.connect(g)
        self.meet(e, g, 3)
        self.assertEqual(g.got[0][0], 0x48)
        self.assertEqual(g.order(CELLS_GET, b"\xB2"), (OK, bytes([SD1])))

    def test_other_protocol_is_refused(self) -> None:
        e, f = self.machine(SD1, start=False)
        f.mangle = lambda command, payload: b"\x02" + payload[1:] if command == 0x47 else payload
        f.run(2)
        self.assertEqual(f.session, 0)
        self.assertIn("OS.SPG uses protocol 2, this side 1: refused", f.logs)
        self.assertIn((0xC7, b"\1"), f.sent)

    def test_stale_and_broken_frames(self) -> None:
        """Чужой номер, неверная длина, лишний ответ — не принимаются и не портят память."""
        e, f = self.machine(SD1)
        for command, payload in ((0x4C, b""), (0x4C, b"\1"), (0x4C, b"\1\0"), (0x4B, b""), (0x4B, b"\1" * 519),
                                 (0x49, b""), (0x49, b"\2\0\0\1"), (0x4A, b""), (0x4A, b"\0\0\0"), (0x47, b""), ):
            f.deliver(command, payload)
        self.assertEqual(f.stats()["stale"], 7)
        self.assertEqual(f.session, 0)                   # пустой HELLO — не наш OS.SPG
        f.deliver(0x40, b"")                                        # не кадр OS.SPG: пропущен

    def test_answer_to_another_order(self) -> None:
        """Приказ ждёт, а приходят опоздавшие ответы на прежний — с чужим номером или сектором."""
        e, f = self.machine(SD1)
        f.order(CELLS_GET, b"\xB2")

        def late(command: int, payload: bytes):
            f.mangle = None
            number = payload[0]
            f.dll.bench_deliver(0x4C, bytes([number - 1, 0, 0x55]), 3)
            f.dll.bench_deliver(0x4B, bytes([number - 1]) + bytes(4 + 514), 519)
            f.dll.bench_deliver(0x4B, bytes([number, 1, 0, 0, 0]) + bytes(514), 519)
            return payload
        f.mangle = late
        self.assertEqual(f.order(CELLS_GET, b"\xB2"), (OK, bytes([SD1])))
        f.mangle = late
        self.assertEqual(f.read(SD1, 0, 1), (OK, e.disk[SD1].read(0)))
        self.assertEqual(f.stats()["stale"], 6)


class SlowDiskTest(EvoTest):
    """Диск раскручивается: 3 секунды ждёт OS.SPG, 20 — служба, а диск, который не ответит, — не вечно."""

    def slow(self, seconds: float):
        e, f = self.machine(NEMO_M)
        disk = e.nemo.disks[0]
        ready, status = e.now + int(seconds * SECOND), disk.status
        disk.status = lambda: status() if e.time() >= ready else 0x89
        return e, f, ready

    def test_disk_of_three_seconds(self) -> None:
        e, f, ready = self.slow(3)
        result, data = f.read(NEMO_M, 3, 2)
        self.assertEqual((result, data), (OK, e.disk[NEMO_M].read(3) + e.disk[NEMO_M].read(4)))
        self.assertGreater(e.now, ready)

    def test_disk_of_twenty_seconds(self) -> None:
        e, f, ready = self.slow(20)
        self.assertEqual(f.call("disk_open", NEMO_M), OK)
        self.assertGreater(e.now, ready)

    def test_disk_that_never_answers(self) -> None:
        e, f, _ = self.slow(1000)
        self.assertEqual(f.call("disk_open", NEMO_M), 0xF1)
        self.assertAlmostEqual(e.now / SECOND, 32, delta=3)
        at = e.now
        self.assertEqual(f.call("disk_open", NEMO_M), 0xF1)
        self.assertLess(e.now - at, 15 * SECOND)


class ChannelTest(EvoTest):
    """Канал на плохом проводе: байты портятся, концы блоков теряются, ESP отвечает не сразу."""

    def work(self, e, f, seconds: float) -> tuple[int, int]:
        """Диск читают и пишут; что вернулось без ошибки — верно. Возвращает (удач, неудач)."""
        rng, good, bad = random.Random(5), 0, 0
        blocks, end = e.disk[SD1], e.now + int(seconds * SECOND)
        while e.now < end:
            sector, count = rng.randrange(1000), rng.randint(1, 15)
            if rng.random() < 0.5:
                result, data = f.read(SD1, sector, count)
                if result == OK:
                    self.assertEqual(data, b"".join(blocks.read(sector + i) for i in range(count)))
            else:
                data = rng.randbytes(count * 512)
                result = f.write(SD1, sector, data)
                # На проводе портится и то, что идёт к Evo. Блоки DMA она проверяет обратной посылкой, прочее — суммами.
                if result == OK:
                    self.assertEqual(b"".join(blocks.data[sector + i] for i in range(count)), data)
            good, bad = good + (result == OK), bad + (result != OK)
        return good, bad

    def test_clean_wire(self) -> None:
        e, f = self.machine(SD1)
        good, bad = self.work(e, f, 3)
        s = f.channel()
        self.assertEqual((bad, s["bad"], s["bad_blocks"], s["gave_up"], s["bad_portions"], s["lost_ends"], s["lost_frames"]), (0,) * 7)
        self.assertGreater(min(good // 10, s["blocks"], s["portions"]), 5)
        self.assertEqual(f.stats()["bad_sums"], 0)

    def test_slow_answers(self) -> None:
        e, f = self.machine(SD1)
        for latency in (0, 0.0003, 0.002):
            f.latency = latency
            good, bad = self.work(e, f, 1)
            self.assertEqual(bad, 0)
            self.assertGreater(good, 10)

    def test_noisy_wire(self) -> None:
        e, f = self.machine(SD1)
        f.wire.noise = 2e-5
        good, bad = self.work(e, f, 12)
        f.wire.noise = 0
        self.assertGreater(f.wire.errors, 20)
        self.assertGreater(good, 5 * bad)
        s = f.channel()
        self.assertGreater(s["bad"] + s["repeats"] + s["bad_blocks"] + f.stats()["bad_sums"], 5)
        self.assertEqual(self.work(e, f, 2)[1], 0)          # провод исправился — работа без ошибок

    def test_lost_ends_of_blocks(self) -> None:
        """Знак «блок передан» потерялся: приём остаётся открытым, и его закрывает сама служба."""
        e, f = self.machine(SD1)
        f.wire.lose_done = 0.05
        good, bad = self.work(e, f, 12)
        f.wire.lose_done = 0
        self.assertGreater(f.wire.errors, 3)
        self.assertGreater(good, 3 * bad)
        self.assertGreater(f.channel()["lost_ends"], 0)
        self.assertEqual(self.work(e, f, 2)[1], 0)

    def test_each_end_lost(self) -> None:
        """Пропал конец чтения, конец возврата или оба: блок уходит со второго раза, приказ повторять незачем."""
        e, f = self.machine(SD1)
        data = random.Random(2).randbytes(15 * 512)
        for lost, again in (([0x08], 0), ([0x07], 1), ([0x07, 0x08], 1)):
            before = f.channel()
            f.wire.lose_next = lost[:]
            self.assertEqual(f.write(SD1, 100, data), OK)
            s = {k: v - before[k] for k, v in f.channel().items()}
            self.assertEqual((f.wire.lose_next, s["lost_ends"], s["bad_blocks"], s["gave_up"], f.stats()["repeats"]), ([], 1, again, 0, 0))
            self.assertEqual(f.read(SD1, 100, 15), (OK, data))

    def test_lost_answers(self) -> None:
        """Ответ канала испорчен: Evo повторяет запрос, а данные запроса служба второй раз не принимает."""
        e, f = self.machine(SD1)
        for _ in range(12):
            before = len(f.got)
            f.wire.spoil_answers = 1
            self.assertEqual(f.order(CELLS_GET, b"\xB2"), (OK, bytes([SD1])))
            self.assertEqual([code for code, _ in f.got[before:]].count(0x4C), 1)
        self.assertGreater(f.channel()["repeats"], 10)
        self.assertEqual(f.stats()["repeats"], 0)

    def test_wire_without_dma(self) -> None:
        """Блоки через DMA всегда портятся: после трёх неудач всё идёт обычными ответами."""
        e, f = self.machine(SD1)
        send = f.wire.send
        f.wire.send = lambda block: send(bytes([block[0] ^ 1]) + block[1:])
        data = random.Random(1).randbytes(15 * 512)
        self.assertEqual(f.write(SD1, 100, data), OK)
        self.assertEqual(b"".join(e.disk[SD1].data[100 + i] for i in range(15)), data)
        s = f.channel()
        self.assertEqual((s["blocks"], s["bad_blocks"], s["gave_up"]), (1, 3, 1))

    def test_two_frames_at_once(self) -> None:
        """Приказ уходит, пока Evo ждёт ответа на ALIVE: кадры стоят в очереди и не перемешиваются."""
        e, f = self.machine(SD1)
        for _ in range(30):
            f.deliver(0x48, b"")                            # лишний ALIVE — лишний ответ впереди приказа
            self.assertEqual(f.order(CELLS_GET, b"\xB2"), (OK, bytes([SD1])))


if __name__ == "__main__":
    unittest.main()
