"""Стенд службы files: сама служба на ядре-заменителе, диски в памяти ПК и программа, которая ими пользуется."""
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host")]

import host                                                                             # noqa: E402
import images                                                                           # noqa: E402
from host import ABI, Client, Disk, Module, OsError, advance                            # noqa: E402

F = {name[6:]: value for name, value in ABI.items() if name.startswith("FILES_")}       # F["OPEN"] — это FILES_OPEN
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}        # E["BUSY"] — это OS_E_BUSY
READ, WRITE, CREATE, NEW, EMPTY = (F[name] for name in ("FOR_READ", "FOR_WRITE", "CREATE", "NEW", "EMPTY"))
ALL_RIGHTS = "files files.write disk system.write"


def halves(value: int) -> tuple[int, int]:
    return value & 0xFFFFFFFF, value >> 32


class App(Client):
    """Программа со своей связью со службой files."""

    def __init__(self, rights: str = ALL_RIGHTS, name: str = "app", kind: int = host.PROGRAM) -> None:
        super().__init__(name, kind, rights)
        self.files = self.open("files")

    def do(self, name: str, *args, **more) -> tuple[list, bytes]:
        return self.call(self.files, F[name], *args, **more)

    def path(self, name: str, path: str, *args, **more) -> tuple[list, bytes]:
        return self.do(name, *args, data=path.encode(), **more)

    def open_file(self, path: str, how: int = READ) -> tuple[int, int]:                 # номер и размер
        ret, _ = self.path("OPEN", path, how)
        return ret[0], ret[1] | ret[2] << 32

    def read(self, number: int, at: int, size: int) -> bytes:
        return self.do("READ", number, *halves(at), room=size)[1]

    def write(self, number: int, at: int, data: bytes) -> int:
        return self.do("WRITE", number, *halves(at), data=data)[0][0]

    def resize(self, number: int, size: int) -> None:
        self.do("RESIZE", number, *halves(size))

    def close_file(self, number: int) -> None:
        self.do("CLOSE", number)

    def get(self, path: str, step: int = 100000) -> bytes:
        number, size = self.open_file(path)
        out = b""
        try:
            while part := self.read(number, len(out), step):
                out += part
        finally:
            self.close_file(number)
        assert len(out) == size, (len(out), size)
        return out

    def put(self, path: str, data: bytes, step: int = 100000) -> None:
        number, _ = self.open_file(path, WRITE | CREATE | EMPTY)
        try:
            for at in range(0, len(data), step):
                part = data[at:at + step]
                assert self.write(number, at, part) == len(part)
        finally:
            self.close_file(number)

    def link(self, path: str, target: str) -> None:
        self.do("LINK", data=path.encode() + b"\0" + target.encode())

    def real(self, path: str, how: int = 0) -> str:                                     # путь без ссылок; с ITSELF — что записано в ссылке
        return self.path("REAL", path, how, room=1100)[1].decode()

    def stat(self, path: str, how: int = 0) -> tuple[int, int, int]:                    # вид, размер, время
        ret, _ = self.path("STAT", path, how)
        return ret[0], ret[1] | ret[2] << 32, ret[3]

    def list(self, path: str, room: int = 4096) -> dict:                                # имя → (вид, размер, время)
        out, at = {}, 0
        while True:
            ret, data = self.path("LIST", path, at, room=room)
            place = 0
            while place < len(data):
                size, kind, low, high, modified = struct.unpack_from("<HHIII", data, place)
                name = data[place + 16:place + size].split(b"\0")[0].decode()
                assert name not in out, name
                out[name] = (kind, low | high << 32, modified)
                place += size
            at = ret[0]
            if not at:
                return out

    def walk(self, path: str) -> dict:                                                  # всё дерево: путь → байты, папка → None, ссылка → её текст
        out = {}
        for name, (kind, size, _) in self.list(path).items():
            inner = f"{path}/{name}"
            if kind & F["KIND"] == F["IS_FOLDER"]:
                out[inner] = None
                out.update(self.walk(inner))
            elif kind & F["KIND"] == F["IS_LINK"]:
                out[inner] = self.real(inner, F["ITSELF"])
            else:
                out[inner] = self.get(inner)
                assert len(out[inner]) == size, inner
        return out

    def remove(self, path: str) -> None:
        self.path("REMOVE", path)

    def rename(self, old: str, new: str) -> None:
        self.do("RENAME", data=old.encode() + b"\0" + new.encode())

    def folder(self, path: str) -> None:
        self.path("FOLDER", path)

    def flush(self, volume: str) -> None:
        self.path("FLUSH", volume)

    def check(self, volume: str) -> None:
        self.path("CHECK", volume)

    def space(self, path: str) -> tuple[int, int]:
        ret, _ = self.path("SPACE", path)
        return ret[0], ret[1]

    def where(self, number: int, room: int = 8000) -> tuple[list, int]:                 # куски и размер блока
        out, at = [], 0
        while True:
            ret, data = self.do("WHERE", number, at, room=room)
            out += [struct.unpack_from("<II", data, k) for k in range(0, len(data), 8)]
            at = ret[0]
            if not at:
                return out, ret[1]

    def volumes(self) -> dict:                                                          # имя → всё о томе
        out = {}
        for index in range(1000):                                                       # не len(out): диск переподключили — и имя встретится дважды
            try:
                _, data = self.do("VOLUME", index, room=160)
            except OsError as error:
                assert error.status == E["NOT_FOUND"], error
                return out
            state, system, flags, kbytes, name, label, device = struct.unpack("<IIII32s48s48s", data)
            text = lambda raw: raw.split(b"\0")[0].decode()                             # noqa: E731
            out[text(name)] = dict(state=state, system=system, flags=flags, kbytes=kbytes, label=text(label), device=text(device))


