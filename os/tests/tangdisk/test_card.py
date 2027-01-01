"""Карта microSD Tang: служба tangdisk против строгой модели моста и карты.

Мостов два: старый передаёт по блоку за просьбу, новый ведёт серию сам и умеет двойную скорость. Одни и те же проверки проходят оба."""
import random

from cardbench import ABI, SECTORS, CardTest, Files, Module, host


def noise(seed: int, count: int) -> bytes:
    return random.Random(seed).randbytes(count * 512)


class PlainTest(CardTest):
    def test_information(self) -> None:
        self.start()
        (size, blocks, step, flags), name = self.about
        self.assertEqual((size, blocks, step, name, self.files.name), (512, SECTORS, 512, "PHSD16G", "tang"))
        self.assertEqual((flags & 0xFFFF, flags >> 16), (ABI["BLOCK_FLAG_REMOVABLE"], 1))
        self.assertEqual(self.card["divider"], 0 if self.core else 1)                   # 60,75 МГц: на 2 или на 4 — самая большая скорость
        self.wait(lambda: self.said("microSD in Tang: \"PHSD16G\", 8 MB"))

    def test_read_and_write(self) -> None:
        self.start()
        self.card.load(noise(1, 300), 1000)
        self.assertEqual(self.files.read(1000, 300), self.card.blocks(1000, 300))
        self.assertEqual(self.files.read(1003), self.card.blocks(1003, 1))
        self.assertEqual(self.files.read(1000, offset=700, size=1000), self.card.blocks(1000, 4)[700:1700])
        self.files.write(5000, noise(2, 200))
        self.files.write(77, noise(3, 1))
        self.files.sync()
        self.assertEqual((self.card.blocks(5000, 200), self.card.blocks(77, 1)), (noise(2, 200), noise(3, 1)))
        self.assertEqual(self.card.written(), [*range(5000, 5200), 77])
        self.assertEqual((self.card["cmd25"], self.card["cmd24"]), (1, 1))              # подряд — серией, один — отдельно
        self.clean()

    def test_the_end_of_the_card(self) -> None:
        self.start()
        self.card.load(noise(4, 8), SECTORS - 8)
        for _ in range(2):
            self.assertEqual(self.files.read(SECTORS - 8, 8), noise(4, 8))
        self.refused("BAD_VALUE", self.files.read, SECTORS - 1, 2)
        self.refused("BAD_VALUE", self.files.write, SECTORS, bytes(512))
        self.refused("BAD_VALUE", self.files.write, 5, bytes(100))
        self.refused("BAD_VALUE", self.files.read, 0xFFFFFFFF, 2)
        self.assertEqual((self.card["past_end"], self.card.written()), (0, []))
        self.clean()

    def test_old_card(self) -> None:
        self.start(sdhc=False)
        self.assertEqual(self.about[0][1], SECTORS)
        self.files.write(9000, noise(5, 40))
        self.files.sync()
        self.assertEqual(self.files.read(9000, 40), noise(5, 40))
        self.assertEqual(self.card.blocks(9000, 40), noise(5, 40))
        self.clean()

    def test_one_series_for_a_long_file(self) -> None:
        self.start()
        self.card.load(noise(6, 1024), 2000)
        got = b"".join(self.files.read(2000 + at, 64) for at in range(0, 1024, 64))
        self.assertEqual(got, noise(6, 1024))
        self.assertLessEqual(self.card["cmd18"], 2)                                     # первая — на пробу, вторая — до конца файла
        for at in range(0, 1024, 64):
            self.files.write(2000 + at, noise(7, 1024)[at * 512:(at + 64) * 512])
        self.assertEqual(self.card["cmd25"], 1)
        self.wait(self.card.dll.model_quiet)                                            # без дела серия закрывается сама
        self.assertEqual(self.card.blocks(2000, 1024), noise(7, 1024))
        self.clean()

    def test_card_that_is_slow_to_start(self) -> None:
        self.start(acmd41=50)
        self.assertEqual(self.files.read(0), bytes(512))

    def test_speed_the_card_can_hold(self) -> None:
        self.start(bad_registers=1, slow_enough=3)
        self.assertEqual(self.card["divider"], 3)                                       # на полной скорости паспорт не прочёлся
        self.files.write(10, noise(8, 20))
        self.assertEqual(self.files.read(10, 20), noise(8, 20))

    def test_card_without_checksums(self) -> None:
        self.start(no_crc=1)
        self.files.write(10, noise(9, 20))
        self.files.sync()
        self.assertEqual(self.card.blocks(10, 20), noise(9, 20))


