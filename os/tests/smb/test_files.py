"""Служба smb: файлы и папки."""
import random
import struct
import threading
import time
import unittest

from smbbench import ABI, F, NOW, SmbTest, advance, host, images, text_time
from smbclient import (ALL, CLOSE, CREATE, DELETE_ON_CLOSE, ECHO, FILE, FLUSH, FOLDER, LIST, NEW, OPEN, OPEN_IF, OVERWRITE, OVERWRITE_IF, QUERY, R, READ, RW, SAME, SET, W, Smb, Status, wide)
from winnet import N

TRD = bytes(range(256)) * 2000
NOT_FOUND, NO_PATH, EXISTS, SHARING, DENIED, IS_FOLDER, NOT_FOLDER, BAD_NAME = 0xC0000034, 0xC000003A, 0xC0000035, 0xC0000043, 0xC0000022, 0xC00000BA, 0xC0000103, 0xC0000033
ADDED, REMOVED, MODIFIED, OLD, NEW_NAME = 1, 2, 3, 4, 5


class TaleTest(SmbTest):
    """О том, что он передаёт, сервер рассказывает службе net: из этого оболочка рисует виджет."""

    def test_there_and_back(self) -> None:
        body, client = random.Random(1).randbytes(1500000), self.client()
        self.net.slow = 0.05
        client.put_file("Песни.wav", body, step=65536, announce=True)                   # Проводник сразу говорит, сколько будет всего
        there, self.net.tales = self.net.tales, []
        self.assertEqual(client.get_file("Песни.wav", step=65536), body)
        self.net.slow = 0
        for tales, way in ((there, "COMES"), (self.net.tales, "GOES")):
            self.assertEqual({(tale["number"], tale["name"], tale["way"], tale["total"], tale["peer"]) for tale in tales},
                             {(tales[0]["number"], "Песни.wav", N[way], len(body), "127.0.0.1")})
            self.assertEqual((tales[0]["state"], tales[-1]["state"], tales[-1]["done"]), (N["FLOW_RUNS"], N["FLOW_DONE"], len(body)))