class FilesTest(unittest.TestCase):
    """Служба files, пустой диск ОС и программа со всеми правами. В конце — проверка договоров и утечек."""

    maxDiff = 4000
    system_blocks = 256                                                                 # /sys: 1 МБ

    def setUp(self) -> None:
        host.forget()
        self.processes, self.disks = [], {}
        self.system = Disk(self.system_blocks, 4096, ABI["BLOCK_FLAG_ERASE"])
        self.system.load(b"\xFF" * (self.system_blocks * 4096))
        self.kernel = Client("kernel", host.DRIVER)
        self.system.port(self.kernel, "block.system")
        self.source = None
        self.start()
        self.app = self.program()

    def start(self) -> None:                            # проверки с часами запускают сперва их
        self.files = Module("files")

    def program(self, rights: str = ALL_RIGHTS, kind: int = host.PROGRAM) -> App:
        app = App(rights, kind=kind)
        self.processes.append(app)
        return app

    def tearDown(self) -> None:
        for process in self.processes:
            process.stop()
        if self.source:
            self.source.stop()
        try:
            if not self.files.stopped:
                self.assertEqual(self.files.faults(), 0, host.journal())
        finally:
            self.files.stop()
            self.kernel.stop()
        for line in host.journal():
            self.assertNotIn("memory", line)

    def rest(self, limit: int) -> None:
        """Полминуты без дела: служба отдаёт память кэша."""
        for _ in range(100):
            advance(31000)                                                              # не раз: поток диска мог ещё не дойти до ожидания
            for _ in range(5):
                if self.files.memory()[0] < limit:
                    return
                time.sleep(0.01)
        self.fail(f"занято {self.files.memory()[0]}, а должно быть меньше {limit}")

    # ---- Диски ----

    def attach(self, name: str, disk: Disk, later: bool = False, by: App | None = None) -> int:
        """Подключить диск так, как это делает дисковый модуль или, если сказано, программа."""
        if by:
            return by.call(by.files, F["ATTACH"], 0, data=name.encode(), give=disk.port(by))[0][0]
        if self.source is None:
            self.source = Client("evodisk", host.SERVICE, "disk.source")
            self.source.files = self.source.open("files")
        port = disk.port(self.source)
        number = self.source.call(self.source.files, F["ATTACH"], F["LATER"] if later else 0, data=name.encode(), give=port)[0][0]
        self.disks[name] = (disk, number, port)
        return number

    def detach(self, name: str) -> None:
        _, number, port = self.disks.pop(name)
        self.source.call(self.source.files, F["DETACH"], number)
        self.source.close(port)

    def insert(self, image: bytes, name: str = "evo", block_size: int = 512, flags: int | None = None, later: bool = False) -> Disk:
        disk = Disk(len(image) // block_size, block_size, flags)
        disk.load(image)
        self.attach(name, disk, later)
        if not later:
            self.wait_ready(name)
        return disk

    def wait_ready(self, name: str) -> dict:
        """Диск читается в своём потоке: дождаться, чем кончится."""
        for _ in range(2000):
            view = self.app.volumes().get(name)
            if view and view["state"] != F["VOLUME_UNKNOWN"]:
                return view
            host.host().host_advance(1)
        raise AssertionError("диск так и не прочитан")

    # ---- Сверка ----

    def refuse(self, name: str, function, *args, **more) -> OsError:
        """Вызов должен кончиться отказом OS_E_<name>."""
        with self.assertRaises(OsError) as caught:
            function(*args, **more)
        self.assertEqual(host.ERRORS.get(caught.exception.status), f"OS_E_{name}")
        return caught.exception

    def sound(self, image: bytes, lost: int = 0) -> images.Report:
        """Том цел: независимая проверка ошибок не нашла."""
        report = images.check(image)
        self.assertEqual(report.errors, [])
        self.assertEqual(report.lost, lost)
        return report


def text_time(t: tuple) -> int:
    """Секунды с 1970 года для времени без пояса."""
    import calendar
    return calendar.timegm((*t, 0, 0, 0))
