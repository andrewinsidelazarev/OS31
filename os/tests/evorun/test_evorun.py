"""Служба evorun: разбор файлов, раскладка по памяти Evo, отказы, остановка.

Здесь вместо Evo — служба на Python: память и приказы PUT, FETCH, CALL и START она исполняет сама. С настоящей OS.SPG и кодом Z80 всё то же
проверяет tests/evo/test_run.py.
"""
import hashlib
import struct
import sys
import threading
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "files"), str(HERE.parent / "wc"), str(HERE.parent / "archives"), str(HERE)]

import formatbench                                                                      # noqa: E402
import host                                                                             # noqa: E402
import test_wc                                                                          # noqa: E402
from host import ABI, Client, Module, OsError                                           # noqa: E402
from bench import CREATE, WRITE                                                         # noqa: E402
from fakes import Serial                                                                # noqa: E402
from images import make, mbr                                                            # noqa: E402
from packs import zipped                                                                # noqa: E402
from programs import PAGE, catalog, hobeta, noise, scl, spg, trd                        # noqa: E402
from test_wc import NEMO, SD, SD2, SMUC, Card, E                                        # noqa: E402

R = {name[7:]: value for name, value in ABI.items() if name.startswith("EVORUN_")}      # R["START"] — это EVORUN_START
O = {name[10:]: value for name, value in ABI.items() if name.startswith("EVO_ORDER_")}  # noqa: E741  O["PUT"] — это EVO_ORDER_PUT
WHY = {value: name[2:] for name, value in R.items() if name.startswith("E_")}
OWN = (2, *range(0xE8, 0xF0))                                                           # страницы самой OS.SPG
BLOBS = {path.stem: path.read_bytes() for path in (host.MODULES / "evorun/blobs").glob("*.bin")}
LAST, SHADOW5, SHADOW2, PACKED = 0xF7, 0xF5, 0xF6, 0xF4
MOVES, SPREAD = 0xC04, 0xC15                                                            # перенос страниц в fin_spg.asm: число и пары, сам код


def junk(page: int) -> bytes:
    return bytes([page ^ 0x5A]) * PAGE


