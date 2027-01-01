"""Служба smb: знакомство, вход, подписи, общие папки."""
import os
import socket
import struct
import time
import unittest

from smbbench import ABI, PASSWORD, USER, SmbTest, advance, host
from smbclient import (CLOSE, CREATE, ECHO, FOLDER, LOGOFF, MORE, NEW, OPEN, QUERY, R, READ, RW, SAME, SPNEGO_OID, TREE, UNTREE, Smb, Status, der, wide)
from test_shelves import Librarian

DIALECTS = ((0x0202,), (0x0210,), (0x0300,), (0x0302,), (0x0311,))
TRD = bytes(range(256)) * 2000


class LoginTest(SmbTest):
    def dialects(self, signed) -> None:
        for dialects in DIALECTS + ((0x0202, 0x0210, 0x0300, 0x0302, 0x0311),):
            client = self.client(dialects=dialects, signed=signed)
            self.assertEqual(client.dialect, max(dialects))
            self.assertEqual(client.most, 65536 if dialects == (0x0202,) else 262144)
            self.assertEqual(client.max_read, client.most)
            self.assertEqual(client.max_write, 65536)
            step = client.most if not client.aes or not signed else 9001                 # AES на Python считается долго
            size = 400_001 if step > 9001 else 20_000
            client.put_file("проба", TRD[:size], min(step, client.max_write))
            self.assertEqual(client.get_file("проба", step), TRD[:size])
            client.ask(LOGOFF, b"\4\0\0\0")
            self.refused(0xC0000203, client.create, "проба")
            client.close()

    def test_every_dialect(self) -> None:
        self.dialects(None)

    def test_every_dialect_signed(self) -> None:
        self.dialects(True)

    def test_every_dialect_strict(self) -> None:
        self.dialects("require")

    def test_signing_ways(self) -> None:
        for offered, chosen in (((0, 1, 2), 0), ((1, 2), 1), ((2, 1, 0), 0), ((1,), 1), ((), None)):
            client = self.client(signing=offered, signed="require", dialects=(0x0311,))
            self.assertEqual(client.contexts.get(8), None if chosen is None else struct.pack("<HH", 1, chosen))
            self.assertEqual(client.aes, chosen != 0)
            self.assertEqual(client.contexts[2], b"\1\0\0\0")                           # шифровать не умеем и не обещаем
            self.assertEqual(client.get_file("ЧИТАЙ.TXT"), b"abc\r\n")

    def test_ways_to_log_in(self) -> None:
        for more in ({"wrapped": False}, {"kerberos": True}, {"exchange": False}, {"domain": ""}, {"user": USER.upper()}, {"user": USER.lower()}, {"domain": "OS31"}):
            client = self.client(signed="require", **more)
            self.assertEqual(client.get_file("ЧИТАЙ.TXT"), b"abc\r\n", more)
            client.close()
        self.assertIn(wide("OS31"), client.about)

    def test_refusals(self) -> None:
        for more, code in (({"password": "мимо"}, 0xC000006D), ({"user": "никто"}, 0xC000006D), ({"user": "", "password": ""}, 0xC000006D)):
            self.refused(code, self.client, **more)
            advance(700_000)                                                            # чтобы ошибки не копились
        for spoil in ("mic", "proof", "v1", "list"):
            client = self.client(share=None, login=False)
            self.refused(0xC000006D, client.login, spoil=spoil)
            client.tree_id = 1
            self.refused(0xC0000203, client.create, "ЧИТАЙ.TXT")
            client.login()                                                              # на том же соединении можно попробовать ещё раз
            self.assertEqual(client.tree("evo").get_file("ЧИТАЙ.TXT"), b"abc\r\n")
            client.close()

    def test_guessing_is_slow(self) -> None:
        for _ in range(5):
            self.refused(0xC000006D, self.client, password="мимо")
        client = self.client(share=None, login=False, password="мимо")
        client.socket.settimeout(0.6)
        with self.assertRaises(TimeoutError):
            client.login()
        advance(2100)
        client.socket.settimeout(20)
        self.assertEqual(struct.unpack_from("<I", client.get(), 8)[0], 0xC000006D)
        self.assertEqual(self.client().get_file("ЧИТАЙ.TXT"), b"abc\r\n")               # верный пароль пускает сразу

    def test_again_on_the_same_session(self) -> None:
        client = self.client(signed=True)
        file = client.create("ЧИТАЙ.TXT")
        client.login()
        self.assertEqual(client.read(file, 0, 100), b"abc\r\n")                         # ключи и файлы прежние

    def test_bad_signature(self) -> None:
        client = self.client(signed="require")
        good = client.key
        client.key = bytes(16)
        client.signed = True
        number = client.send(ECHO, b"\4\0\0\0")
        client.key = good
        self.assertEqual(client.wait(number)[0], 0xC0000022)
        client.key = bytes(16)
        number = client.send(CREATE, client.create_body("ЧИТАЙ.TXT"))
        client.key = good
        self.assertEqual(client.wait(number)[0], 0xC0000022)
        client.signed = None                                                            # обещал подписывать всё — и не подписал
        self.refused(0xC0000022, client.create, "ЧИТАЙ.TXT")

    def test_old_hello(self) -> None:
        for names, dialect in ((b"\2NT LM 0.12\0\2SMB 2.002\0\2SMB 2.???\0", 0x0311), (b"\2NT LM 0.12\0\2SMB 2.002\0", 0x0202)):
            client = self.client(old_hello=names)
            self.assertEqual(client.dialect, dialect)
            self.assertEqual(client.get_file("ЧИТАЙ.TXT"), b"abc\r\n")
        with self.assertRaises(ConnectionError):
            self.client(old_hello=b"\2NT LM 0.12\0")

    def test_validate_negotiate(self) -> None:
        for dialects in DIALECTS[1:4]:
            client = self.client(dialects=dialects)
            self.assertEqual((client.server[7] >> 4, client.server[8] >> 6), (4, 2))
            question = struct.pack("<I16sHH", 0x7F, client.guid, 1, len(dialects)) + struct.pack("<H", *dialects)
            answer = client.ioctl(0x00140204, question, sign=True)
            self.assertEqual(answer, struct.pack("<I16sHH", client.abilities, client.server, client.mode, client.dialect))
            with self.assertRaises(ConnectionError):
                client.ioctl(0x00140204, question[:-2] + b"\2\2", sign=True)            # по дороге кто-то подменил версии

    def test_silence_and_garbage(self) -> None:
        silent = socket.create_connection(("127.0.0.1", self.net.ports[445]), timeout=20)
        time.sleep(0.2)
        advance(61_000)
        self.assertEqual(silent.recv(10), b"")
        for data in (b"\0\0\0\x10" + bytes(16), b"\0\xFF\xFF\xFF", b"\0\0\0\x50\xFESMB" + bytes(76), b"GET / HTTP/1.0\r\n\r\n", b"\0\0\0\0"):
            with socket.create_connection(("127.0.0.1", self.net.ports[445]), timeout=20) as wild:
                wild.sendall(data)
                try:
                    self.assertEqual(wild.recv(100), b"")
                except ConnectionResetError:
                    pass                                                                # тоже «до свидания», только резче
        client = self.client(share=None, login=False)
        self.assertEqual(client.setup(b"")[0], 0xC000000D)
        for token in (der(0x60, SPNEGO_OID, b"\xA0\x84\xFF\xFF\xFF\xFF"), b"NTLMSSP\0\3\0\0\0"):   # второе — конец входа без начала
            client.session = 0
            self.assertEqual(client.setup(token)[0], 0xC000000D)
        self.assertEqual(self.client().get_file("ЧИТАЙ.TXT"), b"abc\r\n")

    def test_idle(self) -> None:
        busy, idle = self.client(), self.client()
        file = busy.create("ЧИТАЙ.TXT")
        time.sleep(0.2)
        advance(901_000)
        self.assertEqual(idle.socket.recv(10), b"")
        self.assertEqual(busy.read(file, 0, 10), b"abc\r\n")

    def test_return_after_a_cut(self) -> None:
        old = self.client()
        old.create("ИГРЫ\\b.scl", RW, share=0)
        other = self.client()
        self.refused(0xC0000043, other.create, "ИГРЫ\\b.scl")
        fresh = self.client(previous=old.session)
        fresh.create("ИГРЫ\\b.scl", RW, share=0)                                        # прежнее соединение файл уже отпустило
        self.assertEqual(old.socket.recv(10), b"")

    def test_many_guests(self) -> None:
        guests = [self.client() for _ in range(8)]
        self.assertEqual(self.state(), (ABI["SHARE_ON"], 8))
        with self.assertRaises(ConnectionError):
            self.client()
        self.assertTrue(all(guest.get_file("ЧИТАЙ.TXT") for guest in guests))

    def test_new_password(self) -> None:
        client = self.client()
        self.settings.put("smb.password", "другой", ABI["SETTINGS_SECRET"])
        self.assertEqual(client.socket.recv(10), b"")
        self.until(lambda: self.state() == (ABI["SHARE_ON"], 0))
        self.refused(0xC000006D, self.client)
        self.assertEqual(self.client(password="другой").get_file("ЧИТАЙ.TXT"), b"abc\r\n")


