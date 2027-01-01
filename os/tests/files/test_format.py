"""Быстрое форматирование в службе files. Все носители живут в памяти тестового ядра."""
import struct
import time

from bench import ABI, Disk, E, F, FilesTest, advance, images
from audit_support import audit, finish, poll


RIGHTS = "files files.write disk.format"
NEMO = "evo-nemo1"
PATH = "/" + NEMO


def prepare(client, system=F["EXFAT"], label=b"", path=PATH):
    words = struct.unpack("<III", label.ljust(12, b"\0"))
    return client.path("FORMAT_PREPARE", path, system, *words)[0][0]


def start(client, ticket, path=PATH):
    return client.path("FORMAT_START", path, ticket)[0][0]


def small(**kw):
    return images.make("exfat", {"ORIGINAL.TXT": b"data"}, blocks=8192, **kw)


class FormatTest(FilesTest):
    def setUp(self):
        super().setUp()
        self.tool = self.program(RIGHTS)

    def format(self, system, label=b"", path=PATH):
        ticket = prepare(self.tool, system, label, path)
        token = start(self.tool, ticket, path)
        report = finish(self.tool, token, path)
        self.assertEqual((report.status, report.complete, report.done, report.system, report.flags),
                         (0, 1, 1, system, F["AUDIT_FORMAT"]), report)
        self.assertEqual((report.phase, report.permille, report.errors, report.warnings, report.files, report.dirs),
                         (7, 1000, 0, 0, 0, 1), report)
        view = self.app.volumes()[path[1:]]
        self.assertEqual((view["system"], view["label"]), (system, label.decode().upper()))
        self.assertEqual(self.app.list(path), {})
        self.refuse("BAD_HANDLE", start, self.tool, ticket, path)
        return report

    def test_roundtrip(self):
        disk = self.insert(images.make("fat32", {"old.txt": b"old"}), NEMO)
        for system, label in ((F["EXFAT"], b"game disk-1"), (F["FAT32"], b"nemo_cf"), (F["FAT32"], b"")):
            with self.subTest(system=system, label=label):
                r = self.format(system, label)
                raw = disk.image()
                if system == F["FAT32"]:
                    self.assertEqual(raw[16], 2)
                    self.assertEqual(raw[71:82], (label.upper() or b"NO NAME").ljust(11))
                    self.assertEqual(raw[:1024], raw[6*512:8*512])
                    self.assertEqual(struct.unpack_from("<I", raw, 512 + 488)[0], r.free)
                else:
                    self.assertEqual(raw[110], 1)
                    self.assertEqual(raw[:12*512], raw[12*512:24*512])
                self.assertEqual(self.sound(raw).free, r.free)
                payload = bytes(range(256)) * 300
                self.app.put(PATH + "/Пример.bin", payload)
                self.assertEqual(self.app.get(PATH + "/Пример.bin"), payload)
                self.assertEqual(audit(self.app, PATH).errors, 0)
                self.sound(disk.image())

    def test_large_sectors(self):
        disk = self.insert(small(block_size=4096), NEMO, block_size=4096)
        self.format(F["EXFAT"], b"4k")
        self.sound(disk.image())

    def test_second_partition(self):
        before = images.mbr(93000, [(7, 128, small()), (12, 10000, images.make("fat32"))])
        before[:128] = bytes(range(128))
        before[-512:] = b"!" * 512
        disk = self.insert(bytes(before), NEMO)
        file, _ = self.app.open_file(PATH + "/ORIGINAL.TXT")
        target = PATH + "-p2"
        self.refuse("BUSY", prepare, self.tool, path=target)
        self.app.close_file(file)
        for system in (F["EXFAT"], F["FAT32"]):
            self.format(system, b"test", target)
            raw = disk.image()
            before[466] = 7 if system == F["EXFAT"] else 12
            self.assertEqual(raw[:10000*512], before[:10000*512])
            self.assertEqual(raw[90000*512:], before[90000*512:])
            self.assertEqual(self.app.get(PATH + "/ORIGINAL.TXT"), b"data")
            volume = raw[10000*512:90000*512]
            for i in (0, 12 if system == F["EXFAT"] else 6):
                offset = 64 if system == F["EXFAT"] else 28
                self.assertEqual(struct.unpack_from("<I", volume, 512*i + offset)[0], 10000)
            self.sound(volume)

    def test_boot_and_rights(self):
        image = bytes(images.mbr(18000, [(7, 32, small()), (7, 9000, small())]))
        boot = self.insert(image)
        disk = self.insert(small(), NEMO)
        for path in ("/sys", "/evo", "/evo-p2"):
            self.refuse("DENIED", prepare, self.tool, path=path)
            self.refuse("DENIED", start, self.tool, 1, path)
        for rights in ("files files.write", "disk.format files", "disk.format files.write"):
            client = self.program(rights)
            self.refuse("DENIED", prepare, client)
            self.refuse("DENIED", start, client, 1)
        for path in (PATH + "/", PATH + "/ORIGINAL.TXT", PATH + "\x00", NEMO):
            self.refuse("BAD_VALUE", prepare, self.tool, path=path)
        self.refuse("BAD_VALUE", self.tool.path, "AUDIT_START", PATH, F["AUDIT_FORMAT"])
        self.assertEqual((boot.counts()["writes"], disk.counts()["writes"]), (0, 0))

    def test_wrong_label_type_size(self):
        disk = self.insert(small(), NEMO)
        for label in (b" lead", b"tail ", b"a/b", b"a.b", b"a\0b", b"123456789012", b"\xff", b"bad:"):
            self.refuse("BAD_VALUE", prepare, self.tool, label=label)
        for fs in (F["FAT12"], F["FAT16"], F["FAT32"], 0):
            self.refuse("BAD_VALUE", prepare, self.tool, fs)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_read_only(self):
        disk = self.insert(small(), NEMO, flags=ABI["BLOCK_FLAG_READ_ONLY"])
        self.refuse("READ_ONLY", prepare, self.tool)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_stale_ticket(self):
        raw = small()
        disk = self.insert(raw, NEMO)
        token = prepare(self.tool)
        self.refuse("BAD_HANDLE", start, self.program(RIGHTS), token)
        self.refuse("BAD_HANDLE", start, self.tool, token + 1)
        advance(120001)
        self.refuse("CHANGED", start, self.tool, token)
        self.refuse("BAD_HANDLE", start, self.tool, token)
        token = prepare(self.tool)
        file, _ = self.app.open_file(PATH + "/ORIGINAL.TXT")
        self.refuse("BUSY", start, self.tool, token)
        self.app.close_file(file)
        self.refuse("BAD_HANDLE", start, self.tool, token)
        token = prepare(self.tool)
        disk.swap(raw)
        self.refuse("CHANGED", start, self.tool, token)
        self.assertEqual(disk.counts()["writes"], 0)
        token = prepare(self.tool)
        self.app.put(PATH + "/new", b"recent")
        self.refuse("CHANGED", start, self.tool, token)
        self.assertEqual(self.app.get(PATH + "/new"), b"recent")

    def test_write_failure(self):
        disk = self.insert(small(), NEMO)
        ticket = prepare(self.tool)
        disk.set(fail_writes=1)
        r = finish(self.tool, start(self.tool, ticket), PATH)
        self.assertEqual((r.status, r.done, r.complete), (E["IO"], 1, 0), r)
        self.assertEqual(self.app.get(PATH + "/ORIGINAL.TXT"), b"data")

    def test_layout(self):
        data = small()
        hybrid = bytearray(data)
        hybrid[446:510] = images.mbr(4096, [(7, 32, bytes(512))])[446:510]
        for name, image, reason in (
                ("gpt", images.gpt(9000, [(images.DATA_GUID, 64, data)]), "NO_OPERATION"),
                ("logical", images.extended(9000, [], 48, [(7, 64, data)]), "NO_OPERATION"),
                ("hidden", images.mbr(9000, [(0xEF, 64, data)]), "NO_OPERATION"),
                ("overlap", images.mbr(9000, [(7, 64, data), (0x83, 8192, bytes(512))]), "BAD_VALUE"),
                ("hybrid", hybrid, "BAD_VALUE"),
                ("tail", data + bytes(512), "BAD_VALUE")):
            with self.subTest(name=name):
                disk = self.insert(bytes(image), NEMO)
                self.refuse(reason, prepare, self.tool)
                self.assertEqual(disk.counts()["writes"], 0)
                self.detach(NEMO)
        disk = self.insert(bytes(images.mbr(9000, [(7, 64, data)])), NEMO)
        ticket = prepare(self.tool)
        disk.bytes[440] ^= 1
        self.refuse("CHANGED", start, self.tool, ticket)
        ticket = prepare(self.tool)
        disk.bytes[64 * 512 + 100] ^= 1
        self.refuse("CHANGED", start, self.tool, ticket)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_busy_and_disconnect(self):
        disk = self.insert(images.make("exfat", blocks=80000), NEMO)
        disk.set(delay_ms=3)
        token = start(self.tool, prepare(self.tool, F["FAT32"]))
        r = poll(self.tool, token, PATH)
        self.assertEqual((r.done, r.phase), (0, 8), r)
        self.refuse("DENIED", self.tool.path, "AUDIT_CANCEL", PATH, token)
        self.refuse("BUSY", self.app.list, PATH)
        self.tool.stop()
        end = time.monotonic() + 10
        while time.monotonic() < end:
            if self.app.volumes()[NEMO]["system"] == F["FAT32"]:
                break
            time.sleep(.01)
        disk.set(delay_ms=0)
        self.assertEqual(self.app.volumes()[NEMO]["system"], F["FAT32"])
        self.sound(disk.image())

    def test_nemo_capacity(self):
        # Столько секторов в томе Nemo, проверенном на Evo. Содержимое синтетическое.
        sectors = 7829104
        disk = Disk(sectors, 512, kept=24576)
        disk.load(images.make("exfat", blocks=sectors, cluster=64, kept=disk.kept))
        self.attach(NEMO, disk)
        self.wait_ready(NEMO)
        for system in (F["FAT32"], F["EXFAT"]):
            report = self.format(system, b"NEMO")
            self.assertEqual(report.total_sectors, sectors)
            if system == F["EXFAT"]:
                self.assertEqual(report.cluster_size, 32768)
