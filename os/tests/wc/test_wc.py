"""Диски Evo как тома ОС и запуск WC: службы evodisk, files и wc вместе, а вместо Evo — служба evo на Python.

Настоящую программу OS.SPG и настоящую службу evo проверяют tests/evo и плата (evoboard.py).
"""
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "files")]

import host                                                                             # noqa: E402
import images                                                                           # noqa: E402
from bench import CREATE, E, F, READ, WRITE, App, Client, Disk, FilesTest, Module, OsError, advance  # noqa: E402,F401
from host import ABI, Service                                                           # noqa: E402
from images import File, make, mbr                                                      # noqa: E402
from test_read import noise                                                             # noqa: E402

SD, NEMO, SMUC, SD2 = ABI["EVO_SD"], ABI["EVO_NEMO_MASTER"], ABI["EVO_SMUC_MASTER"], ABI["EVO_SD2"]
VOLUMES = ["evo-sd1", "evo-sd2", "evo-nemo1", "evo-nemo2", "evo-smuc1", "evo-smuc2"]
DEVICES = [SD, SD2, NEMO, ABI["EVO_NEMO_SLAVE"], SMUC, ABI["EVO_SMUC_SLAVE"]]          # все шесть мест для дисков Evo


class Card:
    """Карта SD: секторы и номер, по которому её узнают."""

    def __init__(self, image: bytes, serial: int = 1) -> None:
        size = -(-len(image) // (512 << 10)) or 1
        self.bytes = bytearray(image.ljust(size * (512 << 10), b"\0"))
        csd = bytearray(16)
        csd[0] = 0x40
        csd[7:10] = (size - 1).to_bytes(3, "big")
        self.info = bytes([1, 1]) + bytes(csd) + b"\x03SDTEST\x10" + struct.pack(">I", serial) + bytes(4)


class Evo(Service):
    """Служба evo: сеансы, диски и приказы."""

    def __init__(self) -> None:
        self.number, self.boot, self.cards = 0, SD, {}
        self.loose = set()                                                              # сюда вставили карту, и её ещё не включали
        self.watchers, self.log, self.orders = [], [], []
        self.broken = set()                                                             # эти устройства не сохраняют записанное
        self.fail = {}                                                                  # код вызова → итог Evo для ближайшего такого
        self.wc = None
        self.before = {}                                                                # код приказа → функция: случится перед ним
        super().__init__("evo", "evo", self.answer)

    def begin(self, boot: int = SD) -> None:
        self.number, self.boot = self.number + 1 if self.number else 1, boot
        self.last = self.number
        self.tell()

    def end(self) -> None:
        self.last, self.number = self.number, 0
        self.tell()

    def reset(self, boot: int = SD) -> None:
        last = self.last
        self.end()
        self.number = last
        self.begin(boot)

    def insert(self, device: int, card: Card) -> None:
        """Сменить карту на ходу."""
        self.cards[device] = card
        self.loose.add(device)

    def tell(self) -> None:
        for port in self.watchers:
            self.post(port, ABI["EVO_CHANGED"], self.number, self.boot)

    def answer(self, r, data) -> tuple:
        code, arg = r.code, list(r.arg)
        if code == ABI["EVO_STATE"]:
            return 0, (self.number, self.boot, 0x0100, 60000), b""
        if code == ABI["EVO_WATCH"]:
            self.watchers.append(r.passed)
            return 0, (), b""
        bad = lambda result: (E["IO"], (result,), b"")                                  # noqa: E731
        if (wanted := arg[1] if code == ABI["EVO_ORDER"] else arg[3]) and wanted != self.number or not self.number:
            return bad(ABI["EVO_E_SESSION"])
        kind = arg[0] if code == ABI["EVO_ORDER"] else code
        device = arg[0] if code != ABI["EVO_ORDER"] else data[0]
        if device in self.loose:                                                        # OS.SPG получает отказ и включает карту заново
            self.loose.remove(device)
            return bad(ABI["EVO_E_SD_ANSWER"])
        if kind in self.before:                                                         # приказ опоздал: Evo уже в другом сеансе
            self.before.pop(kind)()
            if wanted and wanted != self.number:
                return bad(ABI["EVO_E_SESSION"])
        if kind in self.fail:
            return bad(self.fail.pop(kind))
        if code in (ABI["EVO_READ"], ABI["EVO_WRITE"], ABI["EVO_STORE"]):
            card = self.cards.get(arg[0])
            if card is None:
                return bad(ABI["EVO_E_SD_SILENT"])
            place = slice(arg[1] * 512, (arg[1] + arg[2]) * 512)
            self.log.append((code, *arg[:3]))
            if code == ABI["EVO_READ"]:
                return 0, (), bytes(card.bytes[place])
            card.bytes[place] = data
            return 0, (), b""
        self.orders.append((kind, data))
        if kind == ABI["EVO_ORDER_INFO"]:
            card = self.cards.get(data[0])
            return (0, (), card.info) if card else bad(ABI["EVO_E_NO_DEVICE"] if data[0] not in (SD, SD2) else ABI["EVO_E_SD_SILENT"])
        if kind == ABI["EVO_ORDER_SYNC"]:
            return bad(ABI["EVO_E_SD_SILENT"]) if data[0] in self.broken else (0, (), b"")
        if kind == ABI["EVO_ORDER_RUN_WC"]:
            device, count = data[0], data[1]
            assert len(data) == 2 + 6 * count and 1 <= count <= 170
            card, self.wc = self.cards[device], b""
            for at in range(2, len(data), 6):
                block, blocks = struct.unpack_from("<IH", data, at)
                self.wc += card.bytes[block * 512:(block + blocks) * 512]
            self.last, self.number = self.number, 0
            self.tell()
            return 0, (), b""
        return bad(ABI["EVO_E_ORDER"])


class EvoFilesTest(FilesTest):
    """Служба files, служба evodisk, а Evo ещё не включена."""
    writable = True

    def start(self) -> None:
        self.evo = Evo()
        self.settings = Service("settings", "settings", lambda r, d: (0, (), b"yes") if self.writable and d == b"evodisk.write" else (E["NOT_FOUND"], (), b""))
        for name in ("evodisk", "wc"):                                                  # объявить их интерфейсы: порядок запуска не важен
            for line in (host.MODULES / name / "module.txt").read_text(encoding="utf-8").splitlines():
                if line.startswith("provides "):
                    host.host().host_declare(line.split()[1].encode())
        super().start()
        self.evodisk = Module("evodisk")

    def tearDown(self) -> None:
        if not self.evodisk.stopped:
            self.assertEqual(self.evodisk.faults(), 0, host.journal())
            self.evodisk.stop()
        self.evo.stop()
        self.settings.stop()
        super().tearDown()

    def wait(self, what, *args):
        """Дождаться: другие потоки работают сами по себе."""
        for _ in range(500):
            if what(*args):
                return
            time.sleep(0.004)
        self.fail("не дождались")

    def pending_sync(self, port: str = "block.evo.sd"):
        """На диске осталась запись, требующая SYNC, но открытых файлов уже нет.
        На модели через evodisk записываем тот же сектор без изменений."""
        writer = self.program("disk")
        block = writer.open(port)
        writer.call(block, ABI["BLOCK_INFO"], room=48)
        sector = writer.call(block, ABI["BLOCK_READ"], 0, 0, room=512)[1]
        writer.call(block, ABI["BLOCK_WRITE"], 0, 0, data=sector)

    def begin(self, boot: int = SD) -> None:
        self.evo.begin(boot)
        self.wait(lambda: self.app.volumes().get("evo", {"state": F["VOLUME_UNKNOWN"]})["state"] != F["VOLUME_UNKNOWN"])

    def settle(self) -> None:
        """Дождаться, пока служба evodisk посмотрит на все диски: непроверенных не осталось, а про диски IDE, которых
        нет, служба files уже не знает."""
        there = {"evo-nemo1": NEMO, "evo-nemo2": ABI["EVO_NEMO_SLAVE"], "evo-smuc1": SMUC, "evo-smuc2": ABI["EVO_SMUC_SLAVE"]}
        def done() -> bool:
            volumes = self.app.volumes()
            return (all(v["state"] != F["VOLUME_UNKNOWN"] for v in volumes.values()) and
                    all(name not in volumes for name, device in there.items() if device not in self.evo.cards and device != self.evo.boot))
        self.wait(done)

    def look(self) -> None:
        """Время, за которое служба evodisk заглядывает в гнёзда карт (sd_look_ms)."""
        advance(11000)


class DisksTest(EvoFilesTest):
    def test_volumes_of_evo(self):
        self.assertEqual(list(self.app.volumes()), ["sys"])
        self.evo.cards = {SD: Card(make("fat32", {"a": noise(9000)}, label="BOOT")), SD2: Card(make("exfat", {"b": b"2"}), 2)}
        self.begin()
        self.settle()
        volumes = self.app.volumes()
        # Служба сама посмотрела на все шесть дисков: карты прочитаны, а дисков IDE, которых нет, нет и в списке
        self.assertEqual(list(volumes), ["sys", "evo", "evo-sd2"])
        self.assertEqual((volumes["evo"]["label"], volumes["evo"]["device"]), ("BOOT", "SDTEST"))
        self.assertEqual([v["state"] for v in volumes.values()], [F["VOLUME_READY"]] * 3)
        self.assertEqual({o[1] for o in self.evo.orders}, {bytes([device]) for device in DEVICES})   # спросили каждый
        self.assertEqual((self.app.get("/evo/a"), self.app.get("/evo-sd2/b")), (noise(9000), b"2"))
        self.refuse("NOT_FOUND", self.app.list, "/evo-nemo1")

    def test_only_disks_that_are_there(self):
        """Какие диски есть: карта и диск IDE на месте — их тома открыты; пустое гнездо SD — диск без носителя; дисков
        IDE, которых нет, в списке нет вовсе."""
        self.evo.cards = {SD: Card(make("fat16", {"a": b"1"})), NEMO: Card(make("fat32", {"n": b"3"}), 3)}
        self.begin()
        self.settle()
        volumes = self.app.volumes()
        self.assertEqual({name: v["state"] for name, v in volumes.items()},
                         {"sys": F["VOLUME_READY"], "evo": F["VOLUME_READY"], "evo-sd2": F["VOLUME_EMPTY"], "evo-nemo1": F["VOLUME_READY"]})
        self.assertEqual(self.app.get("/evo-nemo1/n"), b"3")
        orders = len(self.evo.orders)
        advance(60000)                                                                  # диски IDE больше не спрашивают
        time.sleep(0.1)
        self.assertEqual({o[1] for o in self.evo.orders[orders:]} - {bytes([SD]), bytes([SD2])}, set())

    def test_card_put_in_and_taken_out(self):
        """В гнёзда карт служба заглядывает сама: карту вставили — её том открыт, вынули — закрыт. К диску при этом
        никто не обращался."""
        self.evo.cards = {SD: Card(make("fat16", {"a": b"1"}))}
        self.begin()
        self.settle()
        self.assertEqual(self.app.volumes()["evo-sd2"]["state"], F["VOLUME_EMPTY"])
        self.evo.cards[SD2] = Card(make("fat16", {"b": b"2"}, label="SECOND"), 2)       # вставили
        self.look()
        self.wait(lambda: self.app.volumes()["evo-sd2"]["state"] == F["VOLUME_READY"])
        self.assertEqual((self.app.volumes()["evo-sd2"]["label"], self.app.get("/evo-sd2/b")), ("SECOND", b"2"))
        del self.evo.cards[SD2]                                                         # вынули
        self.look()
        self.wait(lambda: self.app.volumes()["evo-sd2"]["state"] == F["VOLUME_EMPTY"])
        self.refuse("NO_MEDIA", self.app.list, "/evo-sd2")
        self.evo.cards[SD2] = Card(make("fat16", {"c": b"3"}), 7)                       # вставили другую
        self.look()
        self.wait(lambda: self.app.volumes()["evo-sd2"]["state"] == F["VOLUME_READY"])
        self.assertEqual(list(self.app.list("/evo-sd2")), ["c"])
        del self.evo.cards[SD]                                                          # вынули загрузочную
        self.look()
        self.wait(lambda: self.app.volumes()["evo"]["state"] == F["VOLUME_EMPTY"])
        self.assertEqual(self.app.volumes()["evo-sd2"]["state"], F["VOLUME_READY"])

    def test_boot_device(self):
        self.evo.cards = {SD: Card(make("fat16", {"sd": b""})), SD2: Card(make("fat16", {"sd2": b""}), 2)}
        self.begin(SD2)
        self.settle()
        self.assertEqual(list(self.app.volumes()), ["sys", "evo-sd1", "evo"])
        self.assertEqual((list(self.app.list("/evo")), list(self.app.list("/evo-sd1"))), (["sd2"], ["sd"]))

    def test_reset_of_evo(self):  # после сброса диски подключаются заново, загрузочный может стать другим
        self.evo.cards = {SD: Card(make("fat16", {"a": noise(9000)})), SD2: Card(make("fat16", {"sd2": b""}), 2)}
        self.begin()
        number, _ = self.app.open_file("/evo/a")
        self.assertEqual(self.app.read(number, 0, 10), noise(9000)[:10])
        self.evo.end()
        self.wait(lambda: list(self.app.volumes()) == ["sys"])
        self.refuse("NO_MEDIA", self.app.read, number, 5000, 10)
        self.evo.number = self.evo.last
        self.begin(SD2)
        self.refuse("NO_MEDIA", self.app.read, number, 5000, 10)
        self.wait(lambda: "evo-sd1" in self.app.volumes())
        self.assertEqual((list(self.app.list("/evo")), self.app.get("/evo-sd1/a")), (["sd2"], noise(9000)))
        for _ in range(5):
            self.evo.reset()
        self.wait(lambda: "evo" in self.app.volumes() and self._try_list("/evo") == ["a"])

    def _try_list(self, path: str) -> list:
        try:
            return list(self.app.list(path))
        except OsError:
            return []

    def test_card_changed(self):
        self.evo.cards = {SD: Card(make("fat16", {"a": noise(9000)}))}
        self.begin()
        number, _ = self.app.open_file("/evo/a", READ | WRITE)
        self.app.write(number, 0, b"!")
        second = make("fat16", {"b": b"2"})
        self.evo.insert(SD, Card(second, 9))
        self.refuse("NO_MEDIA", self.app.read, number, 8000, 10)
        self.assertEqual(self.app.walk("/evo"), {"/evo/b": b"2"})
        advance(3000)
        self.refuse("NO_MEDIA", self.app.close_file, number)
        self.assertEqual(self.evo.cards[SD].bytes[:len(second)], second)

    def test_write(self):
        self.evo.cards = {SD: Card(bytes(mbr(70000, [(6, 63, make("fat16", {"a": noise(9000)}))])))}
        self.begin()
        self.app.put("/evo/Новый файл", noise(70000))
        self.app.flush("/evo")
        image = bytes(self.evo.cards[SD].bytes[63 * 512:(63 + 32768) * 512])
        self.assertEqual(self.sound(image).files(), {"/a": noise(9000), "/Новый файл": noise(70000)})

    def test_raw_sectors_need_right(self):
        self.evo.cards = {SD: Card(make("fat16", {"a": noise(9000)}))}
        self.begin()
        for rights, wanted in (("files", "DENIED"), ("disk", None)):
            app = self.program(rights)
            block = app.open("block.evo.sd")
            if wanted:
                self.refuse(wanted, app.call, block, ABI["BLOCK_INFO"], room=48)
                self.refuse(wanted, app.call, block, ABI["BLOCK_READ"], 0, 0, room=512)
            else:
                app.call(block, ABI["BLOCK_INFO"], room=48)
                self.assertEqual(app.call(block, ABI["BLOCK_READ"], 0, 0, room=512)[1], bytes(self.evo.cards[SD].bytes[:512]))

    def test_clients_are_shared(self):  # одной программе — 12 связей с дисками из 64, а остальным место остаётся
        self.evo.cards = {SD: Card(make("fat16", {"a": noise(9000)}))}
        self.begin()
        greedy, taken = self.program("disk"), 0
        for taken in range(30):
            try:
                greedy.call(greedy.open("block.evo.sd"), ABI["BLOCK_INFO"], room=48)
            except OsError as error:
                self.assertEqual(error.status, ABI["OS_E_FULL"])
                break
        self.assertEqual(taken, 12)
        other = self.program("disk")
        block = other.open("block.evo.sd")
        other.call(block, ABI["BLOCK_INFO"], room=48)
        self.assertEqual(other.call(block, ABI["BLOCK_READ"], 0, 0, room=512)[1], bytes(self.evo.cards[SD].bytes[:512]))
        self.assertEqual(self.app.get("/evo/a"), noise(9000))

    def test_raw_sectors_of_the_previous_card(self):  # карту сменили, и это уже узнал другой модуль
        self.evo.cards = {SD: Card(make("fat16", {"a": noise(9000)}))}
        self.begin()
        first, second = self.program("disk"), self.program("disk")
        ours, theirs = first.open("block.evo.sd"), second.open("block.evo.sd")
        first.call(ours, ABI["BLOCK_INFO"], room=48)
        self.evo.insert(SD, Card(make("fat16", {"b": noise(9000)}), 5))
        second.call(theirs, ABI["BLOCK_INFO"], room=48)
        self.refuse("NO_MEDIA", first.call, ours, ABI["BLOCK_READ"], 0, 0, room=512)
        self.refuse("NO_MEDIA", first.call, ours, ABI["BLOCK_WRITE"], 9, 0, data=bytes(512))
        first.call(ours, ABI["BLOCK_INFO"], room=48)
        self.assertEqual(first.call(ours, ABI["BLOCK_READ"], 0, 0, room=512)[1], bytes(self.evo.cards[SD].bytes[:512]))

    def test_files_restarted(self):  # новая служба files о дисках Evo не знает: их подключат снова
        self.evo.cards = {SD: Card(make("fat16", {"a": b"1"}))}
        self.begin()
        self.assertEqual(self.app.get("/evo/a"), b"1")
        self.files.stop(restart=True)
        FilesTest.start(self)
        self.refuse("RESTARTED", self.app.list, "/evo")
        self.wait(lambda: "evo" in self.app.volumes())
        self.assertEqual(self.app.get("/evo/a"), b"1")
        self.settle()
        self.assertEqual(list(self.app.volumes()), ["sys", "evo", "evo-sd2"])

    def test_evodisk_restarted(self):
        self.evo.cards = {SD: Card(make("fat16", {"a": b"1"}))}
        self.begin()
        number, _ = self.app.open_file("/evo/a")
        self.evodisk.stop(restart=True)
        self.wait(lambda: list(self.app.volumes()) == ["sys"])
        self.refuse("NO_MEDIA", self.app.read, number, 0, 1)
        self.evo.watchers.clear()
        self.evodisk = Module("evodisk")
        self.wait(lambda: "evo" in self.app.volumes())
        self.assertEqual(self.app.get("/evo/a"), b"1")


class ReadOnlyTest(EvoFilesTest):
    writable = False

    def test_closed_by_default(self):
        self.evo.cards = {SD: Card(make("fat16", {"a": b"1"}))}
        self.begin()
        before = bytes(self.evo.cards[SD].bytes)
        self.assertEqual(self.app.volumes()["evo"]["flags"], F["VOLUME_READ_ONLY"] | F["VOLUME_REMOVABLE"] | F["VOLUME_SLOW"])
        for function in (lambda: self.app.put("/evo/b", b"2"), lambda: self.app.remove("/evo/a"), lambda: self.app.folder("/evo/c")):
            self.refuse("READ_ONLY", function)
        self.assertEqual(self.app.get("/evo/a"), b"1")
        advance(3000)
        self.app.check("/evo")
        self.assertEqual(bytes(self.evo.cards[SD].bytes), before)
        self.assertNotIn(ABI["EVO_WRITE"], {code for code, *_ in self.evo.log})
        self.writable = True                                                            # пользователь разрешил
        self.app.check("/evo")
        self.app.put("/evo/b", b"2")
        self.assertEqual(self.app.get("/evo/b"), b"2")


class WcTest(EvoFilesTest):
    def start(self) -> None:
        super().start()
        self.service = Module("wc")

    def setUp(self) -> None:
        super().setUp()
        self.runner = self.program("wc")
        self.wc = self.runner.open("wc")

    def tearDown(self) -> None:
        self.assertEqual(self.service.faults(), 0, host.journal())
        self.service.stop()
        super().tearDown()

    def run_wc(self):
        return self.runner.call(self.wc, ABI["WC_RUN"])

    def test_run(self):
        file = noise(100000)
        for kind, cluster, name in (("fat16", 1, "boot.$C"), ("fat32", 1, "BOOT.$C"), ("exfat", 8, "Boot.$c")):
            for start in (0, 2048):
                with self.subTest(kind=kind, start=start):
                    volume = make(kind, {"x": noise(3000), "WC": {name: file, "wc.ini": b"!"}}, cluster=cluster)
                    image = bytes(mbr(start + len(volume) // 512, [(12, start, volume)])) if start else volume
                    self.evo.cards = {SD2: Card(image)}
                    self.begin(SD2)
                    self.run_wc()
                    self.assertEqual(self.evo.wc[:len(file)], file)
                    self.assertEqual(len(self.evo.wc), 196 * 512)
                    self.wait(lambda: list(self.app.volumes()) == ["sys"])              # диски теперь у WC
                    self.refuse("NO_MEDIA", self.run_wc)
                    self.evo.number = self.evo.last

    def test_unsaved_is_saved_first(self):
        self.evo.cards = {SD: Card(make("fat16", {"wc": {"boot.$C": noise(3000)}})), SD2: Card(make("fat16"), 2)}
        self.begin()
        self.settle()
        numbers = [self.app.open_file(f"{volume}/text", WRITE | CREATE)[0] for volume in ("/evo", "/evo-sd2")]
        for number in numbers:
            self.app.write(number, 0, noise(700))
        for anyway in (0, 1):
            self.refuse("BUSY", self.runner.call, self.wc, ABI["WC_RUN"], anyway)
            self.assertIsNone(self.evo.wc)
        for number in numbers:
            self.app.close_file(number)
        self.pending_sync()
        self.pending_sync("block.evo.sd2")
        self.evo.orders.clear()
        self.run_wc()
        for device in (SD, SD2):
            image = bytes(self.evo.cards[device].bytes[:32768 * 512])
            self.assertEqual(self.sound(image).files()["/text"], noise(700))
        kinds = [kind for kind, _ in self.evo.orders]
        self.assertEqual(kinds[-1], ABI["EVO_ORDER_RUN_WC"])
        self.assertIn((ABI["EVO_ORDER_SYNC"], bytes([SD])), self.evo.orders)
        self.assertIn((ABI["EVO_ORDER_SYNC"], bytes([SD2])), self.evo.orders)

    def test_reset_while_saving(self):
        """Evo сбросили как раз тогда, когда ОС сохраняет диски перед запуском WC: диск на миг уходит и возвращается. ОС начинает сначала, и WC
        запускается, а «не сохранено» никто не говорит."""
        file = noise(5000)
        self.evo.cards = {SD: Card(make("fat16", {"wc": {"boot.$C": file}}))}
        self.begin()
        self.settle()
        self.pending_sync()
        self.evo.before[ABI["EVO_ORDER_SYNC"]] = self.evo.reset
        self.run_wc()
        self.assertFalse(self.evo.before)                                               # сброс и вправду пришёлся на этот миг
        self.assertEqual(self.evo.wc[:len(file)], file)

    def test_unsaved_disk_stops_the_start(self):
        """Диск не принял последнее записанное: Evo остаётся у ОС, и видно, какой это том. Согласились это потерять — WC запускается."""
        self.evo.cards = {SD: Card(make("fat16", {"wc": {"boot.$C": noise(3000)}})), SD2: Card(make("fat16"), 2)}
        self.begin()
        self.settle()
        self.pending_sync("block.evo.sd2")
        self.evo.broken = {SD2}
        for sure in (0, 1):
            if sure:
                self.runner.call(self.wc, ABI["WC_RUN"], 1)
                self.assertEqual(self.evo.wc[:3000], noise(3000))
                continue
            error = self.refuse("IO", self.run_wc)
            self.assertEqual((error.ret[0], list(self.app.volumes())[error.ret[1] - 1]), (0, "evo-sd2"))
            self.assertIsNone(self.evo.wc)
            self.assertEqual(self.app.get("/evo/wc/boot.$C"), noise(3000))              # ОС работает дальше

    def test_link_to_another_disk(self):
        """На месте файла WC — ссылка на другой диск. Evo приняла бы номера его секторов за номера на загрузочном и запустила бы мусор."""
        self.evo.cards = {SD: Card(make("fat16", {"wc": {"wc.ini": b"!"}})), SD2: Card(make("fat16", {"boot.$C": noise(3000)}), 2)}
        self.begin()
        self.settle()
        self.app.link("/evo/wc/boot.$C", "/evo-sd2/boot.$C")
        self.refuse("NOT_FOUND", self.run_wc)
        self.assertIsNone(self.evo.wc)
        self.app.put("/evo/wc/real.$C", noise(3000, 5))
        self.app.remove("/evo/wc/boot.$C")
        self.app.link("/evo/wc/boot.$C", "real.$C")                                     # на том же диске — можно
        self.run_wc()
        self.assertEqual(self.evo.wc[:3000], noise(3000, 5))

    def test_fragments(self):
        file = noise(170 * 512)
        for size, problem in ((170 * 512, None), (170 * 512 + 1, "TOO_BIG")):           # каждый кластер — отдельный кусок
            self.evo.cards = {SD: Card(make("fat16", {"wc": {"boot.$C": noise(size)}}, scatter=9))}
            self.begin()
            if problem:
                self.refuse(problem, self.run_wc)
                self.assertNotEqual(self.evo.number, 0)
                self.assertEqual(self.app.get("/evo/wc/boot.$C"), noise(size))          # ОС работает дальше
            else:
                self.run_wc()
                self.assertEqual(self.evo.wc, file)
                self.evo.number = self.evo.last

    def test_reset_right_before_the_order(self):  # секторы найдены на одной карте, а после сброса стоит другая
        self.evo.cards = {SD: Card(make("fat16", {"wc": {"boot.$C": noise(3000, 1)}}))}
        self.begin()

        def reset():
            self.evo.cards[SD] = Card(make("fat16", {"начало": noise(9000), "wc": {"boot.$C": noise(3000, 2)}}), 7)
            self.evo.reset()
        self.evo.before[ABI["EVO_ORDER_RUN_WC"]] = reset
        self.refuse("NO_MEDIA", self.run_wc)
        self.assertIsNone(self.evo.wc)
        self.run_wc()
        self.assertEqual(self.evo.wc[:3000], noise(3000, 2))

    def test_refusals(self):
        start = time.time()
        self.refuse("NO_MEDIA", self.run_wc)                                            # Evo не на связи — отказ сразу
        self.assertLess(time.time() - start, 1.5)
        self.evo.begin()                                                                # загрузочной карты нет
        self.refuse("NO_MEDIA", self.run_wc)
        self.evo.cards = {SD: Card(make("fat16", {"boot.$C": b"1"}))}
        self.refuse("NOT_FOUND", self.run_wc)
        self.evo.insert(SD, Card(make("fat16", {"wc": {"boot.$C": {}}}), 2))
        self.refuse("NOT_FOUND", self.run_wc)
        self.evo.insert(SD, Card(make("fat16", {"wc": {"boot.$C": b""}}), 3))
        self.refuse("BAD_MODULE", self.run_wc)
        self.evo.insert(SD, Card(make("fat16", {"wc": {"boot.$C": noise(3000)}}), 4))
        self.app.check("/evo")
        for result, wanted in (("EVO_E_WC_FILE", "BAD_MODULE"), ("EVO_E_ORDER", "IO"), ("EVO_E_TIMEOUT", "TIMEOUT"), ("EVO_E_SESSION", "NO_MEDIA")):
            self.evo.fail[ABI["EVO_ORDER_RUN_WC"]] = ABI[result]
            self.assertEqual(self.refuse(wanted, self.run_wc).ret[0], ABI[result])
        writer, _ = self.app.open_file("/evo/wc/boot.$C", WRITE)
        self.refuse("BUSY", self.run_wc)
        self.app.close_file(writer)
        stranger = self.program("files")
        self.refuse("DENIED", stranger.call, stranger.open("wc"), ABI["WC_RUN"])
        self.refuse("NO_OPERATION", self.runner.call, self.wc, 7)
        self.assertIsNone(self.evo.wc)
        self.run_wc()
        self.assertEqual(self.evo.wc[:3000], noise(3000))

    def test_other_card_right_before_start(self):  # карту сменили, пока ОС молчала: запускается WC с новой
        self.evo.cards = {SD: Card(make("fat16", {"wc": {"boot.$C": noise(3000, 1)}}))}
        self.begin()
        self.app.list("/evo/wc")
        self.evo.insert(SD, Card(make("fat16", {"начало": noise(9000), "wc": {"boot.$C": noise(3000, 2)}}), 7))
        self.run_wc()
        self.assertEqual(self.evo.wc[:3000], noise(3000, 2))

    def test_at_the_very_start(self):  # просят раньше, чем диски успели подключиться
        self.evo.cards = {SD: Card(make("fat16", {"wc": {"boot.$C": noise(3000)}}))}
        self.evo.begin()
        self.run_wc()
        self.assertEqual(self.evo.wc[:3000], noise(3000))


if __name__ == "__main__":
    unittest.main()
