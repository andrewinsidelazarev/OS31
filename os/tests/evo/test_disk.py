"""Диски Evo: код службы evodisk (кэш, повторы, сверка записи, смена карты) против настоящего OS.SPG."""
import random
import unittest

from bench import CHANGED, OK, PARAM, READ_ONLY, SECOND, SESSION, SUM, VERIFY
from os_model import INFO
from machine import (IDE, NEMO_M, NEMO_S, RS232, SD1, SD2, SMUC_M, SMUC_S, Blocks, EvoTest, SdCard, ide_identity,
                     sd_identity)


class DiskTest(EvoTest):
    def open(self, device: int = SD1, writable: bool = False, **options):
        e, f = self.machine(device, **options)
        self.assertEqual(f.call("disk_open", device), OK)
        f.call("disk_writable", int(writable))
        return e, f, e.disk[device]

    def want(self, blocks, lba: int, count: int) -> bytes:
        return b"".join(blocks.data.get(lba + i) or bytes([0xE5 ^ (lba + i & 0xFF)]) * 512 for i in range(count))

    def test_every_device_is_recognized(self) -> None:
        for device in (SD1, SD2, *IDE):
            with self.subTest(device):
                e, f, blocks = self.open(device, sectors=5 << 21)
                self.assertEqual(f.dll.disk_sectors(), 5 << 21)
                self.assertEqual(f.dll.disk_model().decode(), "SDSDTST" if device in (SD1, SD2) else "TEST DISK 8GB")
                self.assertEqual(f.disk_read(1000, 40), (OK, self.want(blocks, 1000, 40)))

    def test_old_sd_card(self) -> None:
        e, f, blocks = self.open(SD1, sectors=3800 * 512, high_capacity=False)
        self.assertEqual(f.dll.disk_sectors(), 3800 * 512)
        self.assertEqual(f.disk_read(3800 * 512 - 3, 3), (OK, self.want(blocks, 3800 * 512 - 3, 3)))

    def test_smart_over_spi(self) -> None:
        """Настоящие evodisk, evo и OS.SPG. Сверяем принятые страницы и обработку отказа IDE."""
        from test_smart_z80 import DATA, EXCEEDED, STATUS, THRESHOLDS, setup
        from host import ABI

        for device in (NEMO_M, SMUC_S):
            e, f, blocks = self.open(device)
            drive = e.nemo.disks[0] if device == NEMO_M else e.smuc.disks[1]
            setup(drive, device)
            self.assertEqual(f.disk_smart(), (OK, (ABI["BLOCK_SMART_READY"], ABI["BLOCK_HEALTH_OK"], 1, drive.smart[DATA], drive.smart[THRESHOLDS])))
            self.assertEqual(drive.smart_commands, [DATA, THRESHOLDS, STATUS])
            del drive.smart[THRESHOLDS]
            drive.smart[STATUS] = EXCEEDED
            self.assertEqual(f.disk_smart(), (OK, (ABI["BLOCK_SMART_READY"], ABI["BLOCK_HEALTH_FAIL"], 0, drive.smart[DATA], bytes(512))))
            drive.smart[DATA] = drive.smart[DATA][:-1] + bytes([drive.smart[DATA][-1] ^ 1])
            self.assertEqual(f.disk_smart()[0], SUM)
            self.assertFalse(blocks.writes or blocks.reads)

    def test_nemo_fast_read_over_spi(self) -> None:
        for device in (NEMO_M, NEMO_S):
            e, f, blocks = self.open(device)
            lengths = []
            def capture(command, payload):
                if command == 0x4B:
                    lengths.append(len(payload))
                return payload
            f.mangle = capture
            for n in (15, 1, 4):
                at = 65535 + 60 * n
                self.assertEqual(f.disk_read(at, n, fast_read=True), (OK, self.want(blocks, at, n)))
                self.assertEqual(lengths.pop(), 5 + n * 512)
                # Обычный клиент заново получает сектор с проверкой.
                blocks.data[at] = bytes([n]) * 512
                self.assertEqual(f.disk_read(at, 1), (OK, self.want(blocks, at, 1)))
                self.assertEqual(lengths.pop(), 5 + 15 * 514)
            self.assertFalse(blocks.writes)

    def test_nemo_status_over_spi(self) -> None:
        for fault, mode in (("", 3), ("bad", 0x83), ("absent", 0x87)):
            e, f, blocks = self.open(NEMO_M)
            e.nemo_fault = fault
            def sample():
                code, status = f.order(INFO, b"\xff\xff")
                self.assertEqual(code, OK)
                return status
            self.assertEqual(sample(), bytes(2))
            self.assertEqual(f.disk_read(32, 15, fast_read=True), (OK, self.want(blocks, 32, 15)))
            self.assertEqual(sample(), bytes([mode, 0]))
            self.assertEqual(f.disk_read(50, 15), (OK, self.want(blocks, 50, 15)))
            self.assertEqual(sample(), bytes([mode, 0]))
            self.assertEqual(f.read(SD1 | 0x80, 5, 1)[0], PARAM)
            self.assertEqual(f.write(NEMO_M | 0x80, 6, bytes(512)), PARAM)
            self.assertFalse(blocks.writes)
            self.assertEqual(len(e.nemo_dma), 1 if fault else 30)
            if not fault:
                # После успешной пробы DMA перестал забирать сектор. Повтор
                # пойдёт портами, режим сохранится на следующих запросах.
                e.nemo_fault = "absent"
                self.assertEqual(f.disk_read(96, 1, fast_read=True), (OK, self.want(blocks, 96, 1)))
                self.assertEqual(sample(), bytes([0x9b, 0]))  # DRQ после удачной пробы, серия портами
                self.assertEqual(f.disk_read(97, 15), (OK, self.want(blocks, 97, 15)))
                self.assertEqual(sample(), bytes([0x9b, 0]))
                self.assertEqual(len(e.nemo_dma), 31)

    def test_nemo_fast_retries_after_disk_error(self) -> None:
        for fault in ("", "bad"):
            e, f, blocks = self.open(NEMO_M)
            e.nemo_fault = fault
            blocks.fail[305] = 1
            self.assertEqual(f.disk_read(300, 15, fast_read=True), (OK, self.want(blocks, 300, 15)))
            self.assertGreater(f.disk_stats()["retries"], 0)
            blocks.fail[405] = 100
            self.assertNotEqual(f.disk_read(400, 15, fast_read=True)[0], OK)
            self.assertEqual(f.disk_read(500, 15), (OK, self.want(blocks, 500, 15)))
            self.assertFalse(blocks.writes)

    def test_surface_over_spi(self) -> None:
        for device in (NEMO_M, SD1):
            e, f, blocks = self.open(device)
            self.assertEqual(f.disk_read(50, 1)[0], OK)
            blocks.fail[51] = 100
            self.assertEqual(f.disk_read(51, 1)[0], OK)
            self.assertEqual(f.disk_read(50, 1, direct=True)[0], OK)
            self.assertNotEqual(f.disk_read(51, 1, direct=True)[0], OK)
            self.assertEqual(f.disk_read(52, 1, direct=True)[0], OK)
            self.assertFalse(blocks.writes)

    def test_absent_device(self) -> None:
        e, f = self.machine(SD1)
        for device in (NEMO_M, SD2, RS232, 0xFF):
            self.assertNotEqual(f.call("disk_open", device), OK)
            self.assertFalse(f.dll.disk_ready())
            self.assertEqual(f.disk_read(0, 1)[0], SESSION)

    def test_absent_device_is_told_once(self) -> None:
        e, f = self.machine(SD1)
        f.logs.clear()
        for _ in range(3):
            f.call("disk_open", NEMO_M)
        self.assertEqual(f.logs, [f"disk {NEMO_M}: no such device"])

    def test_only_present_disks_keep_cache(self) -> None:
        e, f = self.machine(SD1)
        for device in (NEMO_M, SD1, SD2, SD1):
            with self.subTest(device):
                self.assertEqual(f.call("disk_open", device) == OK, device == SD1)
                self.assertEqual(bool(f.dll.disk_has_cache()), device == SD1)
                if device == SD1:
                    self.assertEqual(f.disk_read(100, 1), (OK, self.want(e.disk[SD1], 100, 1)))

    def test_random_reads_with_cache(self) -> None:
        e, f, blocks = self.open()
        rng = random.Random(3)
        for _ in range(150):
            lba, count = rng.randint(0, 900), rng.choice((1, 1, 1, 2, 3, 8, 15, 16, 31, 64))
            self.assertEqual(f.disk_read(lba, count), (OK, self.want(blocks, lba, count)), (lba, count))
        stats = f.disk_stats()
        self.assertGreater(stats["hits"], 50)
        self.assertEqual(stats["errors"], 0)

    def test_sequential_single_sectors_take_one_order_per_fifteen(self) -> None:
        e, f, blocks = self.open()
        for i in range(150):
            self.assertEqual(f.disk_read(5000 + i, 1), (OK, self.want(blocks, 5000 + i, 1)))
        self.assertEqual(f.disk_stats()["read_orders"], 10)

    def test_long_read_goes_past_the_cache(self) -> None:
        e, f, blocks = self.open()
        self.assertEqual(f.disk_read(64, 128), (OK, self.want(blocks, 64, 128)))
        stats = f.disk_stats()
        self.assertEqual((stats["read_orders"], stats["read_sectors"]), (9, 8 * 15 + 15))

    def test_end_of_the_disk(self) -> None:
        e, f, blocks = self.open(sectors=1 << 20)
        self.assertEqual(f.disk_read((1 << 20) - 2, 1), (OK, self.want(blocks, (1 << 20) - 2, 1)))
        self.assertEqual(f.disk_read((1 << 20) - 1, 1), (OK, self.want(blocks, (1 << 20) - 1, 1)))
        self.assertEqual(f.disk_read((1 << 20) - 1, 2)[0], PARAM)
        self.assertEqual(f.disk_read(1 << 20, 1)[0], PARAM)
        self.assertEqual(f.disk_read(0xFFFFFFFF, 2)[0], PARAM)
        self.assertEqual(f.disk_read(0, 0)[0], PARAM)

    def test_bad_checksum_is_read_again(self) -> None:
        for device in (SD1, SMUC_S):
            with self.subTest(device):
                e, f, blocks = self.open(device)
                spoiled = []

                def mangle(command: int, payload: bytes, spoiled=spoiled):
                    if command == 0x4B and len(spoiled) < 2:
                        spoiled.append(1)
                        at = 5 + 512 * 3 + 100
                        return payload[:at] + bytes([payload[at] ^ 0x10]) + payload[at + 1:]
                    return payload
                f.mangle = mangle
                self.assertEqual(f.disk_read(70, 15), (OK, self.want(blocks, 70, 15)))
                self.assertEqual((f.disk_stats()["retries"], f.stats()["bad_sums"]), (2, 2))
                spoiled.clear()
                f.mangle = lambda c, p: p[:6] + bytes([p[6] ^ 1]) + p[7:] if c == 0x4B else p
                self.assertEqual(f.disk_read(700, 15)[0], SUM)
                f.mangle = None
                self.assertEqual(f.disk_read(700, 15), (OK, self.want(blocks, 700, 15)))

    def test_disk_error_is_retried(self) -> None:
        e, f, blocks = self.open()
        blocks.fail[305] = 1
        self.assertEqual(f.disk_read(300, 15), (OK, self.want(blocks, 300, 15)))
        blocks.fail[405] = 1000
        self.assertIn(f.disk_read(400, 15)[0], (0xE1, 0xE2))
        self.assertEqual(f.disk_read(500, 15), (OK, self.want(blocks, 500, 15)))

    def test_read_only_by_default(self) -> None:
        e, f, blocks = self.open()
        self.assertEqual(f.disk_write(10, b"\0" * 512), READ_ONLY)
        self.assertEqual(blocks.writes, [])

    def test_writes_and_reads_agree(self) -> None:
        for device in (SD1, NEMO_S):
            with self.subTest(device):
                e, f, blocks = self.open(device, writable=True)
                rng = random.Random(device)
                for step in range(60):
                    lba, count = rng.randint(100, 200), rng.choice((1, 2, 5, 15, 16, 33))
                    if step % 2:
                        data = rng.randbytes(count * 512)
                        self.assertEqual(f.disk_write(lba, data), OK)
                        self.assertEqual(self.want(blocks, lba, count), data)
                    self.assertEqual(f.disk_read(lba, count), (OK, self.want(blocks, lba, count)))
                self.assertEqual(f.call("disk_sync"), OK)
                self.assertEqual(f.disk_stats()["rewrites"], 0)

    def test_spoiled_write_is_noticed(self) -> None:
        """На диск легло не то, что просили: сверка это видит, и драйвер пишет ещё раз. А если диск портит всегда — запись не удалась."""
        for device in (SD1, NEMO_M):
            with self.subTest(device):
                e, f, blocks = self.open(device, writable=True)
                keep, spoil = blocks.write, [1]

                def write(lba: int, sector: bytes, keep=keep, spoil=spoil) -> bool:
                    if lba == 62 and spoil[0]:
                        spoil[0] -= 1
                        sector = bytes([sector[0] ^ 1]) + sector[1:]
                    return keep(lba, sector)
                blocks.write = write
                data = random.Random(8).randbytes(4 * 512)
                self.assertEqual(f.disk_write(60, data), OK)
                self.assertEqual(f.disk_stats()["rewrites"], 1)
                self.assertEqual(self.want(blocks, 60, 4), data)
                spoil[0] = 1000
                self.assertEqual(f.disk_write(60, data), VERIFY)
                spoil[0] = 0
                self.assertEqual(f.disk_read(60, 4), (OK, self.want(blocks, 60, 4)))      # в кэше — то, что на диске
                self.assertEqual(f.disk_write(60, data), OK)

    def test_one_order_for_a_write(self) -> None:
        """На каждый STORE_NEMO приходится одна команда WRITE SECTORS и одна READ SECTORS с тем же размером."""
        e, f, blocks = self.open(NEMO_M, writable=True)
        before, data = f.stats()["orders"], random.Random(4).randbytes(33 * 512)
        f.sent.clear()
        self.assertEqual(f.disk_write(500, data), OK)
        self.assertEqual(self.want(blocks, 500, 33), data)
        self.assertEqual(f.stats()["orders"] - before, 2)
        self.assertEqual([(c, body[-1]) for c, body in f.sent], [(0xDF, 32), (0xDF, 1)])
        self.assertEqual(e.nemo.disks[0].write_counts, [32, 1])
        self.assertEqual(e.nemo.disks[0].read_counts, [32, 1])
        self.assertEqual(blocks.reads, blocks.writes)
        self.assertEqual(f.channel()["bad_blocks"], 0)

    def test_nemo_write_limit(self) -> None:
        """После смены OS.SPG проверяем и возврат к STORE, и повторное включение STORE_NEMO."""
        for device in (NEMO_M, NEMO_S):
            e, f, blocks = self.open(device, writable=True)
            data = random.Random(16).randbytes(32 * 512)
            current = f.state()["version"]
            self.assertGreaterEqual(current, 16)
            for version in (15, 5, 16, current):
                f.mangle = lambda command, body: body[:2] + bytes([version]) + body[3:] if command == 0x47 else body
                self.restart(e, f)
                f.mangle = None
                self.assertEqual(f.state()["version"], version)
                self.assertEqual(f.call("disk_open", device), OK)
                f.call("disk_writable", 1)
                f.sent.clear()
                before = f.channel()["blocks"]
                if version < 16:
                    self.assertEqual(f.store(device, 500, data[:16 * 512]), PARAM)
                self.assertEqual(f.disk_write(500, data), OK)
                self.assertEqual(self.want(blocks, 500, 32), data)
                expected = [(0xDF, 32)] if version >= 16 else [(0xDB, 15), (0xDB, 15), (0xDB, 2)]
                self.assertEqual([(c, body[-1]) for c, body in f.sent], expected)
                self.assertEqual(f.channel()["blocks"] - before, 1 if version >= 16 else 32)

    def test_nemo_store_rewrites_full_batch(self) -> None:
        """Тихая порча последнего сектора замечена при сверке. Драйвер повторяет всю порцию."""
        e, f, blocks = self.open(NEMO_S, writable=True)
        data = random.Random(17).randbytes(32 * 512)
        e.nemo.disks[1].corrupt_write[531] = 1
        self.assertEqual(f.disk_write(500, data), OK)
        self.assertEqual(f.disk_stats()["rewrites"], 1)
        self.assertEqual(blocks.writes, list(range(500, 532)) * 2)
        self.assertEqual(blocks.reads, blocks.writes)
        self.assertEqual(self.want(blocks, 500, 32), data)

    def test_nemo_card_changed_before_repeat(self) -> None:
        """При несовпадении данных нельзя повторять запись уже на другой карте."""
        e, f, blocks = self.open(NEMO_M, writable=True)
        disk = e.nemo.disks[0]
        read = blocks.read

        def changed(lba):
            if lba == 531:
                ide_identity(disk, blocks.sectors, "replacement")
            return read(lba)

        blocks.read = changed
        disk.corrupt_write[531] = 1
        self.assertEqual(f.disk_write(500, bytes(32 * 512)), CHANGED)
        self.assertEqual(blocks.writes, list(range(500, 532)))
        self.assertEqual(disk.commands[-3:], [0x30, 0x20, 0xEC])
        self.assertFalse(f.dll.disk_ready())

    def test_nemo_fallback_rechecks_media(self) -> None:
        """Отказ в середине серии. После IDENTIFY одиночные команды переписывают порцию целиком."""
        e, f, blocks = self.open(NEMO_S, writable=True)
        disk = e.nemo.disks[1]
        data = random.Random(18).randbytes(32 * 512)
        blocks.fail_write[505] = 1
        self.assertEqual(f.disk_write(500, data), OK)
        self.assertEqual(disk.write_counts, [32] + [1]*32)
        self.assertEqual(disk.read_counts, [1]*32)
        self.assertEqual(disk.commands[:4], [0xEC, 0x30, 0xEC, 0x30])
        self.assertEqual(blocks.writes, list(range(500, 505)) + list(range(500, 532)))
        self.assertEqual(self.want(blocks, 500, 32), data)

    def test_sd_write_limit(self) -> None:
        """На SD 16 КБ укладываются в один STORE_SD с версии 0.9. При смене версии заново выбирается и предел."""
        for device in (SD1, SD2):
            e, f, blocks = self.open(device, writable=True)
            data = random.Random(6).randbytes(32 * 512)
            current = f.state()["version"]
            self.assertGreaterEqual(current, 9)
            for version, code, lengths in ((current, 0xDC, [32]), (9, 0xDC, [32]), (8, 0xDC, [16, 16]), (7, 0xDB, [15, 15, 2])):
                if version != current:
                    f.mangle = lambda command, body: body[:2] + bytes([version]) + body[3:] if command == 0x47 else body
                    self.restart(e, f)
                    f.mangle = None
                    self.assertEqual(f.call("disk_open", device), OK)
                    f.call("disk_writable", 1)
                self.assertEqual(f.state()["version"], version)
                f.sent.clear()
                self.assertEqual(f.disk_write(500, data), OK)
                self.assertEqual(self.want(blocks, 500, 32), data)
                self.assertEqual([(c, body[-1]) for c, body in f.sent], [(code, n) for n in lengths])

    def test_sd_store_dma_budget(self) -> None:
        """64 КиБ на Evo с SPI 28 МГц. Это бюджет дискового пути, без сети, FAT и пауз реальной flash."""
        e, f, blocks = self.open(SD1, writable=True)
        e.spi_mhz = 28
        f.latency = 0.00025
        data = random.Random(31).randbytes(64 * 1024)
        before, dma, start = f.stats()["orders"], e.spi_dma_bytes, e.now
        self.assertEqual(f.disk_write(1024, data), OK)
        self.assertEqual(self.want(blocks, 1024, 128), data)
        self.assertEqual(f.stats()["orders"] - before, 4)
        self.assertEqual(e.spi_dma_bytes - dma, 5 * len(data))  # приём, эхо, запись, чтение, возврат
        self.assertGreater(64 * SECOND / (e.now - start), 400)

    def test_old_agent_writes_as_before(self) -> None:
        """OS.SPG до 0.5 приказа «записать и сверить» не знает: с ней служба пишет приказом записи и сверяет приказом чтения."""
        e, f = self.old_agent(NEMO_M)
        self.assertEqual(f.call("disk_open", NEMO_M), OK)
        f.call("disk_writable", 1)
        blocks, data = e.disk[NEMO_M], random.Random(5).randbytes(20 * 512)
        f.sent.clear()
        self.assertEqual(f.disk_write(500, data), OK)
        self.assertEqual(self.want(blocks, 500, 20), data)
        self.assertEqual([c for c, _ in f.sent if c in (0xCA, 0xCB, 0xDB)], [0xCB, 0xCA, 0xCB, 0xCA])

    def test_old_agent_spoiled_frame_is_noticed(self) -> None:
        """С прежней OS.SPG: данные записи испорчены в канале (сумма XOR этого не заметила) — сверка увидит и запишет снова."""
        e, f = self.old_agent(SD1)
        self.assertEqual(f.call("disk_open", SD1), OK)
        f.call("disk_writable", 1)
        blocks = e.disk[SD1]
        spoiled = []

        def mangle(code: int, payload: bytes, limit: int = 1):
            if code == 0xC9 and len(spoiled) < limit:
                spoiled.append(1)
                return payload[:20] + bytes([payload[20] ^ 1, payload[21] ^ 1]) + payload[22:]
            return payload
        f.mangle_out = mangle
        data = random.Random(8).randbytes(4 * 512)
        self.assertEqual(f.disk_write(60, data), OK)
        self.assertEqual(f.disk_stats()["rewrites"], 1)
        self.assertEqual(self.want(blocks, 60, 4), data)
        f.mangle_out = lambda code, payload: mangle(code, payload, 1000)
        self.assertEqual(f.disk_write(60, data), VERIFY)
        f.mangle_out = None
        self.assertEqual(f.disk_read(60, 4), (OK, self.want(blocks, 60, 4)))      # в кэше — то, что на диске

    def test_failed_write(self) -> None:
        e, f, blocks = self.open(NEMO_M, writable=True)
        self.assertEqual(f.disk_read(60, 15)[0], OK)
        blocks.fail_write[63] = 1000
        self.assertEqual(f.disk_write(60, b"\x77" * 512 * 8), 0xF2)
        self.assertEqual(f.disk_read(60, 15), (OK, self.want(blocks, 60, 15)))
        blocks.fail_write.clear()
        self.assertEqual(f.disk_write(60, b"\x77" * 512 * 8), OK)
        self.assertEqual(f.disk_read(60, 15), (OK, b"\x77" * 512 * 8 + self.want(blocks, 68, 7)))

    def test_sync_is_sent_only_to_disks_that_know_it(self) -> None:
        for flush in (True, False):
            e, f, blocks = self.open(SMUC_M, writable=True)
            ide_identity(e.smuc.disks[0], 1 << 23, "X", flush)
            self.assertEqual(f.call("disk_open", SMUC_M), OK)
            self.assertEqual(f.call("disk_sync"), OK)
            self.assertNotIn(0xCC, [c for c, _ in f.sent])          # ничего не писали
            self.assertEqual(f.disk_write(9, b"\x22" * 512), OK)
            self.assertEqual(f.call("disk_sync"), OK)
            self.assertEqual(f.call("disk_sync"), OK)
            self.assertEqual([c for c, _ in f.sent].count(0xCC), int(flush))

    def test_changed_card(self) -> None:
        """Карту сменили: первое же обращение после сбоя — отказ, в чужую карту ничего не записано."""
        e, f, blocks = self.open(SD1, writable=True)
        self.assertEqual(f.disk_write(50, b"\x01" * 512), OK)
        new = Blocks(1 << 23)
        e.sd[0] = SdCard(new, True)
        sd_identity(e.sd[0], 1 << 23, 777)
        self.assertEqual(f.disk_write(50, b"\x02" * 512), CHANGED)
        self.assertEqual(new.writes, [])
        self.assertEqual(f.disk_read(4000, 1)[0], CHANGED)
        self.assertFalse(f.dll.disk_ready())
        self.assertEqual(f.call("disk_open", SD1), OK)
        self.assertEqual(f.disk_read(50, 1), (OK, self.want(new, 50, 1)))

    def test_same_card_put_back(self) -> None:
        e, f, blocks = self.open(SD1, writable=True)
        card = e.sd[0]
        e.sd[0] = SdCard(blocks, True)                  # та же карта, но не включённая
        e.sd[0].csd, e.sd[0].cid = card.csd, card.cid
        self.assertEqual(f.disk_write(50, b"\x02" * 512), OK)
        self.assertEqual(blocks.data[50], b"\x02" * 512)

    def test_reset_of_evo_closes_the_disk(self) -> None:
        e, f, blocks = self.open(SD1, writable=True)
        self.restart(e, f)
        self.assertEqual(f.disk_read(0, 1)[0], SESSION)
        self.assertEqual(f.disk_write(0, b"\0" * 512), SESSION)
        self.assertEqual(f.write(SD1, 0, b"\0" * 512, 1), SESSION)     # приказ прошлого сеанса
        self.assertEqual(blocks.writes, [])
        self.assertEqual(f.call("disk_open", SD1), OK)
        self.assertEqual(f.disk_read(0, 1)[0], OK)


if __name__ == "__main__":
    unittest.main()