class Evo(test_wc.Evo):
    """Та же Evo, но с памятью."""

    def __init__(self) -> None:
        self.memory = bytearray(b"".join(junk(page) for page in range(256)))
        self.version, self.calls, self.started, self.done, self.gate = 3, [], None, [], None
        super().__init__()

    def begin(self, boot: int = SD) -> None:                                            # номер сеанса не повторяется, как и у настоящей службы
        self.count = getattr(self, "count", 0) + 1
        self.number = self.count - 1
        super().begin(boot)

    def page(self, number: int) -> bytes:
        return bytes(self.memory[number * PAGE:(number + 1) * PAGE])

    def answer(self, r, data) -> tuple:
        if r.code == ABI["EVO_STATE"]:
            return 0, (self.number, self.boot, self.version, 60000), b""
        kind = r.arg[0]
        if r.code != ABI["EVO_ORDER"] or kind not in (O["PUT"], O["FETCH"], O["CALL"], O["START"]):
            return super().answer(r, data)
        if not self.number or r.arg[1] != self.number:
            return E["IO"], (ABI["EVO_E_SESSION"],), b""
        if self.gate:
            self.gate(self, kind)
        if kind in self.fail:
            codes = self.fail[kind]
            code = codes.pop(0)
            if not codes:
                del self.fail[kind]
            if code:
                return E["IO"], (code,), b""
        self.done.append(kind)
        if kind == O["PUT"]:
            page, offset = struct.unpack_from("<BH", data)
            assert page not in OWN and 1 <= len(data) - 3 <= 1020 and offset + len(data) - 3 <= PAGE, (page, offset, len(data))
            self.memory[page * PAGE + offset:page * PAGE + offset + len(data) - 3] = data[3:]
        elif kind == O["FETCH"]:
            device, sector, skip, count, page, offset = struct.unpack("<BIHHBH", data)
            assert skip < 512 and 1 <= count <= PAGE and offset < PAGE
            assert not {page, page + (offset + count - 1) // PAGE} & set(OWN)
            part = self.cards[device].bytes[sector * 512 + skip:sector * 512 + skip + count]
            assert len(part) == count
            self.memory[page * PAGE + offset:page * PAGE + offset + count] = part
        elif kind == O["CALL"]:
            *pages, address, hl, de, ix = struct.unpack("<3B4H", data)
            self.calls.append((pages, address, hl, de, ix, self.page(pages[1])))
        else:
            self.started = struct.unpack("<BHB", data)
            self.disk_then = {device: bytes(card.bytes) for device, card in self.cards.items()}
            self.end()
        return 0, (), b""


class Player(Client):
    """Тот, кто запускает игры."""

    def __init__(self, name: str = "shell", rights: str = "evorun") -> None:
        super().__init__(name, host.SERVICE, rights)
        self.link = self.open("evorun")

    def look(self, path: str) -> dict:
        _, data = self.call(self.link, R["LOOK"], data=path.encode(), room=116)
        mark, kind, problem, clock, saves, title = struct.unpack("<32sIIII68s", data)
        return dict(mark=mark, kind=kind, problem=WHY.get(problem, problem), clock=clock, saves=saves, title=title.split(b"\0")[0].decode())

    def start(self, path: str, choice: int = R["USUAL"], timeout: int = 60000, sure: int = 0) -> None:
        self.call(self.link, R["START"], choice, sure, data=path.encode(), timeout=timeout)

    def state(self) -> list:
        return self.call(self.link, R["STATE"])[0][:3]


class RunTest(test_wc.EvoFilesTest):
    def setUp(self) -> None:
        real, test_wc.Evo = test_wc.Evo, Evo                                            # стенд дисков создаёт Evo сам
        try:
            super().setUp()
        finally:
            test_wc.Evo = real
        self.service = Module("evorun")
        self.player, self.packers = Player(), []
        self.processes.append(self.player)

    def tearDown(self) -> None:
        self.assertEqual(self.service.faults(), 0, host.journal())
        self.service.stop()
        if self.packers:
            for part in (*self.processes, *self.packers):
                part.stop()
        super().tearDown()

    def forget(self) -> None:
        """Evo сбросили: в памяти снова мусор, диски отключены."""
        self.evo.end()
        self.wait(lambda: list(self.app.volumes()) == ["sys"])
        self.evo.memory[:] = b"".join(junk(page) for page in range(256))
        self.evo.started = None
        self.evo.done.clear()

    def card(self, tree: dict, device: int = SD, boot: int | None = None, kind: str = "fat16", **options) -> None:
        self.evo.cards[device] = Card(make(kind, tree, **options), device + 1)
        if boot is not None or not self.evo.number:
            self.begin(device if boot is None else boot)

    def fails(self, status: str, why: str, path: str, *args, detail: int | None = None) -> None:
        error = self.refuse_any(self.player.start, path, *args)
        self.assertEqual(host.ERRORS.get(error.status), f"OS_E_{status}")
        self.assertEqual(WHY.get(error.ret[0], error.ret[0]), why, path)
        if detail is not None:
            self.assertEqual(error.ret[1], detail)
        self.assertIsNone(self.evo.started)
        self.assertEqual(self.player.state()[0], 0)

    def pages(self, want: dict) -> None:
        """Память Evo: эти страницы такие, а остальные не тронуты."""
        for page in range(256):
            got, wanted = self.evo.page(page), bytes(want.get(page, junk(page)))
            if got != wanted:
                bad = next(i for i in range(PAGE) if got[i] != wanted[i])
                self.fail(f"страница #{page:02X}, байт #{bad:04X}: #{got[bad]:02X} вместо #{wanted[bad]:02X}")

    def over(self, page: bytes, *parts) -> bytes:
        """Страница, в которую положили части (место, данные)."""
        page = bytearray(page)
        for offset, data in parts:
            page[offset:offset + len(data)] = data
        assert len(page) == PAGE
        return bytes(page)

    # ---- SPG ----

    def test_spg(self):
        blocks = [(2, 0, noise(8192, 2)), (5, 512, noise(6912, 3)), (0, 0x2000, noise(4096, 4)), (0xDF, 0x3E00, noise(512, 5)), (0x40, 0, noise(PAGE, 6))]
        file = spg(blocks)
        for place, options in (("SD", dict(device=SD)), ("кусками", dict(device=SD, scatter=3)), ("кусками по 8 секторов", dict(device=SD, scatter=3, cluster=8)), ("Nemo", dict(device=NEMO)), ("флешка", None)):
            with self.subTest(place):
                self.forget()
                self.evo.cards.clear()
                if options:
                    self.card({"игры": {"Мой пример.SPG": file}}, boot=options["device"], **options)
                    path = "/evo/игры/Мой пример.SPG"
                else:
                    self.card({"a": b"1"})
                    self.app.put("/sys/x.spg", file)
                    path = "/sys/x.spg"
                self.evo.done.clear()
                self.player.start(path)
                self.assertEqual(self.evo.started, (LAST, SPREAD, 0))
                self.assertEqual(O["FETCH"] in self.evo.done, options is not None)
                body = self.over(self.over(junk(LAST), (0, BLOBS["spg"])), (0x1000, file[:1024]))
                self.pages({LAST: body, SHADOW2: self.over(bytes(PAGE), (0, blocks[0][2])), SHADOW5: self.over(bytes(PAGE), (512, blocks[1][2].ljust(7168, b"\0"))),
                            0: self.over(junk(0), (0x2000, blocks[2][2])), 0xDF: self.over(junk(0xDF), (0x3E00, blocks[3][2])), 0x40: blocks[4][2]})
                self.assertEqual(self.evo.calls, [])

    def test_packed_blocks(self):
        packed = [noise(1024, 1), noise(9000, 2), noise(600, 3)]
        self.card({"a.spg": spg([(0x10, 0, packed[0], 1), (5, 0x1000, packed[1], 2), (2, 0x3E00, packed[2], 1)])})
        self.player.start("/evo/a.spg")
        wide = lambda data: data.ljust(-(-len(data) // 512) * 512, b"\0")               # noqa: E731
        calls = [(pages, address, hl, de, ix) for pages, address, hl, de, ix, _ in self.evo.calls]
        self.assertEqual(calls, [([LAST, PACKED, 0x10], 0x0D00, 0x4000, 0xC000, 0), ([LAST, PACKED, SHADOW5], 0x0E00, 0, 0xD000, 0x4000),
                                 ([LAST, PACKED, SHADOW2], 0x0D00, 0x4000, 0xFE00, 0)])
        for data, (*_, page) in zip(packed, self.evo.calls):                            # в это время в странице — именно этот блок
            self.assertEqual(page[:len(wide(data))], wide(data))

    def layout(self, used: set) -> dict:
        """Куда служба должна положить своё: первые четыре — как у WC, если они свободны, остальное — в верхние свободные."""
        free = [page for page in range(256) if page not in used and page not in (*OWN, 5)]
        take = lambda wish: free.pop(free.index(wish) if wish in free else -1)          # noqa: E731
        out = {name: take(wish) for name, wish in (("last", LAST), (5, SHADOW5), (2, SHADOW2), ("packed", PACKED))}
        return out | {page: take(page) for page in OWN[1:] if page in used}

    def test_high_pages(self):
        """Программе годится любая страница — и те, где живёт OS.SPG, и те, где обычно стоит загрузчик."""
        sets = {"Turtles": (*range(0xD8, 0xEB), 2, 5, 0), "HMM2": (*range(0xE5, 0xF1), 2, 5), "одна": (0xEF,), "загрузчик": (0xF4, 0xF5, 0xF6, 0xF7, 0xE8, 2, 5), "самый верх": (*range(0xE0, 0x100), 2)}
        for name, used in sets.items():
            for pack in (0, 1, 2):
                with self.subTest(name, pack=pack):
                    self.forget()
                    self.evo.calls.clear()
                    blocks = [(page, 0, noise(PAGE, page)) if not pack else (page, 0x200, noise(512, page), pack) for page in used]
                    file = spg(blocks)
                    self.card({"a.spg": file}, boot=SD)
                    self.assertEqual(self.player.look("/evo/a.spg")["problem"], 0)
                    self.player.start("/evo/a.spg")
                    at = self.layout(set(used))
                    self.assertEqual(self.evo.started, (at["last"], SPREAD, 0))
                    last = self.evo.page(at["last"])
                    pairs = {last[MOVES + 2 + 2 * i]: last[MOVES + 1 + 2 * i] for i in range(last[MOVES])}
                    self.assertEqual(pairs, {page: at[page] for page in OWN[1:] if page in used})
                    self.assertEqual((last[4], last[0x32]), (at[2], at[5]))
                    self.assertEqual(last[0x1000:0x1400], file[:1024])
                    if pack:
                        self.assertEqual([call[0] for call in self.evo.calls], [[at["last"], at["packed"], at.get(page, page)] for page in used])
                    else:
                        want = {at.get(page, page): data for page, _, data in blocks}
                        self.pages({at["last"]: last, at[2]: bytes(PAGE), at[5]: bytes(PAGE)} | want)

    def test_no_room_for_the_loader(self):
        """Загрузчику нужны четыре страницы и ещё по одной на каждую, занятую OS.SPG."""
        outside = [page for page in range(256) if page not in OWN and page != 5]        # 246 страниц
        cases = {"впритык.spg": outside[4:], "тесно.spg": outside[3:], "свои.spg": [*outside[5:], 0xE8], "своим тесно.spg": [*outside[4:], 0xE8], "все.spg": range(256)}
        for name, used in cases.items():
            with self.subTest(name):
                self.forget()
                self.card({name: spg([(page, 0, b"x" * 512) for page in used])}, boot=SD)
                if name in ("впритык.spg", "свои.spg"):
                    self.assertEqual(self.player.look(f"/evo/{name}")["problem"], 0)
                    self.player.start(f"/evo/{name}")
                    at = self.layout(set(used))
                    self.assertEqual(self.evo.started, (at["last"], SPREAD, 0))
                    self.assertTrue(all(self.evo.page(at.get(page, page))[:512] == b"x" * 512 for page in used))
                else:
                    self.assertEqual(self.player.look(f"/evo/{name}")["problem"], "TOO_LONG")
                    self.fails("BAD_MODULE", "TOO_LONG", f"/evo/{name}")

    def test_cut_last_sector(self):  # последний сектор файла бывает неполным: чужие байты за концом файла не берутся
        file = spg([(0x10, 0, noise(1000))])[:1024 + 1000]
        self.card({"a.spg": file})
        self.player.start("/evo/a.spg")
        self.assertEqual(self.evo.page(0x10), self.over(junk(0x10), (0, noise(1000))))

    def test_256_blocks(self):
        blocks = [(i % 0xE0, i % 32 * 512, bytes([i]) * 512) for i in range(256)]
        for last in (True, False):                                                      # без отметки «последний» блоков тоже 256
            self.forget()
            self.card({"a.spg": spg(blocks, last=last)}, boot=SD)
            self.player.start("/evo/a.spg")
            for i in (0x30, 0x7F, 0xDF, 0xE0, 0xFF):                                 # первые 32 страницы получают ещё и второй блок
                page = {2: SHADOW2, 5: SHADOW5}.get(i % 0xE0, i % 0xE0)
                self.assertEqual(self.evo.page(page)[i % 32 * 512:][:512], bytes([i]) * 512)

    def test_bad_spg(self):
        good = [(0x10, 0, noise(1024))]
        change = lambda at, value: (lambda f: f[:at] + bytes([value]) + f[at + 1:])(spg(good))                   # noqa: E731
        cases = {"KIND": [b"", b"x" * 3000, spg(good)[:1000], change(0x25, 0)], "OLD_SPG": [change(0x2C, v) for v in (0, 1, 2)], "NEW_SPG": [change(0x2C, v) for v in (3, 0x11, 0xFF)],
                 "BROKEN": [spg(good)[:-512], spg(good)[:1024], change(0x101, 0xC1), change(0x100, 0x9F), spg(good)[:1024 + 512]]}
        tree = {f"{why}{i}.spg": file for why, files in cases.items() for i, file in enumerate(files)}
        self.card(tree)
        for name in tree:
            why = name.rstrip("0123456789.spg")
            with self.subTest(name):
                self.assertEqual(self.player.look(f"/evo/{name}")["problem"], why)
                self.fails("BAD_MODULE", why, f"/evo/{name}")
        self.pages({})

    # ---- hobeta ----

    def test_hobeta(self):
        cases = [(0x6000, 100), (0x6000, 0x9FFF), (0x7F00, 0x200), (0x8000, 0x4000), (0xBFFF, 2), (0xC000, 0x3FFF), (0xF000, 0x3000), (0xFFFF, 1), (0x9C40, 3000)]
        for start, size in cases:
            with self.subTest(start=hex(start), size=size):
                self.forget()
                code = noise(size, start)
                self.card({"g.$C": hobeta(start, code)}, boot=SD, scatter=size)
                self.player.start("/evo/g.$C")
                self.assertEqual(self.evo.started, (LAST, 0, 1))
                memory = bytearray(junk(5) + bytes(PAGE) + junk(0))
                memory[start - 0x4000:start - 0x4000 + size] = code[:0x10000 - start]
                want = self.over(junk(LAST), (0, BLOBS["hob"][:2] + struct.pack("<H", start) + BLOBS["hob"][4:]))
                self.pages({5: memory[:PAGE], SHADOW2: memory[PAGE:2 * PAGE], 0: memory[2 * PAGE:3 * PAGE], LAST: want})

    def test_bad_hobeta(self):
        self.card({"long.$C": hobeta(0x6000, bytes(0xA000)), "low.$c": hobeta(0x5FFF, bytes(10)), "short.$C": hobeta(0x6000, b""), "none.$C": b""})
        for name, why in (("long.$C", "TOO_LONG"), ("low.$c", "TOO_LOW"), ("short.$C", "KIND"), ("none.$C", "KIND")):
            self.fails("BAD_MODULE", why, f"/evo/{name}")

    # ---- Дискеты ----

    def module(self, drive: int, name: bytes, by_blocks: int = 1) -> bytes:
        module = bytearray(BLOBS["mod"].ljust(8192, b"\0"))
        module[8:14] = bytes([drive, 0xFF, 0xFF, 0xFF, by_blocks, by_blocks])
        module[0x20:0x60] = name.ljust(16) + b"\xFF" * 48
        return bytes(module)

    def disk_pages(self, drive: int, name: bytes, choice=(0, 0, 0, 1), **more) -> dict:
        want = {0xFF: BLOBS["emu"], 0xFE: self.over(junk(0xFE), (0, self.module(drive, name, **more))),
                LAST: self.over(junk(LAST), (0, BLOBS["img"][:2] + bytes(choice) + BLOBS["img"][6:]))}
        return want | ({7: BLOBS["qc"].ljust(PAGE, b"\0")} if choice[0] == 0 else {})

    def sectors(self, path: str) -> list:
        reader = self.program("files disk")
        number, _ = reader.open_file(path)
        pieces, _ = reader.where(number)
        reader.close_file(number)
        return [first + i for first, count in pieces for i in range(count)]

    def test_trd_on_evo_disks(self):
        file = trd()
        for device, drive, name in ((SD, 3, "evo"), (NEMO, 1, "evo-nemo1"), (NEMO + 1, 2, "evo-nemo2"), (SD2, 8, "evo-sd2")):
            with self.subTest(name):
                self.forget()
                self.evo.cards.clear()
                if device != SD:
                    self.card({"boot": b""}, boot=SD)
                self.card({"Ниндзя черепашки.trd": file}, device, boot=SD, scatter=device + 1)
                path = f"/{name}/Ниндзя черепашки.trd"
                self.wait(lambda: name in self.app.volumes())
                self.assertEqual(self.player.look(path)["saves"], 1)
                sectors = self.sectors(path)
                self.assertEqual(len(sectors), 1280)
                self.evo.done.clear()
                self.player.start(path)
                table = b"".join(struct.pack("<I", sector) for sector in sectors).ljust(8192, b"\xFF")
                self.pages(self.disk_pages(drive, "Ниндзя черепашки".encode("cp866")) | {0xFC: self.over(junk(0xFC), (0, table))})
                self.assertEqual([call[:5] for call in self.evo.calls[-1:]], [([0xFF, 5, 0], 0, 0, 0, 0)])
                self.assertEqual((self.evo.started, self.evo.done.count(O["FETCH"])), ((LAST, 0, 1), 0))

    def test_trd_in_a_partition(self):  # номера секторов — от начала диска, а не раздела
        image = bytes(mbr(70000, [(6, 63, make("fat16", {"a.trd": trd(8192)})), (6, 63 + 32768, make("fat16", {"b.trd": trd(8192, seed=2)}))]))
        self.evo.cards[SD] = Card(image)
        self.begin()
        for path, seed in (("/evo/a.trd", 1), ("/evo-p2/b.trd", 2)):
            self.forget()
            self.begin()
            self.wait(lambda: "evo-p2" in self.app.volumes())
            self.player.start(path)
            sectors = struct.unpack_from("<16I", self.evo.page(0xFC))
            self.assertEqual(b"".join(image[s * 512:s * 512 + 512] for s in sectors), trd(8192, seed=seed))
            self.assertEqual(self.evo.page(0xFE)[8], 3)

    def test_byte_addressed_card(self):
        card = Card(make("fat16", {"a.trd": trd(8192)}))
        card.info = bytes([1, 0]) + card.info[2:]
        self.evo.cards[SD] = card
        self.begin()
        self.player.start("/evo/a.trd")
        self.assertEqual(self.evo.page(0xFE)[:8192], self.module(3, b"a.trd", 0))

    def test_big_trd(self):  # в таблицу входит 1 МБ; остаток не нужен никому
        self.card({"a.trd": trd(1200 * 1024)}, scatter=5)
        sectors = self.sectors("/evo/a.trd")
        self.player.start("/evo/a.trd")
        self.assertEqual(self.evo.page(0xFC), self.over(junk(0xFC), (0, struct.pack("<2048I", *sectors[:2048]))))

    def test_trd_in_memory(self):
        """Диски, до которых виртуальный дисковод сам не доберётся: SMUC и всё, что не на Evo."""
        for size in (640 * 1024, 100 * 1024 + 7, 700 * 1024):
            with self.subTest(size):
                file = trd(size)
                self.forget()
                self.card({"a.trd": file}, SMUC, boot=SMUC)
                self.assertEqual(self.player.look("/evo/a.trd")["saves"], 0)
                self.player.start("/evo/a.trd")
                self.check_memory_disk(file[:640 * 1024], b"a.trd")
        self.forget()
        self.app.put("/sys/b.trd", trd(200000))
        self.card({"a": b""}, boot=SD)
        self.assertEqual(self.player.look("/sys/b.trd")["saves"], 0)
        self.player.start("/sys/b.trd")
        self.check_memory_disk(trd(200000), b"b.trd")

    def test_game_in_an_archive(self):
        """Игра запускается прямо из архива. На диске Evo её байтов нет, поэтому сама Evo прочесть её не может: всё посылает ОС."""
        blocks, disk = [(2, 0, noise(8192, 2)), (0x40, 0, noise(PAGE, 6))], trd(200000)
        file = spg(blocks)
        self.packers = [Module("archives"), Module("formats"), formatbench.Runner("zip")]
        self.card({"games.zip": zipped({"Мой пример.spg": file, "b.trd": disk})} | formatbench.tree("zip"))
        self.wait(lambda: "b.trd" in self.listed("/evo/games.zip"))
        self.evo.done.clear()
        self.player.start("/evo/games.zip/Мой пример.spg")
        self.assertEqual(self.evo.started, (LAST, SPREAD, 0))
        self.assertNotIn(O["FETCH"], self.evo.done)
        self.pages({LAST: self.over(self.over(junk(LAST), (0, BLOBS["spg"])), (0x1000, file[:1024])), SHADOW2: self.over(bytes(PAGE), (0, blocks[0][2])), SHADOW5: bytes(PAGE),
                    0x40: blocks[1][2]})
        self.forget()
        self.begin(SD)
        self.wait(lambda: "b.trd" in self.listed("/evo/games.zip"))
        self.assertEqual(self.player.look("/evo/games.zip/b.trd")["saves"], 0)
        self.player.start("/evo/games.zip/b.trd")
        self.check_memory_disk(disk, b"b.trd")

    def listed(self, path: str) -> dict:
        try:
            return self.app.list(path)
        except host.OsError:
            return {}

    def check_memory_disk(self, disk: bytes, name: bytes, by_blocks: int = 1) -> None:
        whole = bytearray(b"".join(junk(page) for page in range(0xC0, 0xE8)))
        whole[:len(disk)] = disk
        self.pages(self.disk_pages(5, name, by_blocks=by_blocks) | {0xC0 + i: whole[i * PAGE:(i + 1) * PAGE] for i in range(40)})

    def test_scl(self):
        many = [(b"f%03d    " % i, 1 + i * 7 % 33) for i in range(127)]
        cases = {"one": [(b"boot    ", 1)], "three": [(b"boot    ", 20), (b"\1amed   ", 255), (b"data    ", 100)], "full": many, "128": [(b"f%03d    " % i, 1) for i in range(128)],
                 "too big": [(b"big%d    " % i, 255) for i in range(10)], "empty file": [(b"none    ", 0), (b"boot    ", 3)]}
        for name, files in cases.items():
            with self.subTest(name):
                file = scl(files)
                self.forget()
                self.card({"Пакет.scl": file}, boot=SD, scatter=1)
                self.player.start("/evo/Пакет.scl")
                memory = bytearray(b"".join(junk(page) for page in range(0xC0, 0xE8)))
                memory[:0x900] = catalog(file)
                data = file[9 + 14 * file[8]:][:640 * 1024 - 4096]
                memory[4096:4096 + len(data)] = data
                self.check_memory_disk(bytes(memory), "Пакет.scl".encode("cp866"))

    def test_scl_is_told_by_its_contents(self):
        self.card({"a.trd": scl([(b"boot    ", 3)]), "b.scl": trd(8192)})
        self.assertEqual((self.player.look("/evo/a.trd")["kind"], self.player.look("/evo/b.scl")["kind"]), (R["SCL"], R["TRD"]))
        self.player.start("/evo/a.trd")
        self.assertEqual(self.evo.page(0xFE)[8], 5)

    def test_bad_disks(self):
        disk, pack = trd(8192), scl([(b"boot    ", 3)])
        no_marks = bytearray(disk)
        no_marks[0x8E3] = no_marks[0x8E7] = 0
        self.card({"short.trd": disk[:2303], "alien.trd": bytes(no_marks), "none.scl": b"", "zero.scl": pack[:8] + b"\0" + pack[9:], "many.scl": pack[:8] + b"\x81" + pack[9:] + bytes(9000),
                   "cut.scl": pack[:23], "sign.scl": pack[:8], "tail.scl": pack[:23 + 3 * 256 - 1], "whole.scl": pack[:23 + 3 * 256]})
        self.assertEqual(self.player.look("/evo/whole.scl")["problem"], 0)              # без суммы в конце — не беда, все данные на месте
        for name, why in (("short.trd", "KIND"), ("alien.trd", "KIND"), ("none.scl", "KIND"), ("zero.scl", "BROKEN"), ("many.scl", "BROKEN"), ("tail.scl", "BROKEN"), ("cut.scl", "BROKEN"), ("sign.scl", "BROKEN")):
            self.fails("BAD_MODULE", why, f"/evo/{name}")
        self.pages({})

    def test_choice(self):
        self.card({"a.trd": trd(8192)})
        for choice in ((0, 0, 0, 0), (1, 3, 1, 3), (2, 1, 0, 2)):
            self.forget()
            self.begin()
            self.player.start("/evo/a.trd", int.from_bytes(bytes(choice), "little"))
            want = self.disk_pages(3, b"a.trd", choice)
            for page in (0xFF, 0xFE, LAST, 7):
                self.assertEqual(self.evo.page(page), want.get(page, junk(page)), hex(page))
        self.forget()
        self.begin()
        for choice in (0x01000003, 0x01000400, 0x01020000, 0x04000000, 0xFFFFFFFF):
            self.refuse("BAD_VALUE", self.player.start, "/evo/a.trd", choice)
        self.assertEqual(R["USUAL"], 0x01000000)

    # ---- Что это за файл ----

    def test_look(self):
        files = {"a.spg": spg([(0x10, 0, noise(9000))], "Тетрис 2 ё".encode("cp866"), clock=2), "b.$c": hobeta(0x6000, noise(500), name="Игра".encode("cp866").ljust(8)),
                 "c.TRD": trd(label="ДИСК 1".encode("cp866")), "d.scl": scl([(b"boot    ", 40)]), "e.txt": b"text", "f": b"", "g.spg": spg([(0x10, 0, noise(500))], b"\0" * 32, clock=3)}
        self.card(files)
        want = {"a.spg": ("SPG", "Тетрис 2 ё", 2, 0), "b.$c": ("HOBETA", "Игра", 0, 0), "c.TRD": ("TRD", "ДИСК 1", 0, 1), "d.scl": ("SCL", "", 0, 0), "g.spg": ("SPG", "", 2, 0)}
        for name, (kind, title, clock, saves) in want.items():
            about, file = self.player.look(f"/evo/{name}"), files[name]
            self.assertEqual((about["kind"], about["title"], about["clock"], about["saves"], about["problem"]), (R[kind], title, clock, saves, 0), name)
            parts = file[:2304] if kind == "TRD" else file[:4096] + file[-4096:]
            self.assertEqual(about["mark"], hashlib.sha256(struct.pack("<Q", len(file)) + parts).digest(), name)
        for name in ("e.txt", "f"):
            self.assertEqual({key: self.player.look(f"/evo/{name}")[key] for key in ("kind", "problem")}, dict(kind=0, problem="KIND"))
            self.fails("BAD_MODULE", "KIND", f"/evo/{name}")
        for path, status in (("/evo/none.spg", "NOT_FOUND"), ("/nothing/a.spg", "NOT_FOUND"), ("/evo", "BAD_VALUE")):
            error = self.refuse_any(self.player.look, path)
            self.assertEqual(error.ret[0], R["E_FILE"], path)
        self.assertEqual(self.evo.done, [])

    def refuse_any(self, function, *args) -> OsError:
        with self.assertRaises(OsError) as caught:
            function(*args)
        return caught.exception

    def test_mark_of_a_disk_survives_the_saves_of_the_game(self):
        file = bytearray(trd())
        self.card({"a.trd": bytes(file)})
        before = self.player.look("/evo/a.trd")["mark"]
        number, _ = self.app.open_file("/evo/a.trd", test_wc.WRITE)
        self.app.write(number, 300000, b"score")
        self.app.close_file(number)
        self.assertEqual(self.player.look("/evo/a.trd")["mark"], before)

    def test_link_to_a_game(self):  # ярлык на рабочем столе — ссылка, а файл всё равно на диске Evo
        self.card({"a.trd": trd(8192)})
        self.app.link("/sys/Игра.trd", "/evo/a.trd")
        self.app.link("/sys/Без имени", "/evo/a.trd")
        for path in ("/sys/Игра.trd", "/sys/Без имени"):
            self.assertEqual((self.player.look(path)["kind"], self.player.look(path)["saves"]), (R["TRD"], 1))
        self.player.start("/sys/Игра.trd")
        self.assertEqual(self.evo.page(0xFE)[8], 3)

    # ---- Отказы ----

    def test_no_evo(self):
        self.app.put("/sys/a.spg", spg([(0x10, 0, noise(500))]))
        self.assertEqual(self.player.look("/sys/a.spg")["problem"], 0)
        self.fails("NO_MEDIA", "NO_EVO", "/sys/a.spg")
        self.card({"a": b""})
        self.evo.version = 2
        self.evo.reset()
        self.wait(lambda: "evo" in self.app.volumes())
        self.fails("ABSENT", "OLD_AGENT", "/sys/a.spg")

    def test_evo_gone_while_loading(self):
        self.app.put("/sys/a.spg", spg([(0x10, 0, noise(9000))]))
        self.card({"a": b""})
        self.evo.gate = lambda evo, kind: evo.end() if len(evo.done) == 5 else None
        self.evo.done.clear()
        # этот приказ ещё исполнен, следующий — уже нет
        self.fails("NO_MEDIA", "NO_EVO", "/sys/a.spg")

    def test_orders_that_fail(self):
        self.card({"a.spg": spg([(0x10, 0, noise(9000))])}, scatter=1)
        silent, memory, late = ABI["EVO_E_SD_SILENT"], ABI["EVO_E_ORDER"], ABI["EVO_E_TIMEOUT"]
        self.evo.fail = {O["FETCH"]: [0, silent, silent, 0, silent]}
        self.player.start("/evo/a.spg")                                                 # карта запнулась, но прочиталась
        self.assertEqual(self.evo.page(0x10)[:9000], noise(9000))
        for order, codes, code, status in (("FETCH", [0, silent, silent, silent], silent, "IO"), ("FETCH", [late], late, "IO"), ("PUT", [0, memory], memory, "IO"), ("START", [memory], memory, "IO")):
            with self.subTest(order=order, code=code):
                self.forget()
                self.begin()
                self.evo.fail = {O[order]: list(codes)}
                self.fails(status, "ORDER", "/evo/a.spg", detail=code)
                self.assertEqual(self.evo.fail, {})

    def test_unsaved_disk(self):
        """Диск не принял последнее записанное: игра даже не грузится. Согласились это потерять — запускается."""
        self.card({"a.spg": spg([(0x10, 0, noise(9000))])}, scatter=1)
        self.pending_sync()
        self.evo.broken = {SD}
        for sure in (0, 0, 1):                                                          # и со второго раза без спроса не запускается
            self.evo.done.clear()
            if sure:
                self.player.start("/evo/a.spg", sure=1)
                self.assertIsNotNone(self.evo.started)
                continue
            self.fails("IO", "DISK", "/evo/a.spg", detail=list(self.app.volumes()).index("evo"))
            self.assertNotIn(O["FETCH"], self.evo.done)
            self.assertIsNone(self.evo.started)

    def test_card_changed(self):
        self.card({"a.spg": spg([(0x10, 0, noise(9000))])})
        self.assertEqual(self.player.look("/evo/a.spg")["problem"], 0)
        self.evo.insert(SD, Card(make("fat16", {"b": b"2"}), 9))
        error = self.refuse_any(self.player.start, "/evo/a.spg")
        self.assertEqual(error.ret[0], R["E_FILE"])
        self.assertNotIn(O["FETCH"], self.evo.done)

    def test_file_lost(self):
        self.card({"a": b""})
        self.fails("NOT_FOUND", "FILE", "/evo/none.trd")
        self.fails("NO_MEDIA", "FILE", "/evo-nemo1/a.trd")

    def test_rights_and_requests(self):
        stranger = Player("stranger", "files")
        self.processes.append(stranger)
        self.refuse("DENIED", stranger.look, "/evo/a")
        self.refuse("DENIED", stranger.state)
        for path in ("", "a.spg"):
            self.refuse("BAD_VALUE", self.player.start, path)
        self.refuse("BAD_VALUE", self.player.call, self.player.link, R["LOOK"], data=b"/\xFF\xFE")
        self.refuse("BAD_VALUE", self.player.call, self.player.link, R["LOOK"], data=b"/" + b"a" * 1100)
        self.refuse("NO_OPERATION", self.player.call, self.player.link, 77)

    # ---- Команда run в консоли ----

    def test_console(self):
        self.card({"Игра 1.trd": trd(8192, "ДИСК".encode("cp866")), "a.scl": scl([(b"boot    ", 3)]), "b.spg": spg([(0x10, 0, noise(500))]), "bad.spg": b"x"})
        serial = Serial()
        console = Module("console")
        try:
            serial.wait("os31> ")

            def run(line: str) -> str:
                serial.type(line + "\r")
                serial.wait(line + "\n")
                return serial.wait("os31> ")
            leave = "The Evo goes to it; its Reset button brings the OS back.\n"
            lost = "This disk is copied to the memory of the Evo: what the game saves is lost at Reset.\n"
            for line, shown in (("run /evo/bad.spg", "Failed: this is not a ZX Evolution program.\n"), ("run /evo/none.trd", "Failed: not found.\n"),
                                ('run "/evo/Игра 1.trd" fast', 'What is "fast"? Known words: help run\n'),
                                ("run /evo/b.spg 7", 'Only disk images (TRD, SCL) can be started in different ways. This one: run "/evo/b.spg"\n')):
                self.assertEqual(run(line), shown)
            self.assertIsNone(self.evo.started)
            self.assertEqual(run('run "/evo/Игра 1.trd" trdos 7 cache 512'), f"Loading ДИСК. {leave}Started.\n")
            self.assertEqual(self.evo.page(LAST)[2:6], bytes([1, 1, 1, 0]))
            self.assertEqual(run("run /sys/a.scl"), "Failed: not found.\n")
            self.forget()
            self.begin()
            self.assertEqual(run("run /evo/a.scl"), f"Loading. {leave}{lost}Started.\n")
            self.assertEqual(self.evo.page(LAST)[2:6], bytes([0, 0, 0, 1]))
            self.evo.end()
            self.wait(lambda: list(self.app.volumes()) == ["sys"])
            self.app.put("/sys/c.spg", spg([(0x10, 0, noise(500))]))
            self.assertEqual(run("run /sys/c.spg"), f"Loading TEST. {leave}Failed: ZX Evolution is not connected.\n")
            self.assertEqual(console.faults(), 0)
        finally:
            console.stop()
            serial.stop()

    # ---- Ход загрузки ----

    def begin_slow(self, stop_at: int):
        """Запустить в стороне и остановиться на приказе stop_at."""
        self.app.put("/sys/a.spg", spg([(0x10 + i, 0, noise(PAGE, i)) for i in range(4)]))
        self.card({"a": b""})
        self.evo.done.clear()
        came, go, out = threading.Event(), threading.Event(), []

        def gate(evo, kind):
            if len(evo.done) == stop_at:
                came.set()
                go.wait(20)

        self.evo.gate = gate

        def run():
            try:
                self.player.start("/sys/a.spg")
                out.append(None)
            except OsError as error:
                out.append(error)
        thread = threading.Thread(target=run)
        thread.start()
        self.assertTrue(came.wait(20))
        return go, thread, out

    def test_progress_and_busy(self):
        other = Player("other")
        self.processes.append(other)
        self.assertEqual(other.state(), [0, 0, 0])
        go, thread, out = self.begin_slow(60)
        going, done, total = other.state()
        self.assertEqual((going, total), (1, -(-(4096 + 1024 + 2 * PAGE + 4 * PAGE) // 1024)))
        self.assertTrue(50 < done < 61, done)
        error = self.refuse("BUSY", other.start, "/sys/a.spg")
        self.assertEqual(error.ret[0], 0)
        self.assertEqual(self.evo.memory[0x10 * PAGE + 100], noise(PAGE, 0)[100])
        go.set()
        thread.join()
        self.assertEqual(out, [None])
        self.assertEqual(self.evo.page(0x13), noise(PAGE, 3))
        self.assertEqual(other.state()[0], 0)

    def test_stop(self):
        other = Player("other")
        self.processes.append(other)
        other.call(other.link, R["STOP"])                                               # нечего останавливать
        system = self.program("disk", kind=host.SERVICE)
        go, thread, out = self.begin_slow(20)
        self.refuse("BUSY", system.do, "GUARD", ABI["FILES_GUARD_TAKE"], ABI["FILES_BUSY_RESTART"])
        other.call(other.link, R["STOP"])
        go.set()
        thread.join()
        self.assertEqual((host.ERRORS.get(out[0].status), out[0].ret[0]), ("OS_E_STOPPED", 0))
        self.assertEqual((len(self.evo.done), self.evo.started, other.state()[0]), (21, None, 0))
        system.do("GUARD", ABI["FILES_GUARD_TAKE"], ABI["FILES_BUSY_RESTART"])
        system.do("GUARD", ABI["FILES_GUARD_DROP"])
        self.evo.gate = None
        self.player.start("/sys/a.spg")                                                 # прежняя остановка новому запуску не мешает
        self.assertEqual(self.evo.started, (LAST, SPREAD, 0))

    def test_client_gave_up(self):
        self.app.put("/sys/a.spg", spg([(0x10, 0, noise(PAGE))]))
        self.card({"a": b""})
        self.evo.done.clear()
        came, gate = threading.Event(), threading.Event()
        self.evo.gate = lambda evo, kind: (came.set(), gate.wait(20)) if len(evo.done) == 20 else None
        thread = threading.Thread(target=lambda: self.refuse("TIMEOUT", self.player.start, "/sys/a.spg", timeout=1000))
        thread.start()
        self.assertTrue(came.wait(20))                                                  # 21-й приказ уже у Evo
        test_wc.advance(1500)
        thread.join()
        gate.set()
        self.wait(lambda: self.player.state()[0] == 0)
        self.assertEqual((len(self.evo.done), self.evo.started), (21, None))

    def test_written_files_are_saved_first(self):
        """Что ОС записала на карту Evo, должно лежать на ней до того, как Evo уйдёт."""
        self.card({"a.spg": spg([(0x10, 0, noise(500))])})
        self.app.put("/evo/новый", noise(5000))
        number, _ = self.app.open_file("/evo/журнал", WRITE | CREATE)                   # а этот ещё пишут: сам он лёг бы на карту позже
        self.app.write(number, 0, noise(3000, 9))
        self.assertEqual(self.player.look("/evo/a.spg")["kind"], R["SPG"])
        for sure in (0, 1):
            self.refuse("BUSY", self.player.start, "/evo/a.spg", sure=sure)
            self.assertEqual(self.evo.done, [])
            self.assertIsNone(self.evo.started)
        self.app.close_file(number)
        self.player.start("/evo/a.spg")
        report = self.sound(self.evo.disk_then[SD][:32768 * 512])
        self.assertEqual((report.files()["/новый"], report.files()["/журнал"]), (noise(5000), noise(3000, 9)))


if __name__ == "__main__":
    unittest.main()
