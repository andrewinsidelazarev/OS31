"""Архивы: служба formats и настоящие модули ZIP, TAR с GZ, LHA, RAR и 7z (`abi/archive.h`, `abi/codec.h`).

Верен ли сам разбор, видно по байтам: файлы из архива сверяются с исходными. Архивы делает Python (zipfile, tarfile, gzip), а LHA — свой упаковщик (lzh.py),
7z — тоже (sevens.py: сжимает модуль lzma, а оглавление своё), образцы RAR лежат готовыми (rars.py).
Там, где нужен «плохой» модуль, за него говорит сама проверка.
"""
import calendar
import gzip
import io
import random
import struct
import sys
import tarfile
import time
import unittest
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host")]

import formatbench                                                                      # noqa: E402
import host                                                                             # noqa: E402
import lzh                                                                              # noqa: E402
import rars                                                                             # noqa: E402
import sevens                                                                           # noqa: E402
from fakes import Files                                                                 # noqa: E402
from host import ABI, Client, Module, OsError                                           # noqa: E402
from packs import ENTRY, FILES, LINES, NOISE, Reader, zipped                            # noqa: E402

PACKERS = ("zip", "tar", "lha", "rar", "sevenz")
JOB = struct.Struct("<3I4I16s64s")                                                      # struct codec_job

WHEN = calendar.timegm((2026, 12, 30, 22, 10, 4))


def tarred(files: dict, kind: int) -> bytes:
    """TAR из этих файлов. Имя с чертой на конце — папка."""
    box = io.BytesIO()
    with tarfile.open(fileobj=box, mode="w", format=kind) as pack:
        for name, data in files.items():
            info = tarfile.TarInfo(name.rstrip("/"))
            (info.size, info.mtime, info.type) = (len(data), WHEN, tarfile.DIRTYPE if name.endswith("/") else tarfile.REGTYPE)
            pack.addfile(info, io.BytesIO(data))
    return box.getvalue()


