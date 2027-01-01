"""Карта Evo и DMA в OS.SPG. Запуск из evo/tests: python -m unittest test_sd_fast."""
import random
from unittest.mock import patch

from test_os_z80 import INFO, PAGE, SD1, SD2, OsTest


class SdFastTest(OsTest):
    def test_dma_wait_at_both_spi_clocks(self) -> None:
        """При 14 МГц каждый переданный DMA байт занимает на четыре такта больше, чем при 28 МГц."""
        e = self.last = self.agent(SD1)
        data = random.Random(29).randbytes(PAGE)
        self.assertEqual(e.order(INFO, bytes([SD1]))[0], 0)
        transfers = []
        for mhz in (14, 28):
            e.spi_mhz = mhz
            began, before = e.time(), e.spi_dma_bytes
            self.assertEqual(e.store_fast(SD1, 200, data), (0, data))
            transfers.append(e.time() - began)
            # STORE_SD: взять у ESP, вернуть, записать, прочитать и отдать ESP.
            self.assertEqual(e.spi_dma_bytes - before, 5 * len(data))
            self.assertGreaterEqual(transfers[-1], 5 * len(data) * 8 * 14 // e.spi_mhz)
        # until() опрашивает раз в 7000 тактов. Число прерываний тоже может отличаться.
        self.assertAlmostEqual(transfers[0] - transfers[1], 5 * len(data) * 4, delta=15000)

    def test_full_page_does_not_wrap(self) -> None:
        """Последний байт STORE_SD попадает в #FFFF. CRC карты не должны затронуть даже ПЗУ в #0000."""
        e = self.last = self.agent(SD1, SD2)
        e.spi_mhz = 28
        page = self.os["BUF_PAGE"]
        adjacent = e.page(page + 1)
        guarded = []
        e.machine.set_write_callback(lambda address, value: guarded.append(address))
        for device in (SD1, SD2):
            with self.subTest(device=device):
                data = random.Random(device).randbytes(PAGE)
                e.sd_dma.clear()
                before = len(e.link.echo_results)
                self.assertEqual(e.store_fast(device, 200, data), (0, data))
                self.assertEqual(e.link.echo_results[before:], [True])
                self.assertEqual(e.disk[device].writes, list(range(200, 232)))
                self.assertEqual(e.disk[device].reads, list(range(200, 232)))
                self.assertEqual(e.sd_dma, [(mode, page * PAGE + i * 512, 512) for mode in (0x82, 0x02) for i in range(32)])
                self.assertEqual(e.page(page), data)
                self.assertEqual(e.page(page + 1), adjacent)
                self.assertEqual(guarded, [])
                # Для обычного READ в том же буфере остаётся хвост CRC каждого сектора.
                self.assertEqual(e.read(device, 217, 15), (0, data[-15 * 512:]))
                self.assertEqual(e.read(device, 200, 16), (0xD2, b""))

    def test_store_limits_and_older_commands(self) -> None:
        """Новый предел действует только на #DC. Старые #DB и порции #DC по 8 КБ работают вперемешку."""
        e = self.last = self.agent(SD1)
        for count in (0, 33, 255):
            self.assertEqual(e.store_fast(SD1, 200, bytes(count * 512)), (0xD2, b""))
        self.assertEqual(e.store(SD1, 200, bytes(16 * 512)), (0xD2, b""))
        self.assertEqual(e.disk[SD1].writes, [])
        for count in (16, 17, 31, 32, 15, 16):
            data = random.Random(count).randbytes(count * 512)
            send = e.store if count == 15 else e.store_fast
            self.assertEqual(send(SD1, 1000, data), (0, data))

    def test_full_page_errors_on_both_dma_transfers(self) -> None:
        """Ошибка эха до карты и усечённый ответ после чтения. Повторение не задевает соседний сектор."""
        e = self.last = self.agent(SD1)
        data = random.Random(32).randbytes(PAGE)
        e.link.corrupt_blocks = 3
        self.assertEqual(e.store_fast(SD1, 80, data), (0xD4, b""))
        self.assertEqual(e.disk[SD1].writes, [])
        e.link.corrupt_blocks, e.link.late_puts = 1, 1
        self.assertEqual(e.store_fast(SD1, 80, data), (0, data))
        self.assertEqual(e.link.echo_results, [False] * 4 + [True])
        self.assertEqual(e.link.core.put_bad, 1)
        self.assertEqual(e.disk[SD1].writes, list(range(80, 112)))

    def test_series_does_not_wrap(self) -> None:
        """Последний сектор не помещается в адрес карты — отказ до первого обращения к данным."""
        for high, limit in ((False, 1 << 23), (True, 1 << 32)):
            with self.subTest(high_capacity=high):
                e = self.last = self.agent(SD1, high_capacity=high)
                blocks = e.disk[SD1]
                blocks.sectors = limit
                data = random.Random(9).randbytes(3 * 512)
                self.assertEqual(e.store_fast(SD1, limit - 2, data), (0xE3, b""))
                self.assertEqual(e.read(SD1, limit - 2, 3), (0xE3, b""))
                self.assertEqual((blocks.writes, blocks.reads), ([], []))
                self.assertEqual(e.store_fast(SD1, limit - 3, data), (0, data))
                self.assertEqual(blocks.writes, list(range(limit - 3, limit)))

    def test_series_and_single_sector(self) -> None:
        """Настоящие приказы, адреса и буферы DMA, в том числе у второй карты с байтовой адресацией."""
        e = self.last = self.agent(SD1, SD2)
        e.sd[1].high_capacity = False
        e.sd[1].blocks.sectors = 1 << 21
        start = self.os["BUF_PAGE"] * 16384 + (self.os["BLK_BUF"] & 0x3FFF)
        lba = 0x1_FFFE
        for device in (SD1, SD2):
            card = e.sd[device == SD2]
            card.stuff = 0x31                   # это не R1, хотя бит 7 снят
            card.write_busy = card.stop_busy = 111
            card.read_stop_busy = 21
            card.busy_delay = 1
            self.assertEqual(e.order(INFO, bytes([device]))[0], 0)
            addr = lba if card.high_capacity else lba * 512
            for count in (1, 2, self.os["BLK_MAX"]):
                with self.subTest(device=device, count=count):
                    card.commands.clear()
                    e.sd_dma.clear()
                    stops = card.write_stops
                    data = random.Random(count).randbytes(512 * count)
                    self.assertEqual(e.store(device, lba, data), (0, data))
                    write = [(24 if count == 1 else 25, addr), (13, 0)]
                    read = [(17, addr)] if count == 1 else [(18, addr), (12, 0)]
                    self.assertEqual(card.commands, write + read)
                    self.assertEqual(card.write_stops - stops, int(count > 1))
                    self.assertEqual(card.busy, 0)
                    self.assertEqual(card.blocks.writes[-count:], list(range(lba, lba + count)))
                    self.assertEqual(e.sd_dma, [(mode, start + i * 512, 512) for mode in (0x82, 0x02) for i in range(count)])
                    card.commands.clear()
                    e.sd_dma.clear()
                    self.assertEqual(e.read(device, lba, count), (0, data))    # проверяет и CRC16 каждого сектора
                    self.assertEqual(card.commands, read)
                    self.assertEqual(e.sd_dma, [(0x02, start + i * 512, 512) for i in range(count)])

    def test_card_without_multiblock(self) -> None:
        """Карта отказала в CMD25 и CMD18: перенос по одному, DMA и сверка остаются."""
        e = self.last = self.agent(SD1)
        card = e.sd[0]
        card.unsupported = {25, 18}
        data = random.Random(12).randbytes(512 * 4)
        self.assertEqual(e.store_fast(SD1, 40, data), (0, data))
        order = [cmd for cmd, _ in card.commands if cmd in (25, 24, 13, 18, 17)]
        self.assertEqual(order, [25] + [24, 13] * 4 + [18] + [17] * 4)
        self.assertEqual(len(e.sd_dma), 8)
        self.assertEqual(card.blocks.writes, list(range(40, 44)))

    def test_address_error_does_not_fall_back(self) -> None:
        """R1 содержит ещё и ошибку адреса. Повторять запись одиночными командами нельзя."""
        e = self.last = self.agent(SD1)
        card = e.sd[0]
        execute = card.execute
        card.unsupported.add(25)

        def refuse(number, argument):
            execute(number, argument)
            if number == 25:
                card.out[-1] |= 0x20

        data = random.Random(6).randbytes(3 * 512)
        with patch.object(card, "execute", refuse):
            self.assertEqual(e.store_fast(SD1, 40, data), (0xE2, b""))
        self.assertEqual(card.blocks.writes, [])
        self.assertEqual(card.commands[-1], (25, 40))
        card.unsupported.clear()
        self.assertEqual(e.store_fast(SD1, 40, data), (0, data))

    def test_program_error_reported_only_after_series(self) -> None:
        """Карта ответила «принято» на все блоки, а после маркера конца вернула ошибку в R2."""
        e = self.last = self.agent(SD1)
        card = e.sd[0]
        for bad in (40, 42, 44):
            with self.subTest(bad=bad):
                data = random.Random(bad).randbytes(5 * 512)
                card.blocks.fail_write[bad] = 1
                stops = card.write_stops
                self.assertEqual(e.store_fast(SD1, 40, data), (0xE2, b""))
                self.assertEqual(card.write_stops, stops + 1)
                self.assertEqual(card.commands[-1][0], 13)
                self.assertEqual(e.store_fast(SD1, 40, data), (0, data))
                self.assertEqual(set(card.blocks.writes), set(range(40, 45)))

    def test_rejected_token_ends_write(self) -> None:
        """Отказ вместо «принято»: не отправлять следующие секторы и не начинать сверку."""
        e = self.last = self.agent(SD1)
        card = e.sd[0]
        accept = card.accept
        for bad, token in ((40, 0xEB), (42, 0xED), (44, 0xEB)):
            with self.subTest(bad=bad, token=token):
                def reject(lba, sector):
                    return token if lba == bad else accept(lba, sector)

                data = random.Random(bad).randbytes(5 * 512)
                card.blocks.writes.clear()
                card.blocks.reads.clear()
                stops = card.write_stops
                with patch.object(card, "accept", reject):
                    self.assertEqual(e.store_fast(SD1, 40, data), (0xE2, b""))
                self.assertEqual(card.blocks.writes, list(range(40, bad)))
                self.assertEqual(card.blocks.reads, [])
                self.assertEqual(card.write_stops, stops + 1)
                self.assertEqual(e.store_fast(SD1, 40, data), (0, data))

    def test_read_back_error_closes_series(self) -> None:
        """Ошибка при чтении обратно: CMD12 и отказ даже при совпадении буфера с исходными данными."""
        e = self.last = self.agent(SD2)
        card = e.sd[1]
        for bad in (40, 42, 44):
            with self.subTest(bad=bad):
                data = random.Random(bad).randbytes(5 * 512)
                card.blocks.fail[bad] = 1
                self.assertEqual(e.store_fast(SD2, 40, data), (0xE2, b""))
                self.assertEqual(card.commands[-1][0], 12)
                self.assertEqual(e.read(SD2, 40, 5), (0, data))

    def test_stop_of_read_rejected(self) -> None:
        e = self.last = self.agent(SD1)
        card = e.sd[0]
        card.unsupported.add(12)
        card.read_stop_busy, card.busy_delay = 47, 1
        data = random.Random(1).randbytes(2 * 512)
        self.assertEqual(e.store_fast(SD1, 40, data), (0xE2, b""))
        self.assertEqual(card.busy, 0)
        card.unsupported.clear()
        self.assertEqual(e.store_fast(SD1, 40, data), (0, data))

    def test_busy_timeout_on_stop(self) -> None:
        """При зависании после #FD нельзя подтверждать запись, даже если на карту уже попали все данные."""
        e = self.last = self.agent(SD1)
        card = e.sd[0]
        data = random.Random(5).randbytes(2 * 512)
        card.stop_busy = 1 << 20
        self.assertEqual(e.store_fast(SD1, 40, data, seconds=10), (0xE1, b""))
        self.assertGreater(card.busy, 0)
        self.assertEqual(card.blocks.reads, [])
        card.busy, card.stop_busy = 0, 9
        self.assertEqual(e.store_fast(SD1, 40, data), (0, data))