class OpenTest(SmbTest):
    def test_dispositions(self) -> None:
        client = self.client()
        for name, disposition, code in (("нет", OPEN, NOT_FOUND), ("нет", OVERWRITE, NOT_FOUND), ("нет\\x", OPEN, NO_PATH), ("нет\\x", NEW, NO_PATH), ("ЧИТАЙ.TXT", NEW, EXISTS),
                                        ("ИГРЫ", OVERWRITE_IF, IS_FOLDER), ("a?b", OPEN, BAD_NAME), ("a:b", NEW, BAD_NAME), ("..\\sys", OPEN, BAD_NAME), ("a/b", OPEN, BAD_NAME)):
            self.refused(code, client.create, name, RW, disposition)
        self.refused(IS_FOLDER, client.create, "ИГРЫ", R, OPEN, FILE)
        self.refused(NOT_FOLDER, client.create, "ЧИТАЙ.TXT", R, OPEN, FOLDER)
        self.refused(0xC000000D, client.create, "ЧИТАЙ.TXT", R, 6)
        self.refused(0xC0000061, client.create, "ЧИТАЙ.TXT", 0x1000000)
        for name, disposition, action, size in (("читай.txt", OPEN, 1, 5), ("ЧИТАЙ.TXT", OPEN_IF, 1, 5), ("ЧИТАЙ.TXT::$DATA", OPEN, 1, 5), ("ЧИТАЙ.TXT. .", OPEN, 1, 5), ("ЧИТАЙ.TXT", OVERWRITE, 3, 0),
                                                ("новый", OPEN_IF, 2, 0), ("второй", OVERWRITE_IF, 2, 0), ("второй", 0, 0, 0), ("", OPEN, 1, 0), ("\\ИГРЫ\\b.scl", OPEN, 1, 0)):
            file = client.create(name, RW, disposition)
            self.assertEqual((client.made["action"], client.made["size"]), (action, size), (name, disposition))
            client.end(file)
        client.end(client.create("папка", R, NEW, FOLDER))
        self.assertEqual((client.made["attributes"], client.made["action"]), (0x10, 2))
        self.assertIn("папка", self.app.list("/evo"))

    def test_sharing(self) -> None:
        a, b = self.client(), self.client()
        name = "ИГРЫ\\Очень длинное имя.trd"
        for first, share, second, other, ok in ((R, 1, R, 1, True), (R, 1, R, 7, True), (R, 1, RW, 7, False), (R, 7, RW, 1, True), (RW, 7, R, 1, False), (RW, 7, RW, 3, True),
                                                (RW, 0, R, 7, False), (RW, 0, 0x80, 0, True), (0x80, 0, RW, 0, True), (R, 3, 0x110080, 7, False), (R, 7, 0x110080, 7, True)):
            file = a.create(name, first, share=share)
            if ok:
                b.end(b.create(name, second, share=other))
            else:
                self.refused(SHARING, b.create, name, second, share=other)
            a.end(file)
        # Трое держат один файл, один из них пишет — остальные видят написанное сразу.
        files = [client.create(name, access) for client, access in ((a, R), (b, RW), (a, R))]
        b.write(files[1], 0, b"HELLO")
        self.assertEqual([a.read(files[0], 0, 6), a.read(files[2], 0, 6)], [b"HELLO\5"] * 2)
        b.end(files[1])
        a.end(files[0])
        self.assertEqual(a.read(files[2], 0, 6), b"HELLO\5")

    def test_program_holds_the_file(self) -> None:
        client = self.client()
        number, _ = self.app.open_file("/evo/ЧИТАЙ.TXT", F["FOR_WRITE"])
        self.refused(SHARING, client.create, "ЧИТАЙ.TXT")
        client.end(client.create("ЧИТАЙ.TXT", 0x80))                                    # узнать дату можно и у занятого
        self.app.close_file(number)
        client.end(client.create("ЧИТАЙ.TXT"))

    def test_read_only_mark(self) -> None:
        client = self.client()
        client.end(client.create("защищён", RW, NEW, attributes=3))
        self.assertEqual(client.list("")["защищён"]["attributes"], 0x23)
        self.refused(DENIED, client.create, "защищён", RW)
        self.refused(DENIED, client.create, "защищён", R, OVERWRITE_IF)
        self.refused(0xC0000121, client.remove, "защищён")
        self.refused(0xC0000121, client.create, "защищён", 0x110080, OPEN, DELETE_ON_CLOSE)
        file = client.create("защищён", 0x180)
        client.set(file, 4, struct.pack("<QQQQII", 0, 0, 0, 0, 0x80, 0))
        client.end(file)
        client.remove("защищён")
        self.assertNotIn("защищён", self.app.list("/evo"))

    def test_extra_answers(self) -> None:
        client = self.client()
        file = client.create("ЧИТАЙ.TXT", R, contexts=((b"DHnQ", bytes(16)), (b"MxAc", b""), (b"QFid", b""), (b"RqLs", bytes(32))))
        self.assertEqual(client.extra[b"MxAc"], struct.pack("<II", 0, ALL))
        number = struct.unpack_from("<Q", client.extra[b"QFid"])[0]
        self.assertEqual(set(client.extra), {b"MxAc", b"QFid"})
        self.assertEqual({number}, {struct.unpack("<Q", client.query(file, 1, 6))[0], client.list("")["ЧИТАЙ.TXT"]["number"]})
        client.create("ЧИТАЙ.TXT", 0x2000000)
        self.assertEqual(client.extra, {})

    def test_extra_questions_in_a_circle(self) -> None:
        """Попутные вопросы идут цепочкой, и каждый говорит, где следующий. Гость назвал место не кратное восьми или за концом — цепочка кончилась."""
        client = self.client()
        for step in (1, 7, 20, 0xFFFFFFF8, 0x7FFFFFF8, 4096):
            body = bytearray(client.create_body("ЧИТАЙ.TXT", R, contexts=((b"MxAc", b""), (b"QFid", b""))))
            at = body.index(b"MxAc") - 16
            struct.pack_into("<I", body, at, step)
            try:
                client.ask(CREATE, bytes(body))
            except Status:
                pass
            client.ask(ECHO, b"\4\0\0\0")                                              # служба жива и отвечает

    def test_too_many(self) -> None:
        client = self.client()
        files = [client.create("ЧИТАЙ.TXT", 0x80) for _ in range(512)]
        self.refused(0xC000011F, client.create, "ЧИТАЙ.TXT", 0x80)
        client.end(files[0])
        client.create("ЧИТАЙ.TXT", 0x80)


