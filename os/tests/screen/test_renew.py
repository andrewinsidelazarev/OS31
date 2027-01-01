"""Новое ядро ОС для Tang: служба экрана записывает его во flash платы Tang и запускает.

Служба настоящая, Tang с её flash — заменитель (nor.py), строгий там, где строга микросхема. Мимо слота 4 он писать не даёт.
"""
import random
import struct
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "terminal"), str(HERE)]

import host                                                                             # noqa: E402
import test_screen                                                                      # noqa: E402
from host import ABI, OsError                                                           # noqa: E402
from nor import BLOCK, PAGE, ROOM, make_core, samples                                                   # noqa: E402
from tang import OS_CORE, TS                                                            # noqa: E402
from test_screen import PROMPT                                                          # noqa: E402

Screen = test_screen.ScreenTest

S = {name[12:]: value for name, value in ABI.items() if name.startswith("SCREEN_CORE_")}
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}
OLD, NEW, BROKEN = make_core(1, 70_000), make_core(2, 80_001), make_core(3, 75_000)      # каждое — в двух блоках flash


class RenewTest(unittest.TestCase):
    start, wait, tearDown, parts = Screen.start, Screen.wait, Screen.tearDown, []

    def begin(self, slot4: bytes = OLD, boots=lambda slot: not slot.startswith(BROKEN[:2000]), ready: bool = True, **more) -> None:
        self.start(slot4=slot4, boots=boots, **more)
        self.client = host.Client("update", host.SERVICE, "screen.core")
        self.parts.append(self.client)
        self.screen = self.client.open("screen")
        if ready:
            self.wait(PROMPT, timeout=20)

    def send(self, image: bytes, piece: int = 32768) -> list:
        for at in range(0, len(image), piece):
            self.client.call(self.screen, ABI["SCREEN_CORE"], at, 0, data=image[at:at + piece])
        return self.client.call(self.screen, ABI["SCREEN_CORE"], len(image), 1, timeout=120000)[0]

    def refused(self, *args, **more) -> OsError:
        with self.assertRaises(OsError) as caught:
            self.send(*args, **more)
        return caught.exception

    def holds(self, image: bytes) -> None:
        """В слоте ровно это ядро. Что от прежнего, более длинного, осталось дальше, не важно."""
        self.assertEqual(bytes(self.tang.flash.data[:len(image)]), image)

    def samples(self) -> list[int]:
        return list(struct.unpack("<32I", self.client.call(self.screen, ABI["SCREEN_SLOT"], room=128)[1]))

    def test_samples(self) -> None:
        """Образцы слота — того, что в нём сейчас: и при запуске, и после новой записи, и после возврата прежнего ядра."""
        self.begin()
        self.assertEqual(self.samples(), samples(OLD))
        self.assertNotEqual(samples(OLD), samples(NEW))
        self.send(NEW)
        self.assertEqual(self.samples(), samples(bytes(self.tang.flash.data)))
        self.assertEqual(self.samples()[:2], samples(NEW)[:2])
        self.refused(BROKEN)
        self.wait(PROMPT, timeout=20)
        self.assertEqual(self.samples()[:2], samples(NEW)[:2])

    def test_samples_when_tang_is_silent(self) -> None:
        self.begin(slot4=OLD, ready=False, core=OS_CORE)                                # в TS-Config её не застали: что в слоте, не знаем
        self.wait(PROMPT, timeout=20)
        with self.assertRaises(OsError) as caught:
            self.samples()
        self.assertEqual(caught.exception.status, E["NOT_FOUND"])

    def test_new_core(self) -> None:
        self.begin()
        self.assertEqual(self.send(NEW)[0], 0)
        self.holds(NEW)
        self.wait(PROMPT)                                                               # экран вернулся, и консоль на нём
        self.assertEqual((self.tang.core, self.tang.booted, self.tang.monitor), (OS_CORE, 2, True))
        done = self.tang.flash.programmed
        self.assertLess(done, len(NEW) // PAGE - 10)                                    # страницы из одних единиц не писали
        self.assertEqual(self.send(NEW)[0], 0)                                          # то же самое второй раз не пишем
        self.assertEqual((self.tang.flash.programmed, self.tang.flash.erased), (done, 2))
        self.wait(PROMPT)

    def test_evo_shows_the_progress(self) -> None:
        self.begin()
        thread = threading.Thread(target=self.send, args=(NEW,))
        thread.start()
        self.evo.wait(lambda rows: any(row.startswith("writing the OS core to Tang: ") for row in rows), timeout=20)
        thread.join()

    def test_core_that_does_not_work(self) -> None:
        self.begin()
        why = self.refused(BROKEN)
        self.assertEqual((why.status, why.ret[0]), (E["IO"], S["RETURNED"]))
        self.holds(OLD)
        self.wait(PROMPT, timeout=20)
        self.assertEqual((self.tang.core, self.tang.booted), (OS_CORE, 3))

    def test_empty_slot(self) -> None:
        self.begin(slot4=b"", ready=False)
        self.evo.wait("the OS screen is not started: no OS core in slot 4; to write it: update core", timeout=20)
        why = self.refused(BROKEN)                                                      # возвращать нечего
        self.assertEqual((why.status, why.ret[0]), (E["IO"], S["SILENT"]))
        self.assertEqual(self.send(NEW)[0], 0)
        self.holds(NEW)
        self.wait(PROMPT)

    def test_worn_out_flash(self) -> None:
        self.begin()
        place = next(i for i in range(20000, 30000) if OLD[i] == 0xFF and NEW[i] != 0xFF)
        self.tang.flash.bad.add(place)
        why = self.refused(NEW)
        self.assertEqual((why.status, why.ret[0]), (E["IO"], S["FLASH"]))
        self.holds(OLD)
        self.wait(PROMPT, timeout=20)

    def power_fails(self, new: bytes, cut) -> None:
        """Питание пропало посреди записи: слот выглядит пустым или в нём целое ядро — третьего не бывает."""
        pages = [new[at:at + PAGE] for at in range(0, len(new), PAGE)]
        whole = len(range(0, len(new), BLOCK)) + sum(page != b"\xff" * len(page) for page in pages)
        old, boots = make_core(8, len(new) - 3000), lambda slot: slot.startswith((old, new))
        left = cut(whole)
        self.begin(slot4=old, boots=boots)
        self.tang.flash.left = left
        fate = []

        def send() -> None:
            try:
                fate.append(self.send(new)[0])
            except OsError as why:
                fate.append(why.status)
        thread = threading.Thread(target=send)
        thread.start()
        end = time.monotonic() + 30
        while self.tang.flash.left > 0 and time.monotonic() < end:
            time.sleep(0.01)
        time.sleep(0.05)
        slot = bytes(self.tang.flash.data)                                      # таким его застанет следующее включение
        self.assertTrue(slot.startswith(old if left == 0 else new if left == whole else b"\xff" * PAGE))
        self.tang.flash.left = None
        thread.join()
        self.assertEqual(len(fate), 1)
        self.tearDown()
        self.begin(slot4=slot, boots=boots, ready=False)
        self.assertEqual(self.send(new)[0], 0)
        self.wait(PROMPT, timeout=20)
        self.holds(new)

    def test_power_fails_before_it_starts(self) -> None:
        self.power_fails(make_core(6, 12_000), lambda whole: 0)

    def test_power_fails_after_the_first_erase(self) -> None:
        self.power_fails(make_core(6, 12_000), lambda whole: 1)

    def test_power_fails_on_the_first_page(self) -> None:
        self.power_fails(make_core(6, 12_000), lambda whole: 2)

    def test_power_fails_in_the_middle(self) -> None:
        self.power_fails(make_core(6, 12_000), lambda whole: 20)

    def test_power_fails_near_the_end(self) -> None:
        self.power_fails(make_core(6, 12_000), lambda whole: whole - 2)

    def test_power_fails_before_the_last_page(self) -> None:
        self.power_fails(make_core(6, 12_000), lambda whole: whole - 1)

    def test_power_fails_when_it_is_written(self) -> None:
        self.power_fails(make_core(6, 12_000), lambda whole: whole)

    def test_power_fails_in_the_second_block(self) -> None:
        self.power_fails(make_core(6, 70_000), lambda whole: whole - 10)

    def test_errors_on_the_line(self) -> None:
        random.seed(5)
        self.begin()
        self.tang.noise = self.tang.write_noise = 0.0005
        try:
            self.send(NEW)
            self.holds(NEW)
        except OsError as why:                                                          # не вышло — значит, на месте прежнее
            self.assertEqual(why.status, E["IO"])
            self.tang.noise = self.tang.write_noise = 0
            self.holds(OLD)
        self.tang.noise = self.tang.write_noise = 0
        self.wait(PROMPT, timeout=20)

    def test_wrong_files(self) -> None:
        self.begin()
        before = self.tang.booted
        for image in (b"x" * 200000, NEW[:-40], make_core(4, personality=0x01), make_core(4, back=0x100000), b"\xff" * 5000):
            self.assertEqual(self.refused(image).status, E["BAD_VALUE"])
        self.assertEqual(self.refused(make_core(5, ROOM + 1)).status, E["TOO_BIG"])
        call = lambda place, last, data=b"": self.client.call(self.screen, ABI["SCREEN_CORE"], place, last, data=data)      # noqa: E731
        call(0, 0, NEW[:1000])
        with self.assertRaises(OsError) as caught:
            call(2000, 0, NEW[2000:3000])                                               # кусок пропал
        self.assertEqual(caught.exception.status, E["BAD_VALUE"])
        stranger = host.Client("music", host.SERVICE)
        self.parts.append(stranger)
        with self.assertRaises(OsError) as caught:
            stranger.call(stranger.open("screen"), ABI["SCREEN_CORE"], 0, 0, data=NEW[:1000])
        self.assertEqual(caught.exception.status, E["DENIED"])
        self.assertEqual((self.tang.booted, self.tang.flash.erased), (before, 0))       # экран всё это время работал
        self.wait(PROMPT)

    def test_two_at_once(self) -> None:
        self.begin()
        thread = threading.Thread(target=self.send, args=(NEW,))
        thread.start()
        end = time.monotonic() + 20
        while not self.tang.flash.erased and time.monotonic() < end:
            time.sleep(0.01)
        other = host.Client("other", host.SERVICE, "screen.core")
        self.parts.append(other)
        with self.assertRaises(OsError) as caught:
            other.call(other.open("screen"), ABI["SCREEN_CORE"], 0, 0, data=OLD[:1000])
        self.assertEqual(caught.exception.status, E["BUSY"])
        thread.join()
        self.holds(NEW)

    def without_the_os(self, image: bytes, stays: bytes) -> None:
        """На Evo не ОС: ядро пишем, а пробуем, когда она выйдет на связь."""
        self.begin()
        self.evo.reset(0)
        time.sleep(1.5)
        self.assertEqual(self.tang.core, TS)
        self.assertEqual(self.send(image)[0], S["UNTRIED"])
        self.holds(image)
        self.assertEqual(self.samples()[:2], samples(image)[:2])
        self.assertEqual((self.tang.core, self.tang.booted), (TS, 1))                   # Tang не забирали
        self.evo.reset(2)
        self.wait(PROMPT, timeout=30)
        self.holds(stays)

    def test_evo_runs_something_else(self) -> None:
        self.without_the_os(NEW, NEW)

    def test_broken_core_while_evo_runs_something_else(self) -> None:
        self.without_the_os(BROKEN, OLD)

    def test_another_core_is_running(self) -> None:
        self.begin(core=0x02, ready=False)
        self.evo.wait(PROMPT, timeout=25)
        self.assertEqual(self.refused(NEW).status, E["ABSENT"])
        self.assertEqual(self.tang.flash.erased, 0)


if __name__ == "__main__":
    unittest.main()