class PacksTest(unittest.TestCase):
    def setUp(self) -> None:
        host.forget()
        self.files = Files(**formatbench.on_disk(*PACKERS))
        self.formats = Module("formats")
        self.runner = formatbench.Runner(*PACKERS)
        self.app = Client("program", host.PROGRAM, "files")
        self.link = self.app.open("archive")
        self.pool = ThreadPoolExecutor(6)
        self.addCleanup(self.stop)

    def stop(self) -> None:
        self.pool.shutdown(wait=False)
        self.app.stop()
        self.assertEqual(self.formats.faults(), 0, host.journal())
        self.formats.stop()
        self.assertEqual(self.runner.stop(), 0, host.journal())
        self.files.stop()

    def open(self, data: bytes, name: str = "a.zip", app=None) -> Reader:
        self.files.files[f"/evo/{name}"] = data
        return Reader(app or self.app, app.open("archive") if app else self.link, f"/evo/{name}")

    def refused(self, code: str, call, *args, **more) -> None:
        with self.assertRaises(OsError) as caught:
            call(*args, **more)
        self.assertEqual(host.ERRORS[caught.exception.status], code)

    def closed(self) -> bool:
        """Файл архива больше не держат."""
        end = time.monotonic() + 5
        while self.files.open_files and time.monotonic() < end:
            time.sleep(0.01)
        return not self.files.open_files

    # ---- ZIP ----

    def test_zip(self) -> None:
        for method in (0, 8):
            pack = self.open(zipped({"Музыка/": b""} | FILES, method))
            local = calendar.timegm((2026, 12, 30, 22, 10, 4))
            self.assertEqual(pack.entries, [(name.rstrip("/"), len(data), local, ABI["ARCHIVE_LOCAL_TIME"] | (ABI["ARCHIVE_FOLDER"] if name.endswith("/") else 0))
                                            for name, data in ({"Музыка/": b""} | FILES).items()])
            self.assertEqual(pack.marks, 0)
            for name, data in FILES.items():
                self.assertEqual(pack.whole(name), data, name)
            pack.close()

    def test_any_order(self) -> None:
        """Файл читают с середины, вперёд, назад, бросают и берут другой: байты всегда те."""
        pack = self.open(zipped())
        whole = {name: FILES[name] for name in ("Музыка/Группа крови.txt", "noise.bin", "a/b/c.bin")}
        for name, at, room in (("noise.bin", 100_000, 5000), ("noise.bin", 105_000, 40_000), ("noise.bin", 7, 100), ("noise.bin", 107, 33), ("Музыка/Группа крови.txt", len(LINES) - 5, 100),
                               ("Музыка/Группа крови.txt", 0, 10), ("a/b/c.bin", 65_536, 1), ("a/b/c.bin", 65_537, 65_536), ("noise.bin", 149_999, 9), ("noise.bin", 0, 65_536)):
            data = b""
            while len(data) < room and (part := pack.part(name, at + len(data), room - len(data))):
                data += part
            self.assertEqual(data, whole[name][at:at + room], (name, at))
        self.assertEqual(pack.part("noise.bin", 150_000), b"")
        self.assertEqual(pack.part("noise.bin", 1 << 33), b"")                          # за концом — конец, а не ошибка
        self.assertEqual(pack.part("Музыка/пусто", 0), b"")
        self.refused("OS_E_BAD_VALUE", pack.part, len(pack.entries), 0)

    def test_list_is_given_once(self) -> None:
        pack = self.open(zipped())
        self.assertEqual(self.app.call(self.link, ABI["ARCHIVE_LIST"], pack.number, 0, room=5000)[1], b"")
        self.assertEqual(pack.whole("readme.txt"), FILES["readme.txt"])                 # а файлы читаются по-прежнему

    def test_damaged(self) -> None:
        data = bytearray(zipped(method=0))
        data[data.index(NOISE[1000:1040])] ^= 1
        pack = self.open(bytes(data))
        self.refused("OS_E_BAD_VALUE", pack.whole, "noise.bin")
        self.refused("OS_E_BAD_VALUE", pack.part, "noise.bin", 150_000)                 # спросили ещё раз — ответ тот же
        self.assertEqual(pack.whole("Музыка/Группа крови.txt"), LINES)                   # остальные целы
        for broken in (bytes(data[:-3000]), b"", b"PK\3\4" + bytes(500), zipped()[:-20]):
            self.refused("OS_E_BAD_VALUE", self.open, broken, "b.zip")
        self.refused("OS_E_NOT_FOUND", Reader, self.app, self.link, "/evo/нет такого.zip")

    def test_not_an_archive(self) -> None:
        self.refused("OS_E_BAD_VALUE", self.open, b"just words", "words.zip")
        self.assertEqual(self.runner.started, [])                                       # ради такого файла модуль и не запускали
        self.assertTrue(self.closed())

    def test_locked_and_unknown(self) -> None:
        data = bytearray(zipped({"secret.txt": b"x" * 100, "open.txt": b"ok"}))
        first = data.index(b"PK\1\2")
        data[first + 8] |= 1
        pack = self.open(bytes(data))
        self.assertEqual([flags & ABI["ARCHIVE_LOCKED"] for *_, flags in pack.entries], [ABI["ARCHIVE_LOCKED"], 0])
        self.refused("OS_E_DENIED", pack.whole, "secret.txt")
        self.assertEqual(pack.whole("open.txt"), b"ok")
        data = bytearray(zipped({"new.bin": LINES}, method=14))                         # LZMA
        pack = self.open(bytes(data), "lzma.zip")
        self.assertEqual(pack.entries[0][3] & ABI["ARCHIVE_UNKNOWN"], ABI["ARCHIVE_UNKNOWN"])
        self.refused("OS_E_NO_OPERATION", pack.whole, "new.bin")

    def test_names_stay_inside(self) -> None:
        """Имена из чужого архива не выводят из папки: ни «..», ни путь от корня, ни диск."""
        names = ["../../evil.txt", "/etc/passwd", "C:/win.ini", "a/./b//c.txt", "..", "CON:?.txt", "bad\\slash.txt"]
        pack = self.open(zipped({name: name.encode() for name in names}))
        self.assertEqual(pack.names(), ["evil.txt", "etc/passwd", "win.ini", "a/b/c.txt", "CON__.txt", "bad/slash.txt"])
        self.assertEqual([pack.whole(at) for at in range(6)], [name.encode() for name in names if name != ".."])   # номера не сбились

    def test_old_russian_names(self) -> None:
        for encoding in ("cp866", "cp1251", "koi8-r"):
            data = zipped({"XXXXXXXXXXXXXXXXX.txt": b"1"}).replace(b"XXXXXXXXXXXXXXXXX", "Письмо от сестры!".encode(encoding))
            self.assertEqual(self.open(data, encoding).names(), ["Письмо от сестры!.txt"], encoding)

    # ---- TAR и GZ ----

    def test_tar(self) -> None:
        """TAR всех видов, как есть и сжатый: имена, размеры, время, байты — в любом порядке."""
        for kind in (tarfile.USTAR_FORMAT, tarfile.GNU_FORMAT, tarfile.PAX_FORMAT):
            data = tarred({"Музыка/": b""} | FILES, kind)
            for body, name, whole in ((data, "a.tar", 0), (gzip.compress(data), "a.tar.gz", ABI["ARCHIVE_WHOLE"]), (gzip.compress(data, 1), "a.tgz", ABI["ARCHIVE_WHOLE"])):
                pack = self.open(body, name)
                self.assertEqual(pack.entries, [(path.rstrip("/"), len(body), WHEN, ABI["ARCHIVE_FOLDER"] if path.endswith("/") else 0) for path, body in ({"Музыка/": b""} | FILES).items()], name)
                self.assertEqual(pack.marks & ABI["ARCHIVE_WHOLE"], whole)
                for path in [*FILES, *reversed(FILES)]:                                  # назад — значит распаковать заново
                    self.assertEqual(pack.whole(path), FILES[path], (name, path))
                pack.close()

    def test_tar_long_names(self) -> None:
        long = {"папка с длинным именем/" * 7 + "файл с длинным именем.txt": b"1", "a" * 180 + ".bin": b"22", "d/" * 60 + "e.txt": b"333"}
        for kind in (tarfile.GNU_FORMAT, tarfile.PAX_FORMAT):
            pack = self.open(tarred(long, kind), "long.tar")
            self.assertEqual({name: pack.whole(name) for name in pack.names()}, long)
        pack = self.open(tarred({"d/" * 60 + "e.txt": b"333"}, tarfile.USTAR_FORMAT), "ustar.tar")   # имя поделено надвое
        self.assertEqual(pack.names(), ["d/" * 60 + "e.txt"])

    def test_tar_links(self) -> None:
        """Ссылки видно, а достать их нельзя; остальное — на своих местах. Имена не выводят из папки."""
        box = io.BytesIO()
        with tarfile.open(fileobj=box, mode="w") as pack:
            for name, kind in (("../up.txt", None), ("link", tarfile.SYMTYPE), ("same", tarfile.LNKTYPE), ("dev", tarfile.CHRTYPE), ("/etc/after.txt", None)):
                info = tarfile.TarInfo(name)
                (info.type, info.linkname) = (kind or tarfile.REGTYPE, "../up.txt" if kind else "")
                info.size = 0 if kind else len(LINES)
                pack.addfile(info, None if kind else io.BytesIO(LINES))
        pack = self.open(box.getvalue(), "links.tar")
        unknown = ABI["ARCHIVE_UNKNOWN"]
        self.assertEqual([(name, flags) for name, _, _, flags in pack.entries], [("up.txt", 0), ("link", unknown), ("same", unknown), ("etc/after.txt", 0)])
        self.assertEqual((pack.whole("up.txt"), pack.whole("etc/after.txt")), (LINES, LINES))

    def test_tar_damaged(self) -> None:
        data = tarred(FILES, tarfile.USTAR_FORMAT)
        pack = self.open(data[:-200_000], "cut.tar")                                    # хвоста нет: что целиком — то и отдаём
        self.assertEqual(pack.whole("readme.txt"), FILES["readme.txt"])
        self.refused("OS_E_BAD_VALUE", pack.whole, pack.names()[-1])
        self.refused("OS_E_BAD_VALUE", self.open, bytes(3000) + b"x", "no.gz")
        packed = bytearray(gzip.compress(data))
        pack = self.open(bytes(packed[:len(packed) // 2]), "cut.tgz")
        self.assertEqual(pack.whole("readme.txt"), FILES["readme.txt"])
        self.refused("OS_E_BAD_VALUE", self.open, b"\x1f\x8b\x08" + bytes(3), "short.gz")
        self.assertEqual(self.open(bytes(10240), "empty.tar").names(), [])

    def test_gz(self) -> None:
        """Один сжатый файл: имя — от архива, а сумма в конце проверяется."""
        for level in (1, 6, 9, 0):
            pack = self.open(gzip.compress(LINES, level, mtime=WHEN), "Письмо.txt.gz")
            self.assertEqual(pack.entries, [("Письмо.txt", len(LINES), WHEN, 0)])
            self.assertEqual(pack.whole(0), LINES)
            self.assertEqual(pack.part(0, 100_000, 777), LINES[100_000:100_777])
            self.assertEqual(pack.part(0, 5, 9), LINES[5:14])
            pack.close()
        named = io.BytesIO()
        with gzip.GzipFile("внутри.bin".encode("cp866").decode("latin-1"), "wb", fileobj=named) as pack:
            pack.write(NOISE)
        pack = self.open(named.getvalue(), "other.gz")
        self.assertEqual(pack.whole("other"), NOISE)
        pack.close()
        broken = bytearray(gzip.compress(LINES))
        broken[-6] ^= 1                                                                 # сумма другая
        for hurt, name in ((bytes(broken), "sum.gz"), (gzip.compress(LINES)[:-3000], "cut.gz")):
            pack = self.open(hurt, name)
            self.refused("OS_E_BAD_VALUE", pack.whole, 0)
            pack.close()
        # После потока файл дополняют нулями, а журналы дописывают ещё одним потоком: читается всё.
        for tail, more in ((bytes(700), b""), (gzip.compress(NOISE), NOISE), (gzip.compress(b""), b"")):
            pack = self.open(gzip.compress(LINES) + tail, "tail.gz")
            self.assertEqual((pack.entries[0][1], pack.whole(0)), (len(LINES + more), LINES + more))
            pack.close()

    # ---- 7z ----

    def test_7z(self) -> None:
        """Каждый способ, который знает модуль, — и одним куском, и по файлу, и по два; оглавление сжатое и нет."""
        code = b"".join(b"\x55\x8B\xEC\xE8" + struct.pack("<i", 70_000 - at * 9) + b"\x0F\x85" + struct.pack("<i", 900 - at) + b"\xE9\x10\x00\x00\x00\xE8\xE8\x00\xFF\xC3" for at in range(4000))
        files = {"dir/one.txt": LINES, "пусто.txt": b"", "Папка": sevens.FOLDER, "code.exe": code, "dir/noise.bin": NOISE, "Привет.txt": b"hello"}
        want = [(name, 0 if data is sevens.FOLDER else len(data), WHEN, ABI["ARCHIVE_FOLDER"] if data is sevens.FOLDER else 0) for name, data in files.items()]
        for way in ("copy", "lzma", "lzma2", "delta", "x86", "joined"):
            for each in (0, 1, 2):
                with self.subTest(way=way, each=each):
                    pack = self.open(sevens.sevened(files, way, each, plain=each == 1, when=WHEN), "a.7z")
                    self.assertEqual(pack.entries, want)
                    for name in reversed([name for name, data in files.items() if data is not sevens.FOLDER]):      # с последнего: порядок не важен
                        self.assertEqual(pack.whole(name), files[name], name)
                    self.assertEqual(pack.part(0, 100_000, 777), LINES[100_000:100_777])
                    self.assertEqual(pack.part(3, 50_001, 5), code[50_001:50_006])
                    pack.close()

    def test_7z_settings(self) -> None:
        """Настройки LZMA бывают разные, а словарь — меньше данных: окно тогда идёт по кругу."""
        long = b"".join(LINES[at % 7000:at % 7000 + 900] + NOISE[at % 5000:at % 5000 + 300] for at in range(0, 400_000, 1100))
        for lc, lp, pb in ((0, 0, 0), (3, 1, 2), (0, 4, 4), (4, 0, 1), (1, 2, 3)):
            for way in ("lzma", "lzma2"):
                for size in (4096, 6144, 65536):
                    with self.subTest(way=way, modes=(lc, lp, pb), size=size):
                        pack = self.open(sevens.sevened({"long": long}, way, dict_size=size, lc=lc, lp=lp, pb=pb), "a.7z")
                        self.assertEqual(pack.whole(0), long)
                        pack.close()
        pack = self.open(sevens.sevened({"long": long}, "lzma", lc=0, lp=4, pb=4), "a.7z")
        self.assertEqual(pack.whole(0), long)

    def test_7z_strange(self) -> None:
        """Пароль, незнакомый способ и ссылка: имена видны, а почему не прочесть — сказано признаком. Пустой архив — тоже архив."""
        for way, flag in (("locked", "ARCHIVE_LOCKED"), ("deflate", "ARCHIVE_UNKNOWN")):
            pack = self.open(sevens.sevened({"a.txt": LINES, "b": b""}, way), "a.7z")
            self.assertEqual([entry[3] for entry in pack.entries], [ABI[flag], 0])
            self.assertEqual(pack.whole("b"), b"")
            pack.close()
        pack = self.open(sevens.sevened({"a.txt": b"text", "link": (sevens.LINK, "a.txt")}), "a.7z")
        self.assertEqual([entry[3] for entry in pack.entries], [0, ABI["ARCHIVE_UNKNOWN"]])
        self.assertEqual(pack.whole(0), b"text")
        pack.close()
        for data in (sevens.sevened({}), sevens.sevened({}, plain=True), b"7z\xBC\xAF\x27\x1C\x00\x04\x8D\x9B\xD5\x0F" + bytes(20)):
            pack = self.open(data, "a.7z")
            self.assertEqual(pack.entries, [])
            pack.close()

    def test_7z_damaged(self) -> None:
        good = sevens.sevened({"one": LINES, "two": NOISE}, "lzma", each=1)
        hurt = bytearray(good)
        hurt[2000] ^= 1                                                                 # внутри первого файла
        pack = self.open(bytes(hurt), "a.7z")
        self.refused("OS_E_BAD_VALUE", pack.whole, 0)
        self.assertEqual(pack.whole(1), NOISE)                                          # второй цел, и он достаётся
        pack.close()
        for data in (good[:-20], good[:3000], good[:20], good[:12] + bytes(20)):
            self.refused("OS_E_BAD_VALUE", self.open, data, "a.7z")
        chance = random.Random(7)
        small = [sevens.sevened({"a.txt": LINES[:3000], "b.exe": NOISE[:500] + b"\xE8\0\0\0\0" * 90, "c": b""}, way, plain=plain) for way in ("copy", "lzma", "lzma2", "delta", "x86", "joined") for plain in (True, False)]
        for _ in range(400):
            data = bytearray(chance.choice(small))
            for _ in range(chance.randrange(1, 4)):
                data[chance.randrange(12, len(data))] = chance.randrange(256)
            size, = struct.unpack_from("<Q", data, 20)
            head, = struct.unpack_from("<Q", data, 12)
            if chance.random() < 0.8 and 32 + head + size <= len(data):                 # суммы сходятся: испорченное доходит до разбора
                struct.pack_into("<I", data, 28, zlib.crc32(data[32 + head:32 + head + size]))
                struct.pack_into("<I", data, 8, zlib.crc32(data[12:32]))
            try:
                pack = self.open(bytes(data), "a.7z")
            except OsError as error:
                self.assertIn(host.ERRORS[error.status], ("OS_E_BAD_VALUE", "OS_E_TOO_BIG", "OS_E_NO_MEMORY", "OS_E_DENIED", "OS_E_NO_OPERATION"))
                continue
            for at in range(len(pack.entries)):
                try:
                    pack.whole(at)
                except OsError as error:
                    self.assertIn(host.ERRORS[error.status], ("OS_E_BAD_VALUE", "OS_E_NO_OPERATION", "OS_E_DENIED", "OS_E_NO_MEMORY", "OS_E_TOO_BIG", "OS_E_NOT_FOUND"))
            pack.close()

    # ---- LHA ----

    def test_lha(self) -> None:
        text, dos = LINES[:30_000], (2026 - 1980) << 25 | 12 << 21 | 30 << 16 | 22 << 11 | 10 << 5 | 2
        for level in range(4):
            stamp = 1_798_668_604 if level > 1 else dos
            pack = self.open(lzh.archive(*(lzh.entry(b"dir/" + method.encode(), text, method, level, stamp) for method in ("lh0", "lh1", "lh4", "lh5", "lh6", "lh7")),
                                         lzh.entry("Привет.txt".encode("cp866"), b"", "lh0", level, stamp)), f"{level}.lzh")
            self.assertEqual(pack.names(), [f"dir/{name}" for name in ("lh0", "lh1", "lh4", "lh5", "lh6", "lh7")] + ["Привет.txt"])
            when = (stamp, 0) if level > 1 else (calendar.timegm((2026, 12, 30, 22, 10, 4)), ABI["ARCHIVE_LOCAL_TIME"])
            self.assertEqual({entry[2:] for entry in pack.entries}, {when})
            for name in pack.names()[5::-1]:                                            # с последнего: порядок не важен
                self.assertEqual(pack.whole(name), text, (level, name))
            self.assertEqual(pack.whole("Привет.txt"), b"")
            pack.close()

    def test_lha_damaged(self) -> None:
        good, text = lzh.entry(b"good", LINES[:20_000]), LINES[:20_000]
        hurt = bytearray(lzh.entry(b"hurt", text))
        hurt[len(hurt) // 2] ^= 4
        pack = self.open(good + bytes(hurt) + good[:-500], "a.lha")                     # середина испорчена, хвоста нет
        self.assertEqual(pack.whole(0), text)
        self.refused("OS_E_BAD_VALUE", pack.whole, 1)
        self.refused("OS_E_BAD_VALUE", pack.whole, 2)
        unknown = bytearray(lzh.entry(b"new", text))
        unknown[2:7] = b"-lhx-"
        unknown[1] = sum(unknown[2:unknown[0] + 2]) & 255
        pack = self.open(bytes(unknown) + good, "b.lha")
        self.assertEqual([flags & ABI["ARCHIVE_UNKNOWN"] for *_, flags in pack.entries], [ABI["ARCHIVE_UNKNOWN"], 0])
        self.refused("OS_E_NO_OPERATION", pack.whole, 0)
        self.assertEqual(pack.whole(1), text)

    # ---- RAR ----

    def test_rar(self) -> None:
        for name in ("rar3", "rar3filters", "rar3solid", "rar3text", "rar5", "rar5solid", "rar5blake", "rar5copies"):
            pack = self.open(rars.sample(name), "a.rar")
            folder = ABI["ARCHIVE_FOLDER"]
            self.assertEqual({path: size for path, size, _, flags in pack.entries if not flags & folder}, {path: len(data) for path, data in rars.FILES.items()}, name)
            self.assertEqual({path for path, *_, flags in pack.entries if flags & folder}, {"a", "a/b", "Музыка"}, name)
            self.assertEqual(pack.marks, ABI["ARCHIVE_WHOLE"] if name in ("rar3solid", "rar3text", "rar5solid", "rar5copies") else 0, name)
            if name.startswith("rar5"):                                                 # RAR 5 пишет время по Гринвичу, RAR 3 — местное
                self.assertEqual({when for _, _, when, flags in pack.entries if not flags & folder}, {rars.WHEN}, name)
            order = [path for path in pack.names() if path in rars.FILES]
            for path in order + order[::-1]:                                            # по порядку, а потом с последнего
                self.assertEqual(pack.whole(path), rars.FILES[path], (name, path))
            pack.close()

    def test_rar_from_the_middle(self) -> None:
        """В непрерывном архиве бросают файл на середине, берут другой и возвращаются."""
        for name in ("rar3solid", "rar3text", "rar5solid"):
            pack = self.open(rars.sample(name), "a.rar")
            for path, at, room in (("prog.exe", 5000, 100), ("sound.wav", 0, 9), ("a/b/copy.txt", 40_000, 3000), ("prog.exe", 0, 65_536), ("zero.bin", 49_990, 100), ("readme.txt", 3, 5)):
                self.assertEqual(pack.part(path, at, room), rars.FILES[path][at:at + room], (name, path))
            pack.close()

    def test_rar_refusals(self) -> None:
        for name in ("rar3locked", "rar5locked"):                                       # имена видны, а файлы — под паролем
            pack = self.open(rars.sample(name), "a.rar")
            locked = {path for path, *_, flags in pack.entries if flags & ABI["ARCHIVE_LOCKED"]}
            self.assertEqual(locked, set(rars.FILES), name)
            self.refused("OS_E_DENIED", pack.whole, "prog.exe")
            pack.close()
        for name in ("rar3hidden", "rar5hidden"):                                       # под паролем и имена
            self.refused("OS_E_DENIED", self.open, rars.sample(name), "a.rar")
        for name in ("rar3part", "rar5part"):                                           # часть многотомного
            pack = self.open(rars.sample(name), "a.rar")
            self.assertEqual([flags & ABI["ARCHIVE_UNKNOWN"] for *_, flags in pack.entries], [ABI["ARCHIVE_UNKNOWN"]], name)
            self.refused("OS_E_NO_OPERATION", pack.whole, 0)
            pack.close()

    def test_rar_damaged(self) -> None:
        for name in ("rar3", "rar5"):
            data = bytearray(rars.sample(name))
            data[data.index(b"copy.txt") + 3000] ^= 0x10                                # данные первого файла
            pack = self.open(bytes(data), "a.rar")
            self.refused("OS_E_BAD_VALUE", pack.whole, "a/b/copy.txt")
            for path in ("prog.exe", "Музыка/Группа крови.txt"):
                self.assertEqual(pack.whole(path), rars.FILES[path], (name, path))
            pack.close()
            pack = self.open(rars.sample(name)[:12_000], "b.rar")                       # хвоста нет: видно то, что осталось
            self.assertEqual(pack.names()[0], "a/b/copy.txt")
            self.assertEqual(pack.whole(0), rars.FILES["a/b/copy.txt"])
            self.refused("OS_E_BAD_VALUE", pack.whole, len(pack.entries) - 1)
            pack.close()
        for name in ("rar3solid", "rar5solid"):                                         # в непрерывном за испорченным не прочесть и остальные
            data = bytearray(rars.sample(name))
            data[data.index(b"prog.exe") + 4000] ^= 0x10
            pack = self.open(bytes(data), "c.rar")
            self.assertEqual(pack.whole("a/b/copy.txt"), rars.FILES["a/b/copy.txt"])
            self.refused("OS_E_BAD_VALUE", pack.whole, "prog.exe")
            self.assertEqual(pack.whole("readme.txt"), rars.FILES["readme.txt"])
            pack.close()
        for broken in (rars.sample("rar5")[:8], rars.sample("rar3")[:20] + bytes(400), b"Rar!\x1a\x07\x01\x00" + bytes(300)):
            self.refused("OS_E_BAD_VALUE", self.open, broken, "d.rar")

    # ---- Служба ----

    def test_several_at_once(self) -> None:
        packs = [self.open(zipped({"n": NOISE[n:]}), f"{n}.zip") for n in range(4)]
        self.refused("OS_E_FULL", self.open, zipped(), "5.zip")
        for got, n in zip(self.pool.map(lambda pack: pack.whole("n"), packs), range(4)):
            self.assertEqual(got, NOISE[n:])
        packs[1].close()
        self.assertEqual(self.open(zipped(), "5.zip").whole("readme.txt"), FILES["readme.txt"])
        self.assertLessEqual(self.runner.started.count("zip"), 5)

    def test_closed_archive_is_free(self) -> None:
        """Закрыли — файл архива сразу свободен, а модуль берёт следующую работу."""
        pack = self.open(zipped())
        pack.part("noise.bin", 0, 100)                                                  # файл не дочитан: модуль ждёт на середине
        pack.close()
        self.assertEqual(self.files.open_files, {})
        self.refused("OS_E_BAD_VALUE", pack.part, "noise.bin", 0)
        self.assertEqual(self.open(zipped(), "b.zip").whole("noise.bin"), NOISE)
        self.assertEqual(self.runner.started, ["zip"])

    def test_program_left(self) -> None:
        other = Client("other", host.PROGRAM, "files")
        self.open(zipped(), app=other).part("noise.bin", 0, 100)
        other.stop()
        self.assertTrue(self.closed())
        self.assertEqual(self.open(zipped()).whole("noise.bin"), NOISE)

    def test_needs_the_right(self) -> None:
        poor = Client("poor", host.PROGRAM, "")
        self.addCleanup(poor.stop)
        self.refused("OS_E_DENIED", self.open, zipped(), app=poor)

    def test_disk_fails(self) -> None:
        pack = self.open(zipped())
        self.files.broken.add("/evo/a.zip")
        self.refused("OS_E_IO", pack.whole, "noise.bin")
        self.files.broken.clear()                                                       # диск снова отвечает — и архив читается
        self.assertEqual(pack.whole("noise.bin"), NOISE)

    def test_long_wait_is_not_a_fault(self) -> None:
        """Архив держат открытым и долго ничего не просят: модуль не завис, это мы заставляем его ждать."""
        pack = self.open(zipped())
        pack.part("noise.bin", 0, 100)
        for _ in range(5):
            host.advance(60_000)
            time.sleep(0.05)
        self.assertEqual(pack.whole("noise.bin"), NOISE)

    # ---- Плохой модуль ----

    def liar(self):
        """Архив, за модуль которого говорит проверка. Ответ — будущий результат открытия, программа модуля, её связь и номер работы."""
        for file, data in {"format.txt": b"kind archive\nformat zzz Zed\nstarts 5A 5A\n",
                           "program.elf": host.program_file(name="zzz", version="0.1.0", needs=("codec.archive",))}.items():
            self.files.files[f"/sys/SYSTEM31/FORMATS/Zed.format/{file}"] = data
        host.advance(3000)
        self.files.files["/evo/a.zzz"] = b"ZZ" + bytes(100)
        asked = self.pool.submit(Reader, self.app, self.link, "/evo/a.zzz")
        end = time.monotonic() + 5
        while not (found := [p for p in host.programs() if p.name == "zzz"]):
            self.assertLess(time.monotonic(), end)
            time.sleep(0.005)
        link = found[-1].open("codec.archive")
        _, raw = found[-1].call(link, ABI["CODEC_NEXT"], room=JOB.size)
        return asked, found[-1], link, JOB.unpack(raw)[0]

    def test_module_lies_about_names(self) -> None:
        asked, module, link, job = self.liar()
        entry = lambda name, size=None: ENTRY.pack(1, 0, 0, 0, len(name) if size is None else size) + name + bytes(-len(name) % 4)   # noqa: E731
        for raw in (entry(b"../x"), entry(b"/x"), entry(b"x/"), entry(b"a//b"), entry(b"a\\b"), entry(b"a\0b"), entry(b"\xff"), entry(b""), entry(b"abc", 9), entry(b"abc")[:-1], b"123"):
            self.refused("OS_E_BAD_VALUE", module.call, link, ABI["CODEC_ARCHIVE_LIST"], job, data=raw)
        module.call(link, ABI["CODEC_DONE"], job, ABI["OS_E_BAD_VALUE"] & 0xFFFFFFFF)
        self.refused("OS_E_BAD_VALUE", asked.result, 5)

    def test_module_dies(self) -> None:
        asked, module, link, job = self.liar()
        module.call(link, ABI["CODEC_ARCHIVE_LIST"], job, data=ENTRY.pack(9, 0, 0, 0, 1) + b"x\0\0\0")
        self.refused("OS_E_NO_OPERATION", module.call, link, ABI["CODEC_ARCHIVE_PUT"], job, data=b"early", timeout=2000)   # архив ещё не открыт
        module.call(link, ABI["CODEC_ARCHIVE_HEAD"], job, 0xFF)
        pack = asked.result(5)
        self.assertEqual((pack.entries, pack.marks), ([("x", 9, 0, 0)], ABI["ARCHIVE_WHOLE"]))
        got = self.pool.submit(pack.whole, "x")
        self.assertEqual(module.call(link, ABI["CODEC_ARCHIVE_WAIT"], job, 0)[0][0], 0)
        module.call(link, ABI["CODEC_ARCHIVE_PUT"], job, data=b"half")
        module.stop()
        self.refused("OS_E_BAD_MODULE", got.result, 5)
        self.refused("OS_E_BAD_MODULE", pack.part, "x", 0)
        pack.close()
        self.assertTrue(self.closed())


if __name__ == "__main__":
    unittest.main()