class SwapTest(CardTest):
    def test_no_card_and_then_a_card(self) -> None:
        self.start(ready=False, present=0)
        self.wait(lambda: self.said("microSD in Tang: no card in the slot"))
        self.assertEqual(self.files.attached, 0)
        self.card["present"] = 1
        self.wait(lambda: self.files.port)
        self.assertEqual(self.said("no card"), 1)

    def test_card_is_pulled_out(self) -> None:
        self.start()
        self.card["present"] = 0
        self.refused("NO_MEDIA", self.files.read, 1)
        self.wait(lambda: self.files.detached)
        self.card.dll.model_reboot()
        self.card["present"] = 1
        self.wait(lambda: self.files.port)
        (_, _, _, flags), _ = self.files.info()
        self.assertEqual(flags >> 16, 2)
        self.clean()

    def test_idle_card_is_missed(self) -> None:
        self.start()
        self.card["present"] = 0
        self.wait(lambda: self.files.detached)

    def test_another_card(self) -> None:
        self.start()
        self.files.write(100, noise(10, 64))                                            # серия ещё открыта
        self.card.dll.model_reboot()
        self.card["serial"] = 0x99999999
        before = self.card.written()
        self.refused("IO", self.files.write, 164, noise(11, 64))                        # серия оборвалась: принятое могло и пропасть
        self.refused("NO_MEDIA", self.files.write, 164, noise(11, 64))
        self.assertEqual(self.card.written(), before)                                   # в чужую карту не записано ничего
        self.wait(lambda: self.files.port and self.files.attached == 2)
        self.refused("NO_MEDIA", self.files.write, 164, noise(11, 64))                  # не спросили, что за карта, — не пишем
        self.files.info()
        self.files.write(164, noise(11, 64))
        self.clean()

    def test_nameless_card(self) -> None:
        """Паспорт карты не прочитался. После обрыва связи не доказать, что в гнезде она же: начатое на ней не продолжают."""
        self.start(no_name=1)
        self.files.write(100, noise(10, 64))
        self.card.dll.model_reboot()
        self.card["serial"] = 0x99999999
        self.card["no_name"] = 0
        before = self.card.written()
        self.refused("IO", self.files.write, 164, noise(11, 64))
        self.refused("NO_MEDIA", self.files.write, 164, noise(11, 64))
        self.assertEqual(self.card.written(), before)
        self.wait(lambda: self.files.port and self.files.attached == 2)

    def test_another_core(self) -> None:
        self.start()
        self.files.write(100, noise(12, 64))
        self.card["core"] = 0
        self.refused("NO_MEDIA", self.files.read, 1)
        self.wait(lambda: self.files.detached)
        self.card.dll.model_reload()
        self.card["core"] = 1
        self.wait(lambda: self.files.port)
        self.files.info()
        self.files.write(300, noise(13, 10))
        self.files.sync()
        self.assertEqual((self.card.blocks(100, 64), self.card.blocks(300, 10)), (noise(12, 64), noise(13, 10)))
        self.assertEqual(self.card.written(), [*range(100, 164), *range(300, 310)])     # от оборванной серии ничего лишнего
        self.clean()

    def test_line_is_not_ready(self) -> None:
        self.start()
        self.line.ready = False
        self.refused("NO_MEDIA", self.files.read, 1)
        self.wait(lambda: self.files.detached)
        self.line.ready = True
        self.wait(lambda: self.files.port)

    def test_files_starts_again(self) -> None:
        self.start()
        self.files.stop(restart=True)
        self.files = Files()
        self.wait(lambda: self.files.port)
        self.files.info()
        self.assertEqual(self.files.read(3), bytes(512))

    def test_starts_again_in_the_middle(self) -> None:
        """Карта питается от Tang и помнит, на чём её бросили."""
        for writing in (True, False):
            self.start()
            if writing:
                self.files.write(100, noise(14, 64))
            else:
                self.files.read(100, 64)
                self.files.read(164, 64)
            self.assertFalse(self.card.dll.model_quiet())
            self.disk.stop(restart=True)
            self.files.port = 0
            self.disk = Module("tangdisk")
            self.wait(lambda: self.files.port)
            self.files.info()
            self.files.write(500, noise(15, 3))
            self.files.sync()
            self.assertEqual(self.card.blocks(500, 3), noise(15, 3))
            self.assertEqual(self.card.written(), [*(range(100, 164) if writing else ()), 500, 501, 502])
            self.clean()