class DataTest(SmbTest):
    def test_read(self) -> None:
        client = self.client()
        file = client.create("ИГРЫ\\Очень длинное имя.trd")
        for at, size in ((0, 1), (0, 262144), (511_990, 100), (511_999, 1), (77, 70000), (0, 0), (600_000, 0)):
            self.assertEqual(client.read(file, at, size), TRD[at:at + size])
        for at, size, least in ((512_000, 1, 0), (1 << 40, 100, 0), (511_990, 100, 11)):
            self.refused(0xC0000011, client.read, file, at, size, least)
        self.refused(0xC000000D, client.read, file, 0, 262145)
        self.refused(DENIED, client.write, file, 0, b"x")
        self.refused(0xC0000128, client.read, bytes(16), 0, 1)
        self.refused(0xC0000010, client.read, client.create("ИГРЫ"), 0, 1)

    def test_write(self) -> None:
        client, dice = self.client(), random.Random(1)
        for size in (0, 1, 65536, 262144, 700_001):
            for announce in (False, True):
                data = dice.randbytes(size)
                client.put_file("файл", data, dice.choice((65536, 262144, 100_000)), announce=announce)
                self.assertEqual(self.app.get("/evo/файл"), data)
        file = client.create("файл", RW)
        client.write(file, 700_001 + 5000, b"end")                                      # между прежним концом и новым — нули
        client.write(file, 10, b"middle")
        client.end(file)
        expected = bytearray(data + bytes(5000) + b"end")
        expected[10:16] = b"middle"
        self.assertEqual(self.app.get("/evo/файл"), bytes(expected))
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_announced_size(self) -> None:
        """Проводник сперва объявляет размер. Пока данных нет, на диск нули не пишем — но всем показываем обещанное."""
        client = self.client()
        file = client.create("файл", RW, NEW)
        client.set(file, 20, struct.pack("<Q", 5_000_000))
        self.assertEqual(client.list("")["файл"]["size"], 5_000_000)
        self.assertEqual(struct.unpack_from("<QQ", client.query(file, 1, 5))[1], 5_000_000)
        client.write(file, 0, b"start")
        self.assertEqual(client.read(file, 0, 10), b"start" + bytes(5))
        self.assertEqual(client.read(file, 4_999_990, 100), bytes(10))
        self.assertLess(self.app.stat("/evo/файл")[1], 100)
        self.assertEqual(client.end(file, 1)["size"], 5_000_000)
        self.assertEqual(self.app.get("/evo/файл"), b"start" + bytes(4_999_995))
        file = client.create("файл", RW)
        client.set(file, 20, struct.pack("<Q", 3))
        client.set(file, 20, struct.pack("<Q", 8))
        self.assertEqual(client.read(file, 0, 10), b"sta" + bytes(5))
        client.set(file, 19, struct.pack("<Q", 100_000))                                # занять место — не значит вырасти
        self.assertEqual(client.end(file, 1)["size"], 8)
        file = client.create("файл", RW)
        client.set(file, 19, struct.pack("<Q", 2))
        client.end(file)
        self.assertEqual(self.app.get("/evo/файл"), b"st")

    def test_no_space(self) -> None:
        client = self.client()
        file = client.create("большой", RW, NEW)
        self.refused(0xC000007F, client.set, file, 20, struct.pack("<Q", 60_000_000))
        self.refused(0xC0000904, client.set, file, 20, struct.pack("<Q", 1 << 32))
        self.refused(0xC0000904, client.write, file, (1 << 32) - 1, b"12")
        free = self.app.space("/evo")[1] * 1024
        self.app.put("/evo/почти всё", bytes(free - 100_000))
        self.refused(0xC000007F, client.write, file, 0, bytes(200_000))
        client.end(file)
        client.remove("большой")
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_flush(self) -> None:
        client = self.client()
        file = client.create("файл", RW, NEW)
        client.write(file, 0, b"12345")
        client.flush(file)
        self.assertEqual(self.app.stat("/evo/файл")[1], 5)
        client.flush(client.create("ИГРЫ"))

    def test_locks(self) -> None:
        a, b = self.client(), self.client()
        name = "ИГРЫ\\Очень длинное имя.trd"
        mine, his, own = a.create(name, RW), b.create(name, RW), a.create(name, RW)
        self.assertEqual(a.wait(a.lock(mine, (100, 50, 2 | 16)))[0], 0)
        for file, at, size, ok in ((mine, 100, 50, True), (his, 0, 100, True), (his, 99, 2, False), (his, 149, 1, False), (his, 150, 10, True), (own, 120, 1, False)):
            client = b if file is his else a
            for action in (lambda: client.read(file, at, size), lambda: client.write(file, at, TRD[at:at + size])):
                action() if ok else self.refused(0xC0000054, action)
        self.assertEqual(b.wait(b.lock(his, (140, 100, 1 | 16)))[0], 0xC0000055)
        waiting = b.lock(his, (140, 100, 2))                                            # этот согласен подождать
        self.assertEqual(b.ask(ECHO, b"\4\0\0\0")[64], 4)
        self.assertNotIn(waiting, b.late)
        self.assertEqual(a.wait(a.lock(mine, (100, 50, 4)))[0], 0)
        self.assertEqual(b.wait(waiting)[0], 0)
        self.refused(0xC0000054, a.read, mine, 239, 1)
        self.assertEqual(a.wait(a.lock(mine, (100, 50, 4)))[0], 0xC000007E)
        waiting = a.lock(mine, (0, 1000, 2))
        a.raw(a.head(12, flags=2, message=waiting) [:32] + struct.pack("<Q", 0) + a.head(12, message=waiting)[40:] + b"\4\0\0\0")   # не тот номер — не отменять
        a.ask(ECHO, b"\4\0\0\0")
        self.assertNotIn(waiting, a.late)
        a.raw(a.head(12, message=waiting) + b"\4\0\0\0")
        self.assertEqual(a.wait(waiting)[0], 0xC0000120)
        waiting = a.lock(mine, (0, 1000, 2))
        a.ask(ECHO, b"\4\0\0\0")
        b.close()                                                                       # замки пропавшего клиента снимаются сами
        self.assertEqual(a.wait(waiting)[0], 0)
        self.assertEqual(a.wait(a.lock(mine, (5000, 10, 1 | 16)))[0], 0)
        self.assertEqual(a.wait(a.lock(own, (5000, 10, 1 | 16)))[0], 0)                 # читать вместе можно
        self.refused(0xC0000054, a.write, mine, 5000, b"x")

    def test_copy_inside(self) -> None:
        client = self.client()
        source, target = client.create("ИГРЫ\\Очень длинное имя.trd"), client.create("копия", RW, NEW)
        key = client.ioctl(0x00140078, file=source, room=32)[:24]
        chunks = lambda *list_: key + struct.pack("<II", len(list_), 0) + b"".join(struct.pack("<QQII", *c, 0) for c in list_)   # noqa: E731
        answer = client.ioctl(0x001440F2, chunks((0, 0, 300_000), (300_000, 300_000, 212_000)), target, 12)
        self.assertEqual(struct.unpack("<III", answer), (2, 0, 512_000))
        client.end(target)
        self.assertEqual(self.app.get("/evo/копия"), TRD)
        target = client.create("копия", RW)
        for bad, code in ((chunks((0, 0, 2 << 20)), 0xC000000D), (chunks((511_999, 0, 2)), 0xC000000D), (bytes(24) + chunks((0, 0, 1))[24:], NOT_FOUND)):
            error = self.refused(code, client.ioctl, 0x001440F2, bad, target, 12)
        self.refused(0xC0000010, client.ioctl, 0x00090073, b"", target)
        self.refused(0xC000019C, client.ioctl, 0x00060194, bytes(10))


