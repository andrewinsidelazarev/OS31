"""Диски Evo: код службы evodisk (кэш, повторы, сверка записи, смена карты) против настоящего OS.SPG."""
import random
import unittest

from bench import CHANGED, OK, PARAM, READ_ONLY, SESSION, SUM, VERIFY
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
        """Данные записи испорчены в канале (сумма XOR этого не заметила) — сверка увидит и запишет снова."""
        e, f, blocks = self.open(writable=True)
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