class FaultTest(CardTest):
    def test_card_that_thinks_long(self) -> None:
        """Карта перекладывает свою flash секундами. Бросить её посреди серии — испортить том."""
        for settings in ({"long_at": 40}, {"long_stop": 1}, {"long_at": 65}, {"long_at": 40, "gap": 1}):
            with self.subTest(**settings):
                self.start(long_ns=2_000_000_000, **settings)
                self.files.write(100, noise(16, 64))
                self.files.sync()
                self.files.write(30, noise(17, 1))
                self.files.sync()
                self.assertEqual((self.card.blocks(100, 64), self.card.blocks(30, 1)), (noise(16, 64), noise(17, 1)))
                self.assertGreater(self.card.dll.model_time_us(), 2_000_000)
                self.clean()

    def test_card_that_never_ends(self) -> None:
        self.start(dead_at=40)
        self.refused("IO", self.files.write, 100, noise(18, 64))
        self.assertEqual(self.card["talked_busy"], 0)
        self.card.dll.model_reboot()                                                    # питание пропало и вернулось
        self.wait(lambda: self.files.port)
        self.files.info()
        self.files.write(100, noise(18, 64))
        self.files.sync()
        self.assertEqual(self.card.blocks(100, 64), noise(18, 64))
        self.assertEqual(set(self.card.written()), set(range(100, 164)))

    def test_card_could_not_write(self) -> None:
        self.start(wear_fault=5)
        self.files.write(100, noise(19, 64))
        self.refused("IO", self.files.sync)                                             # молчать об этом нельзя
        self.files.sync()
        self.card["wear_fault"] = 5
        self.files.write(100, noise(19, 64))
        self.wait(self.card.dll.model_quiet)                                            # серия закрылась сама, сказать было некому
        self.files.read(1)
        self.refused("IO", self.files.sync)
        self.card["wear_fault"] = 5
        self.files.write(100, noise(19, 64))
        self.wait(self.card.dll.model_quiet)
        self.card.dll.model_reboot()                                                    # а тут карта ещё и моргнула: включили заново, но долг за ней
        self.files.read(1)
        self.refused("IO", self.files.sync)

    def test_damaged_block(self) -> None:
        self.start(corrupt_block=1010, corrupt_times=2)
        self.card.load(noise(20, 64), 1000)
        self.assertEqual(self.files.read(1000, 64), noise(20, 64))
        self.card["corrupt_times"] = 1000
        self.refused("IO", self.files.read, 1000, 64)
        self.assertEqual(self.files.read(1011, 53), noise(20, 64)[11 * 512:])
        self.clean()

    def steps(self, fault: str, count: int, more: dict | None = None) -> None:
        """Одна помеха на каждом шаге работы: прочитать, записать серией, записать один блок, прочитать снова."""
        self.start(**(more or {}))
        shadow = bytearray(noise(21, 200))
        self.card.load(shadow, 400)
        failures, reasons = 0, []
        for step in range(count):
            data = noise(100 + step, 5)
            self.card[fault] = step
            for at, part in ((step % 90, data), (150 + step % 40, data[:512])):
                for attempt in range(4):
                    try:
                        got = self.files.read(400 + at, 5)
                        for k in range(0, 5 * 512, 512):                                # после отказа блок бывает и прежним, и новым
                            self.assertIn(got[k:k + 512], (shadow[at * 512 + k:at * 512 + k + 512], part[k:k + 512] if attempt else None))
                        self.files.write(400 + at, part)
                        self.files.sync()
                        break
                    except host.OsError as error:                                       # отказ честный — программа повторит
                        self.assertIn(error.status, (ABI["OS_E_IO"], ABI["OS_E_NO_MEDIA"]))
                        self.assertLess(attempt, 3)
                        failures += 1
                        reasons.append((step, str(error)))
                        self.wait(lambda: self.files.port)
                        self.files.info()
                shadow[at * 512:at * 512 + len(part)] = part
            self.card[fault] = -1
            self.assertEqual(self.card.blocks(400, 200), shadow, (fault, step))
        self.assertLessEqual(set(self.card.written()), set(range(400, 600)))
        self.assertEqual((self.card["bad_taken"], self.card["talked_busy"], self.card["strange"]), (0, 0, 0))
        self.assertLess(failures, count // 4, (reasons, self.said("") and self.journal))  # помеху должна исправлять сама служба

    def test_lost_order(self) -> None:
        self.steps("lose_order", 80)

    def test_lost_data(self) -> None:
        self.steps("lose_data", 60)

    def test_refused_exchange(self) -> None:
        self.steps("refuse_link", 160)

    def test_bridge_is_faster_than_we_look(self) -> None:
        self.steps("hurry", 60)

    def test_garbled_command(self) -> None:
        self.steps("garble_command", 20)

    def test_garbled_command_strict_card(self) -> None:
        self.steps("garble_command", 20, {"stop_by_command": 1})

    def test_garbled_block(self) -> None:
        self.steps("garble_block", 20)

    def test_garbled_block_strict_card(self) -> None:
        self.steps("garble_block", 20, {"stop_by_command": 1, "gap": 1})

    def test_damaged_answer(self) -> None:
        self.steps("corrupt_after", 30)

    def random_work(self, seed: int) -> None:
        """Чтения и записи вразброс, а линия портит каждое двухсотое чтение — в полсотни раз чаще, чем на плате."""
        self.start(noise_after=50, noise_every=200)
        chance = random.Random(seed)
        shadow = bytearray(noise(seed, 600))
        self.card.load(shadow, 1000)
        place = 0
        for _ in range(250):
            count = chance.choice((1, 1, 2, 7, 64, 100))
            place = place if chance.random() < 0.5 and place + count <= 600 else chance.randrange(600 - count)
            if chance.random() < 0.5:
                data = chance.randbytes(count * 512)
                self.files.write(1000 + place, data)
                shadow[place * 512:(place + count) * 512] = data
            else:
                self.assertEqual(self.files.read(1000 + place, count), shadow[place * 512:(place + count) * 512])
            if chance.random() < 0.1:
                self.files.sync()
            place += count
        self.files.sync()
        self.assertEqual(self.card.blocks(1000, 600), shadow)
        self.assertLessEqual(set(self.card.written()), set(range(1000, 1600)))
        self.assertEqual(self.files.detached, 0)
        self.clean()

    def test_random_work_1(self) -> None:
        self.random_work(1)

    def test_random_work_2(self) -> None:
        self.random_work(2)

    def test_random_work_3(self) -> None:
        self.random_work(3)


class RingPlainTest(PlainTest):
    core = {"rings": 1}


class RingSwapTest(SwapTest):
    core = {"rings": 1}


class RingFaultTest(FaultTest):
    core = {"rings": 1}


class QuickTest(CardTest):
    """Двойная скорость: когда включается, когда нет и как с неё уходят."""
    core = {"rings": 1}

    def work(self) -> None:
        self.card.load(noise(30, 300), 1000)
        self.assertEqual(self.files.read(1000, 300), noise(30, 300))
        self.files.write(3000, noise(31, 100))
        self.files.sync()
        self.assertEqual(self.card.blocks(3000, 100), noise(31, 100))
        self.clean()

    def test_the_middle_of_the_good_moments(self) -> None:
        for eye, probe in ((0b0110, 1), (0b1110, 2), (0b1100, 2), (0b0011, 0), (0b1111, 1), (0b1011, 0)):
            with self.subTest(eye=eye):
                self.start(eye=eye)
                self.assertEqual((self.card["divider"], self.card["probe"]), (0, probe))
                self.wait(lambda: self.said("8 MB, 30 MHz"))
                self.work()

    def test_card_that_answers_from_the_rising_edge(self) -> None:
        """Так по стандарту на двойной скорости. Рано сменила бит — верно читается только нулевой миг, а сосед его виден по сдвинутым данным."""
        for eye, following in ((0b0001, 0b1110), (0b0001, 0b1100), (0b0001, 0b1000), (0b0011, 0b1100), (0b0011, 0b1000)):
            with self.subTest(eye=eye, following=following):
                self.start(eye=eye, next=following)
                self.assertEqual((self.card["divider"], self.card["probe"]), (0, 0))
                self.wait(lambda: self.said("8 MB, 30 MHz"))
                self.work()
        for eye, following in ((0b0001, 0b0110), (0, 0b1111), (0, 0b1100)):              # соседа нет, или самим читать нечем
            with self.subTest(eye=eye, following=following):
                self.start(eye=eye, next=following)
                self.assertEqual(self.card["divider"], 1)
                self.wait(lambda: self.said("8 MB, 15 MHz: its faster mode is not reliable ("))
                self.work()

    def test_card_that_cannot(self) -> None:
        for faults in ({"quick_card": 0}, {"quick_card": 2}, {"eye": 0}, {"eye": 0b0100}, {"eye": 0b1010}):
            with self.subTest(**faults):
                self.start(**faults)
                self.assertEqual((self.card["divider"], self.card["probe"]), (1, 0))
                why = "its faster mode is not reliable (" if "eye" in faults else "the card has no faster mode"
                self.wait(lambda: self.said(f"8 MB, 15 MHz: {why}"))
                self.work()

    def test_wires_got_worse(self) -> None:
        """На двойной скорости пошли сбой за сбоем: читаем дальше на обычной и больше не торопимся."""
        self.start()
        self.card.load(noise(32, 300), 1000)
        self.assertEqual(self.files.read(1000, 100), noise(32, 100))
        self.card["eye"] = 0
        for at in range(100, 300, 50):
            for attempt in range(4):
                try:
                    self.assertEqual(self.files.read(1000 + at, 50), noise(32, 300)[at * 512:(at + 50) * 512])
                    break
                except host.OsError:
                    self.assertLess(attempt, 3)
                    self.wait(lambda: self.files.port)
                    self.files.info()
        self.assertEqual(self.card["divider"], 1)
        self.work()

    def test_series_is_not_opened_again(self) -> None:
        """Кольцо держит серию открытой и после чтения: следующий кусок файла читается без новой команды."""
        self.start()
        self.card.load(noise(33, 900), 100)
        before = self.card["cmd18"]
        for at in range(0, 900, 60):
            self.assertEqual(self.files.read(100 + at, 60), noise(33, 900)[at * 512:(at + 60) * 512])
        self.assertEqual(self.card["cmd18"], before + 1)
        self.clean()

    def test_fewer_exchanges(self) -> None:
        """Ради этого всё и затевалось: на блок — меньше разговоров по линии."""
        spent = {}
        for rings in (0, 1):
            self.start(rings=rings, hurry=0)
            self.card.load(noise(34, 640), 100)
            self.files.read(100, 64)
            before = self.card["link"]
            for at in range(64, 640, 64):
                self.card["hurry"] = 0
                self.files.read(100 + at, 64)
            spent[rings] = (self.card["link"] - before) / 576
        self.assertLess(spent[1], spent[0], spent)