class SharesTest(SmbTest):
    def test_trees(self) -> None:
        client = self.client(None)
        self.refused(0xC00000CC, client.tree, "нет")
        self.refused(0xC00000CC, client.tree, "tang")
        first, access = client.tree("EVO").tree_id, client.tree_access
        self.assertEqual((client.kind, access), (1, 0x1F01FF))
        self.assertEqual((client.tree("sys").kind, client.tree_access), (1, 0x1200A9))
        self.assertEqual(client.tree("IPC$").kind, 2)
        client.tree_id = first
        file = client.create("ЧИТАЙ.TXT")
        client.ask(UNTREE, b"\4\0\0\0")
        self.refused(0xC00000C9, client.create, "ЧИТАЙ.TXT")
        self.refused(0xC0000128, client.read, file, 0, 10)

    def test_system_disk_is_read_only(self) -> None:
        service = self.program("system.write files files.write", host.SERVICE)
        service.folder("/sys/папка")
        service.put("/sys/папка/файл", b"12345")
        client = self.client("sys")
        self.assertEqual(client.get_file("папка\\файл"), b"12345")
        for name, access, disposition in (("новый", RW, NEW), ("папка\\файл", RW, OPEN), ("папка\\файл", 0x110080, OPEN), ("папка\\файл", R, 5), ("новый", R, 3)):
            self.refused(0xC0000022, client.create, name, access, disposition)
        file = client.create("папка\\файл", 0x2000000)
        self.refused(0xC0000022, client.write, file, 0, b"x")
        self.refused(0xC0000022, client.set, file, 13, b"\1")
        self.assertEqual(struct.unpack_from("<I", client.query(file, 2, 5))[0] & 0x80000, 0x80000)

    def rpc(self, client: Smb, pipe: bytes, number: int, args: bytes, how: str = "ioctl") -> bytes:
        body = struct.pack("<IHH", len(args), 0, number) + args
        packet = struct.pack("<BBBBIHHI", 5, 0, 0, 3, 0x10, 16 + len(body), 0, 7) + body
        if how == "ioctl":
            answer = client.ioctl(0x0011C017, packet, pipe)
        else:
            for part in (packet[:10], packet[10:]):
                client.write(pipe, 0, part)
            answer = b""
            while True:
                answer += client.read(pipe, 0, 40)
                if client.status == 0:
                    break
        self.assertEqual((answer[2], struct.unpack_from("<H", answer, 8)[0], struct.unpack_from("<I", answer, 12)[0]), (2, len(answer), 7))
        return answer[24:]

    def bind(self, client: Smb) -> bytes:
        pipe = client.create("srvsvc", 0x12019F)
        srvsvc, ndr, ndr64 = (bytes.fromhex(text) for text in ("c84f324b7016d30112785a47bf6ee18803000000", "045d888aeb1cc9119fe808002b10486002000000", "33057171babe37498319b5dbef9ccc3601000000"))
        contexts = b"".join(struct.pack("<HBB", i, 1, 0) + srvsvc + way for i, way in enumerate((ndr, ndr64)))
        body = struct.pack("<HHIBBH", 4280, 4280, 0, 2, 0, 0) + contexts
        answer = client.ioctl(0x0011C017, struct.pack("<BBBBIHHI", 5, 0, 11, 3, 0x10, 16 + len(body), 0, 1) + body, pipe)
        at = (26 + struct.unpack_from("<H", answer, 24)[0] + 3) // 4 * 4
        self.assertEqual((answer[2], answer[at]), (12, 2))
        self.assertEqual([struct.unpack_from("<HH", answer, at + 4 + 24 * i) for i in range(2)], [(0, 0), (2, 2)])
        self.assertEqual(answer[at + 8:at + 28], ndr)
        return pipe

    @staticmethod
    def text(value: str) -> bytes:
        data = (value + "\0").encode("utf-16-le")
        return (struct.pack("<III", len(data) // 2, 0, len(data) // 2) + data).ljust((12 + len(data) + 3) // 4 * 4, b"\0")

    def test_system_disk_is_not_listed(self) -> None:
        client = self.client("IPC$")
        ask = struct.pack("<I", 1) + self.text("os31") + struct.pack("<IIIIIIII", 1, 1, 1, 0, 0, 0xFFFFFFFF, 1, 0)
        listed = lambda: "sys\0".encode("utf-16-le") in self.rpc(client, self.bind(client), 15, ask, "ioctl")  # noqa: E731
        self.assertFalse(listed())
        self.client("sys")                                                              # но по имени открывается
        self.settings.put("explorer.system", "yes")
        self.assertTrue(listed())

    def test_library_is_not_shared(self) -> None:
        """Диски библиотеки — результат поиска, а не диски: в списке их нет и по имени не открыть."""
        self.processes.append(Librarian(["media", "pictures"], {"media": {"песня": "/evo/ЧИТАЙ.TXT"}, "pictures": {}}))
        self.assertIn("media", self.app.list("/"))                                       # на самой плате диск есть
        client = self.client("IPC$")
        ask = struct.pack("<I", 1) + self.text("os31") + struct.pack("<IIIIIIII", 1, 1, 1, 0, 0, 0xFFFFFFFF, 1, 0)
        answer = self.rpc(client, self.bind(client), 15, ask, "ioctl")
        for name, there in (("evo", True), ("media", False), ("pictures", False)):
            self.assertEqual(f"{name}\0".encode("utf-16-le") in answer, there, name)
            if not there: self.refused(0xC00000CC, client.tree, name)

    def test_list_of_shares(self) -> None:
        self.settings.put("explorer.system", "yes")
        client = self.client("IPC$")
        self.refused(0xC0000034, client.create, "wkssvc", 0x12019F)
        pipe = self.bind(client)
        for how in ("ioctl", "write"):
            answer = self.rpc(client, pipe, 15, struct.pack("<I", 1) + self.text(r"\\os31") + struct.pack("<IIIIIIII", 1, 1, 1, 0, 0, 0xFFFFFFFF, 1, 0), how)
            level, _, _, count, _, size = struct.unpack_from("<6I", answer)
            self.assertEqual((level, count, size), (1, 3, 3))
            kinds = [struct.unpack_from("<I", answer, 24 + 12 * i + 4)[0] for i in range(3)]
            texts, at = [], 24 + 36
            for _ in range(6):
                full, zero, real = struct.unpack_from("<III", answer, at)
                self.assertEqual((full, zero), (real, 0))
                texts.append(answer[at + 12:at + 12 + 2 * real].decode("utf-16-le"))
                at = (at + 12 + 2 * real + 3) // 4 * 4
            self.assertEqual((texts[::2], kinds), (["sys\0", "evo\0", "IPC$\0"], [0, 0, 0x80000003]))
            self.assertEqual(struct.unpack_from("<IIII", answer, at)[0::3], (3, 0))
            self.assertEqual(len(answer), at + 16)
        self.refused(0xC00000D9, client.read, pipe, 0, 100)
        for name, status in (("EVO", 0), ("ipc$", 0), ("нет", 2310)):
            for level in (0, 1, 2):
                answer = self.rpc(client, pipe, 16, struct.pack("<I", 0) + self.text(name) + struct.pack("<I", level))
                self.assertEqual((struct.unpack_from("<I", answer)[0], struct.unpack("<I", answer[-4:])[0]), (level, status))
        answer = self.rpc(client, pipe, 21, struct.pack("<II", 0, 101))
        self.assertIn("os31".encode("utf-16-le"), answer)
        bad = struct.pack("<BBBBIHHIIHH", 5, 0, 0, 3, 0x10, 24, 0, 9, 0, 0, 99)
        self.assertEqual(struct.unpack_from("<BBBBIHHIIHHI", client.ioctl(0x0011C017, bad, pipe))[2::9], (3, 0x1C010002))

    def test_disk_goes_away(self) -> None:
        client = self.client()
        file = client.create("ЧИТАЙ.TXT")
        self.disk.set(present=0)
        self.app.check("/evo")
        self.assertRaises(Status, client.read, file, 0, 10)
        self.assertRaises(Status, client.create, "ИГРЫ\\b.scl")
        self.refused(0xC00000CC, client.tree, "evo")
        self.assertEqual(client.tree("sys").list("").keys() - {"settings.txt"}, set())


if __name__ == "__main__":
    unittest.main()