class FolderTest(SmbTest):
    def test_list(self) -> None:
        client = self.client()
        tree = client.list("")
        self.assertEqual({name: entry["attributes"] for name, entry in tree.items()}, {"ЧИТАЙ.TXT": 0x20, "ИГРЫ": 0x10, "Пусто": 0x10})
        for class_ in (1, 2, 3, 12, 37, 38):
            found = client.list("ИГРЫ", class_=class_)
            self.assertEqual(set(found), set(self.tree["ИГРЫ"]))
            if class_ != 12:
                self.assertEqual((found["Очень длинное имя.trd"]["size"], found["Очень длинное имя.trd"]["room"]), (512_000, 512_000))
                self.assertEqual(found["b.scl"]["written"], self.app.stat("/evo/ИГРЫ/b.scl")[2])
        for mask, names in (("*.trd", {"Очень длинное имя.trd"}), ("*.*", set(self.tree["ИГРЫ"])), ("B.SCL", {"b.scl"}), ("?.scl", {"b.scl"}), ("<.scl", {"b.scl"}), ("нет", set())):
            self.assertEqual(set(client.list("ИГРЫ", mask)), names)
        self.assertEqual(client.list("Пусто"), {})
        file = client.create("Пусто")
        self.assertEqual([entry["name"] for entry in client.list_some(file)], [".", ".."])
        self.refused(0x80000006, client.list_some, file)
        self.assertEqual(len(client.list_some(file, flags=1)), 2)
        self.assertEqual(len(client.list_some(file, flags=3)), 1)                       # по одной
        self.refused(0xC0000004, client.list_some, file, room=64, flags=1)
        for more, code in (({"class_": 60}, 0xC0000003), ({"room": 262145}, 0xC000000D)):  # список уже прочитан до конца, но ошибка — про вопрос
            self.refused(code, client.list_some, file, **more)

    def test_long_list(self) -> None:
        self.app.folder("/evo/много")
        for i in range(700):
            self.app.put(f"/evo/много/файл с длинным именем номер {i:04}.txt", b"")
        client = self.client()
        for room in (700, 65536, 262144):
            self.assertEqual(len(client.list("много", room=room)), 700)

    def test_delete(self) -> None:
        client, other = self.client(), self.client()
        client.remove("ЧИТАЙ.TXT")
        client.remove("Пусто", FOLDER)
        self.refused(0xC0000101, client.remove, "ИГРЫ")
        self.refused(0xC0000121, client.remove, "")
        file, second = client.create("ИГРЫ\\b.scl", ALL), other.create("ИГРЫ\\b.scl", 0x80)
        client.set(file, 13, b"\1")
        self.refused(0xC0000056, other.create, "ИГРЫ\\b.scl")
        self.assertEqual(client.query(file, 1, 5)[20], 1)
        client.set(file, 13, b"\0")                                                     # передумал
        other.end(other.create("ИГРЫ\\b.scl"))
        client.set(file, 13, b"\1")
        client.end(file)
        self.assertIn("b.scl", self.app.list("/evo/ИГРЫ"))                              # ещё открыт у второго
        other.end(second)
        self.assertNotIn("b.scl", self.app.list("/evo/ИГРЫ"))
        client.end(client.create("временный", 0x130080 | RW, NEW, DELETE_ON_CLOSE))
        self.assertEqual(set(self.app.list("/evo")), {"ИГРЫ"})

    def test_links(self) -> None:
        """Ссылку клиент видит файлом XSym — так её узнают macOS и Linux. Удаляя папку, сквозь неё никто не пройдёт."""
        self.app.link("/evo/Пусто/игры", "../ИГРЫ")
        client = self.client()
        found = client.list("Пусто")
        self.assertEqual((found["игры"]["attributes"] & 0x10, found["игры"]["size"]), (0, 1067))
        file = client.create("Пусто\\игры", RW)
        data = client.read(file, 0, 2000)
        self.assertEqual((len(data), data[:10]), (1067, b"XSym\n0011\n"))
        client.end(file)
        file = client.create("ссылка", RW, NEW)                                         # так ссылку создаёт сама macOS
        client.write(file, 0, data)
        client.end(file)
        self.assertEqual(self.app.real("/evo/ссылка", F["ITSELF"]), "../ИГРЫ")
        file = client.create("ссылка", 0x110080 | RW)
        client.rename(file, "Пусто\\вторая")
        client.end(file)
        self.app.link("/evo/Пусто/ЧИТАЙ.TXT", "/evo/ЧИТАЙ.TXT")
        file = client.create("Пусто\\ЧИТАЙ.TXT", 0x110080 | RW)
        self.refused(DENIED, client.rename, file, "ЧИТАЙ.TXT", True)                    # ярлык поверх своего файла: файла бы не стало
        client.end(file)
        self.assertEqual(self.app.get("/evo/ЧИТАЙ.TXT"), b"abc\r\n")
        for name in ("Пусто\\вторая", "Пусто\\игры", "Пусто\\ЧИТАЙ.TXT"):
            client.remove(name)
        client.remove("Пусто", FOLDER)
        self.assertEqual(set(self.app.list("/evo/ИГРЫ")), set(self.tree["ИГРЫ"]))

    def test_rename(self) -> None:
        client = self.client()
        file = client.create("ЧИТАЙ.TXT", 0x110080 | RW)
        client.write(file, 5, b"more")
        client.rename(file, "Другое имя.txt")
        client.write(file, 9, b"!")                                                     # открытый файл переименовали, а писать можно и дальше
        self.assertEqual(client.query(file, 1, 9)[4:].decode("utf-16-le"), "\\Другое имя.txt")
        client.rename(file, "ДРУГОЕ ИМЯ.TXT")                                           # только размер букв
        self.assertIn("ДРУГОЕ ИМЯ.TXT", self.app.list("/evo"))
        self.refused(EXISTS, client.rename, file, "ИГРЫ\\b.scl")
        self.refused(DENIED, client.rename, file, "Пусто", True)
        client.rename(file, "\\ИГРЫ\\B.SCL", True)
        client.end(file)
        self.assertEqual(self.app.get("/evo/ИГРЫ/b.scl"), b"abc\r\nmore!")
        folder, inside = client.create("ИГРЫ", 0x110080), client.create("ИГРЫ\\b.scl", RW)
        self.refused(DENIED, client.rename, folder, "ИГРЫ\\внутрь себя")
        self.refused(NO_PATH, client.rename, folder, "нет\\ИГРЫ")
        client.rename(folder, "Пусто\\Программы")
        client.write(inside, 0, b"ABC")                                                 # файл внутри переехал вместе с папкой
        self.assertEqual(client.query(inside, 1, 9)[4:].decode("utf-16-le"), "\\Пусто\\Программы\\b.scl")
        client.end(inside)
        self.assertEqual(self.app.get("/evo/Пусто/Программы/b.scl"), b"ABC\r\nmore!")
        self.refused(DENIED, client.rename, client.create("", 0x110080), "x")
        self.refused(DENIED, client.rename, client.create("Пусто", 0x80), "x")          # открыт без права удалять

    def test_times_and_marks(self) -> None:
        client = self.client()
        windows = lambda t: (t + 11644473600) * 10**7                                   # noqa: E731
        when = text_time((2001, 2, 3, 4, 5, 6))
        file = client.create("ЧИТАЙ.TXT", ALL)
        client.write(file, 0, b"X")
        client.set(file, 4, struct.pack("<QQQQII", windows(1), 0, windows(when), 0, 6, 0))
        self.assertEqual(client.end(file, 1)["written"], when)
        entry = client.list("")["ЧИТАЙ.TXT"]
        self.assertEqual((entry["written"], entry["attributes"]), (when, 0x26))
        self.assertEqual(self.app.stat("/evo/ЧИТАЙ.TXT")[2], when)
        file = client.create("ЧИТАЙ.TXT", ALL)
        client.set(file, 4, struct.pack("<QQQQII", 0, 0, 2**64 - 1, 2**64 - 2, 0, 0))   # «ничего не менять»
        self.assertEqual(client.end(file, 1)["written"], when)
        self.refused(DENIED, client.set, client.create("ЧИТАЙ.TXT", R), 4, bytes(40))

    def test_information(self) -> None:
        client = self.client()
        file, folder = client.create("ИГРЫ\\Очень длинное имя.trd"), client.create("ИГРЫ")
        sizes = {4: 40, 5: 24, 6: 8, 7: 4, 8: 4, 14: 8, 16: 4, 17: 4, 28: 16, 34: 56, 35: 8, 59: 24}
        for class_, size in sizes.items():
            self.assertEqual(len(client.query(file, 1, class_)), size, class_)
            self.refused(0xC0000004, client.query, file, 1, class_, size - 1)
        everything = client.query(file, 1, 18)
        name = "\\ИГРЫ\\Очень длинное имя.trd"
        self.assertEqual(everything[100:].decode("utf-16-le"), name)
        self.assertEqual(len(client.query(file, 1, 18, 110, good=(0x80000005,))), 110)
        self.assertEqual(client.query(file, 1, 48)[4:].decode("utf-16-le"), name[1:])
        self.assertEqual(struct.unpack_from("<IIQQ", client.query(file, 1, 22)), (0, 14, 512_000, 512_000))
        self.assertEqual(client.query(folder, 1, 22), b"")
        self.assertEqual(client.query(folder, 1, 5)[20:22], b"\0\1")
        self.refused(NOT_FOUND, client.query, file, 1, 21)
        self.refused(0xC0000003, client.query, file, 1, 77)
        self.refused(0xC00000BB, client.query, file, 3, 0)
        total, free, sectors, sector = struct.unpack("<QQII", client.query(file, 2, 3))
        self.assertEqual((total * sectors * sector // 1024, free * sectors * sector // 1024), tuple(value // 4 * 4 for value in self.app.space("/evo")))
        self.assertEqual(struct.unpack_from("<QQQII", client.query(file, 2, 7)), (total, free, free, sectors, sector))
        self.assertEqual(client.query(file, 2, 5)[12:].decode("utf-16-le"), "FAT32")
        self.assertEqual(client.query(file, 2, 4), struct.pack("<II", 7, 0x20))
        self.assertGreaterEqual(len(client.query(file, 2, 1)), 24)
        self.assertEqual(len(client.query(file, 2, 11)), 28)
        self.refused(0xC0000003, client.query, file, 2, 99)

    def test_compounds(self) -> None:
        client = self.client(signed="require")
        body = client.create_body("ИГРЫ")
        listing = struct.pack("<HBBI16sHHI", 33, 37, 0, 0, SAME, 96, 2, 65536) + wide("*")
        close = struct.pack("<HHI16s", 24, 0, 0, SAME)
        answers = client.compound((CREATE, body), (LIST, listing), (LIST, listing), (CLOSE, close))
        self.assertEqual([status for status, _ in answers], [0, 0, 0x80000006, 0])
        answers = client.compound((CREATE, client.create_body("нет")), (LIST, listing), (CLOSE, close))
        self.assertEqual([status for status, _ in answers], [NOT_FOUND] * 3)            # не открылся — и остальным та же ошибка
        answers = client.compound((CREATE, body), (CREATE, client.create_body("ЧИТАЙ.TXT")), related=False)
        self.assertEqual([status for status, _ in answers], [0, 0])
        file = client.create("ЧИТАЙ.TXT")
        ask = lambda class_: struct.pack("<HBBIHHIII16s", 41, 2, class_, 1000, 0, 0, 0, 0, 0, file) + b"\0"   # noqa: E731
        answers = client.compound((QUERY, ask(1)), (QUERY, ask(5)), related=False)
        self.assertEqual([status for status, _ in answers], [0, 0])


class WatchTest(SmbTest):
    def test_changes(self) -> None:
        client, other = self.client(), self.client(signed=True)
        root, games = client.create(""), client.create("ИГРЫ")
        wide_, narrow = client.notify(root, True, filter_=0x1F), client.notify(games)
        client.ask(ECHO, b"\4\0\0\0")
        self.assertEqual(client.late, {})
        other.put_file("ИГРЫ\\новый", b"123")
        self.assertEqual(client.events(narrow), [(ADDED, "новый")])
        self.assertEqual(client.events(wide_), [(ADDED, "ИГРЫ\\новый")])
        self.assertEqual(client.events(client.notify(root, True, filter_=0x1F)), [(MODIFIED, "ИГРЫ\\новый")])   # случилось между вопросами
        self.assertEqual(client.events(client.notify(games)), [(MODIFIED, "новый")])
        number = client.notify(games)
        file = other.create("ИГРЫ\\новый", 0x110080)
        other.rename(file, "ИГРЫ\\старый")
        self.assertEqual(client.events(number), [(OLD, "новый"), (NEW_NAME, "старый")])
        other.rename(file, "старый")
        self.assertEqual(client.events(client.notify(games)), [(REMOVED, "старый")])
        other.end(file)
        client.events(client.notify(root, True))
        other.remove("старый")
        self.assertEqual(client.events(client.notify(root, True)), [(REMOVED, "старый")])
        other.end(other.create("папка", R, NEW, FOLDER))
        self.assertEqual(client.events(client.notify(root, True)), [(ADDED, "папка")])

    def test_ends(self) -> None:
        client, other = self.client(), self.client()
        folder = client.create("Пусто")
        number = client.notify(folder)
        client.ask(ECHO, b"\4\0\0\0")
        client.raw(struct.pack("<4sHHIHHIIQQQ16s", b"\xFESMB", 64, 0, 0, 12, 0, 2, 0, number, client.promised, client.session, bytes(16)) + b"\4\0\0\0")
        self.refused(0xC0000120, client.events, number)
        number = client.notify(folder)
        client.end(folder)
        self.assertEqual(client.wait(number)[0], 0x10B)
        folder = client.create("Пусто")
        number = client.notify(folder)
        client.ask(ECHO, b"\4\0\0\0")
        other.remove("Пусто")                                                           # папку удаляют: кто следил, должен её отпустить
        self.refused(0xC0000056, client.events, number)
        client.end(folder)
        self.assertNotIn("Пусто", self.app.list("/evo"))
        self.refused(0xC000000D, client.events, client.notify(client.create("ЧИТАЙ.TXT")))

    def test_too_much_news(self) -> None:
        client = self.client()
        root = client.create("")
        number = client.notify(root)
        for i in range(300):
            client.end(client.create(f"f{i}", RW, NEW))
            if i == 0:
                self.assertEqual(client.events(number), [(ADDED, "f0")])
        self.assertEqual(client.wait(client.notify(root))[0], 0x10C)                    # не уместилось: перечитай папку
        client.end(client.create("ещё", RW, NEW))
        self.assertEqual(client.wait(client.notify(root, room=8))[0], 0x10C)

    def test_watcher_left(self) -> None:
        client, other = self.client(), self.client()
        client.notify(client.create(""))
        client.ask(ECHO, b"\4\0\0\0")
        client.close()
        for i in range(5):
            other.put_file(f"g{i}", b"1")


class HardTest(SmbTest):
    def test_cut_in_the_middle(self) -> None:
        client, other = self.client(), self.client()
        file = client.create("обрыв", RW, NEW, share=0)
        client.set(file, 20, struct.pack("<Q", 20_000_000))
        client.write(file, 0, b"z" * 100_000)
        client.close()
        self.until(lambda: self.state()[1] == 1)
        data = other.get_file("обрыв")
        self.assertEqual(data, b"z" * 100_000)                                          # сколько пришло, столько и есть
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_outstanding(self) -> None:
        """Windows шлёт много вопросов, не дожидаясь ответов."""
        client = self.client()
        file = client.create("ИГРЫ\\Очень длинное имя.trd")
        self.assertGreaterEqual(client.credits - client.message, 30)
        numbers = [(at, client.send(READ, struct.pack("<HBBIQ16sIIIHHB", 49, 0x50, 0, 60_000, at, file, 0, 0, 0, 0, 0, 0))) for at in range(0, 480_000, 60_000)]
        for at, number in numbers:
            status, answer = client.wait(number)
            self.assertEqual((status, answer[80:]), (0, TRD[at:at + 60_000]))
        for _ in range(300):                                                            # кредиты не кончаются и не копятся без меры
            client.ask(ECHO, b"\4\0\0\0")
            self.assertTrue(1 <= client.credits - client.message <= 64)

    def test_all_at_once(self) -> None:
        troubles = []

        def work(number: int) -> None:
            try:
                dice, client = random.Random(number), self.client(signed=number % 2 == 0)
                client.end(client.create(f"{number}", R, NEW, FOLDER))
                for turn in range(5):
                    data = dice.randbytes(dice.randrange(200_000))
                    name = f"{number}\\{turn}"
                    client.put_file(name, data, announce=turn % 2 == 0)
                    if client.get_file(name) != data:
                        troubles.append((number, turn))
                    shared = client.create("общий", RW, OPEN_IF)
                    client.write(shared, number * 100, bytes((number + 1,)) * 100)
                    client.end(shared)
                if len(client.list(f"{number}")) != 5:
                    troubles.append((number, "список"))
                for turn in range(5):
                    client.remove(f"{number}\\{turn}")
                client.remove(f"{number}")
            except Exception as error:
                troubles.append((number, repr(error)))

        threads = [threading.Thread(target=work, args=(i,)) for i in range(7)]
        [t.start() for t in threads]
        [t.join() for t in threads]
        self.assertEqual(troubles, [])
        self.assertEqual(self.app.get("/evo/общий"), b"".join(bytes((i + 1,)) * 100 for i in range(7)))
        self.assertEqual(set(self.app.list("/evo")), set(self.tree) | {"общий"})
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_memory_comes_back(self) -> None:
        def visit() -> None:
            client = self.client()
            client.notify(client.create(""))
            client.put_file("проба", TRD)
            self.assertEqual(client.get_file("проба"), TRD)
            client.list("ИГРЫ")
            client.create("ИГРЫ\\b.scl", RW)                                            # уходит, не закрыв
            client.close()
        for _ in range(3):
            visit()
        self.empty()
        self.empty()
        before = self.server.memory()
        for _ in range(12):
            visit()
        self.empty()
        self.empty()
        after = self.server.memory()
        self.assertLess(abs(after[1] - before[1]), 12, (before, after))
        self.assertLess(abs(after[0] - before[0]), 40_000, (before, after))

    def test_spoiled_messages(self) -> None:
        """Верные сообщения, в которых испорчены случайные места: служба отвечает ошибкой или прощается, но не падает."""
        dice = random.Random(5)
        self.app.put("/evo/жертва", TRD)
        client = None
        for turn in range(1500):
            if client is None:
                client = self.client()
                client.socket.settimeout(20)
                file, folder = client.create("жертва", ALL, OPEN_IF), client.create("ИГРЫ", R, OPEN_IF, FOLDER)
            bodies = ((CREATE, client.create_body("ИГРЫ\\b.scl", RW, OPEN_IF, contexts=((b"MxAc", b""), (b"QFid", b"")))), (READ, struct.pack("<HBBIQ16sIIIHHB", 49, 0x50, 0, 1000, 0, file, 0, 0, 0, 0, 0, 0)),
                      (9, struct.pack("<HHIQ16sIIHHI", 49, 112, 100, 0, file, 0, 0, 0, 0, 0) + bytes(100)), (LIST, struct.pack("<HBBI16sHHI", 33, 37, 1, 0, folder, 96, 2, 65536) + wide("*")),
                      (QUERY, struct.pack("<HBBIHHIII16s", 41, 1, 18, 1000, 0, 0, 0, 0, 0, file) + b"\0"), (SET, struct.pack("<HBBIHHI16s", 33, 1, 10, 28, 96, 0, 0, file) + struct.pack("<B7xQI", 1, 0, 8) + wide("abcd")),
                      (10, struct.pack("<HHI16sQQII", 48, 1, 0, file, 0, 10, 18, 0)), (11, struct.pack("<HHI16sIIIIIIII", 57, 0, 0x001440F2, file, 120, 56, 0, 0, 0, 12, 1, 0) + bytes(56)),
                      (15, struct.pack("<HHI16sII", 32, 1, 1000, folder, 0x1F, 0)), (3, struct.pack("<HHHH", 9, 0, 72, 10) + wide("\\\\a\\b")[:10]), (FLUSH, struct.pack("<HHI16s", 24, 0, 0, file)))
            command, body = dice.choice(bodies)
            data = bytearray(client.head(command) + body)
            for _ in range(dice.choice((1, 1, 2, 5))):
                data[dice.choice((dice.randrange(16, len(data)), dice.randrange(64, len(data))))] = dice.choice((0, 1, 2, 0x7F, 0x80, 0xFF, dice.randrange(256)))
            if dice.random() < 0.1:
                del data[dice.randrange(66, len(data) + 1):]
            try:
                client.raw(bytes(data))
                client.ask(ECHO, b"\4\0\0\0")
            except (OSError, Status, AssertionError):
                client.close()
                client = None
        self.client().list("")
        self.assertEqual(self.state()[0], ABI["SHARE_ON"])


class ExFatTest(SmbTest):
    kind = "exfat"

    def test_exfat(self) -> None:
        client = self.client()
        self.assertEqual(client.query(client.create(""), 2, 5)[12:].decode("utf-16-le"), "exFAT")
        client.put_file("папка-имя.bin", TRD, announce=True)
        self.assertEqual(client.get_file("папка-имя.bin"), TRD)
        file = client.create("огромный", RW, NEW)
        self.refused(0xC000007F, client.set, file, 20, struct.pack("<Q", 1 << 33))      # места нет, но сам размер годится
        client.end(file)
        self.app.flush("/evo")
        self.sound(self.disk.image())


if __name__ == "__main__":
    unittest.main()
