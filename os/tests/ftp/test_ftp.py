"""Служба ftp: команды, передача, имена."""
import ctypes as ct
import ftplib
import io
import random
import select
import socket
import threading
import time
import unittest

from ftpbench import ABI, F, NOW, PASSWORD, USER, FtpTest, advance, host, text_time
from test_shelves import Librarian
from winnet import N

TRD = bytes(range(256)) * 2000


class TalkTest(FtpTest):
    def test_login(self) -> None:
        client = self.raw(login=False)
        self.assertTrue(client.hello.startswith(b"220"))
        for line in ("PWD", "LIST", "PASV", "RETR /evo/x", "DELE /evo/x", "STAT"):
            self.assertTrue(client.ask(line).startswith(b"530"), line)
        for user, password in (("никто", PASSWORD), (USER, "мимо"), ("", "")):
            other = self.raw(login=False)
            self.assertTrue(other.ask("USER " + user).startswith(b"331"))
            self.assertTrue(other.ask("PASS " + password).startswith(b"530"))
            self.assertTrue(other.ask("PWD").startswith(b"530"))
        self.assertTrue(client.ask("USER " + USER).startswith(b"331"))
        self.assertTrue(client.ask("PASS " + PASSWORD).startswith(b"230"))
        self.assertTrue(client.ask("PWD").startswith(b'257 "/"'))
        self.assertTrue(client.ask("USER other").startswith(b"331"))                    # начал входить заново — уже не внутри
        self.assertTrue(client.ask("PWD").startswith(b"530"))
        self.assertTrue(client.ask("QUIT").startswith(b"221"))
        self.assertEqual(client.file.read(), b"")

    def test_guessing_is_slow(self) -> None:
        for turn in range(2):
            client = self.raw(login=False)
            for _ in range(3):
                client.ask("USER " + USER)
                if turn == 1 and _ == 2:
                    break
                self.assertTrue(client.ask("PASS мимо").startswith(b"530"))
            if turn == 0:
                self.assertEqual(client.file.read(), b"")                               # три ошибки — до свидания
        client.say("PASS мимо")
        client.socket.settimeout(0.5)
        with self.assertRaises(TimeoutError):
            client.socket.recv(100)
        advance(2100)
        client.socket.settimeout(20)
        self.assertTrue(client.socket.recv(100).startswith(b"530"))
        self.assertTrue(any("5 in a row" in line for line in host.journal()))

    def test_guessing_from_many_addresses(self) -> None:
        """Адресов в домашней сети можно взять сколько угодно. Двадцать ошибок на всех — и ждёт даже тот, кто ошибся впервые."""
        for number in range(19):
            client = self.raw(login=False, source=f"127.0.0.{number + 10}")
            client.ask("USER " + USER)
            self.assertTrue(client.ask("PASS мимо").startswith(b"530"))
            client.close()
        self.assertTrue(self.raw(source="127.0.0.40").ask("PWD").startswith(b"257"))    # верный пароль не ждёт
        for number in (50, 51):
            client = self.raw(login=False, source=f"127.0.0.{number}")
            client.ask("USER " + USER)
            client.say("PASS мимо")
        client.socket.settimeout(0.5)
        with self.assertRaises(TimeoutError):
            client.socket.recv(100)
        advance(2100)
        client.socket.settimeout(20)
        self.assertTrue(client.socket.recv(100).startswith(b"530"))

    def test_small_commands(self) -> None:
        client = self.raw()
        for line, code in (("SYST", 215), ("NOOP", 200), ("noop", 200), ("TYPE I", 200), ("TYPE A N", 200), ("TYPE E", 504), ("MODE S", 200), ("MODE B", 504), ("STRU F", 200),
                           ("ALLO 5", 202), ("HELP", 214), ("REST x", 501), ("REST 5", 350), ("ABOR", 226), ("CWD /нет", 550), ("CWD /evo/ЧИТАЙ.TXT", 550), ("CWD evo", 250),
                           ("PWD", 257), ("CWD ИГРЫ", 250), ("CDUP", 250), ("PWD", 257), ("CWD ../../..", 250), ("PWD", 257), ("RNTO x", 503), ("XYZ", 502), ("", 502), ("AUTH TLS", 502),
                           ("RETR /evo/ЧИТАЙ.TXT", 425), ("PORT 1,2,3,4,5,6", 504), ("PORT 1,2,3", 501), ("PORT 127,0,0,1,0,80", 504), ("EPRT |2|::1|5000|", 501), ("EPSV 2", 522),
                           ("SIZE /evo/ЧИТАЙ.TXT", 213), ("SIZE /evo/ИГРЫ", 550), ("MDTM /нет", 550), ("MLST /evo", 250), ("STAT", 211), ("SITE CHMOD 1 x", 502)):
            self.assertEqual(client.ask(line)[:3], str(code).encode(), line)
        self.assertIn(b" UTF8\r\n", client.ask("FEAT"))
        self.assertTrue(client.ask("X" * 5000).startswith(b"500"))
        self.assertTrue(client.ask("NOOP").startswith(b"200"))
        client.socket.sendall(b"NO")                                                    # команда кусками, и две сразу
        time.sleep(0.05)
        client.socket.sendall(b"OP\r\nNOOP\n")
        self.assertEqual((client.answer()[:3], client.answer()[:3]), (b"200", b"200"))

    def test_silence(self) -> None:
        client, stranger = self.raw(), self.raw(login=False)
        client.ask("NOOP")
        time.sleep(0.2)
        advance(61_000)
        self.assertTrue(stranger.answer().startswith(b"421"))
        advance(240_000)
        self.assertTrue(client.answer().startswith(b"421"))

    def test_many_guests(self) -> None:
        guests = [self.raw() for _ in range(10)]
        self.assertEqual(self.state(), (ABI["SHARE_ON"], 10))
        self.assertTrue(self.raw(login=False).hello.startswith(b"421"))
        self.assertTrue(all(guest.ask("NOOP").startswith(b"200") for guest in guests))
        guests[3].ask("QUIT")
        self.until(lambda: self.raw(login=False).hello.startswith(b"220"))
        ret, _ = self.control.call(self.link, ABI["SHARE_GUEST"], 0)
        self.assertEqual((ret[0], ret[2]), (0x0100007F, 1))


class AccountTest(FtpTest):
    account = False

    def test_closed_until_there_is_a_password(self) -> None:
        self.until(lambda: self.state()[0] == ABI["SHARE_OFF"])
        self.assertNotIn(21, self.net.ports)
        self.settings.put("ftp.user", USER)
        time.sleep(0.1)
        self.assertNotIn(21, self.net.ports)
        self.settings.put("ftp.password", PASSWORD, ABI["SETTINGS_SECRET"])
        self.until(lambda: 21 in self.net.ports and self.state()[0] == ABI["SHARE_ON"])
        first = self.raw()
        self.settings.put("ftp.other", "1")                                             # чужая перемена гостей не трогает
        self.assertTrue(first.ask("NOOP").startswith(b"200"))
        self.settings.put("ftp.password", "другой", ABI["SETTINGS_SECRET"])
        self.assertEqual(first.file.read(), b"")                                        # вошедших по прежнему паролю отключили
        self.until(lambda: self.state() == (ABI["SHARE_ON"], 0))
        second = self.raw(password="другой")
        self.settings.put("ftp.password", None)
        self.assertEqual(second.file.read(), b"")
        self.until(lambda: self.state() == (ABI["SHARE_OFF"], 0))
        with self.assertRaises(OSError):
            socket.create_connection(("127.0.0.1", self.net.ports[21]), timeout=3)

    def test_busy_port(self) -> None:
        self.net.taken.add(21)
        self.settings.put("ftp.user", USER)
        self.settings.put("ftp.password", PASSWORD, ABI["SETTINGS_SECRET"])
        self.until(lambda: self.state()[0] == ABI["SHARE_WAITS"])
        self.net.taken.clear()
        advance(1100)
        self.until(lambda: self.state()[0] == ABI["SHARE_ON"])
        self.raw()


class FilesOverFtpTest(FtpTest):
    def test_system_disk_is_not_listed(self) -> None:
        client = self.ftp()
        self.assertEqual(client.nlst(), ["evo"])
        client.cwd("/sys")                                                              # но по имени открывается
        client.cwd("/")
        self.settings.put("explorer.system", "yes")
        self.assertEqual(client.nlst(), ["sys", "evo"])
        self.settings.put("explorer.system", "no")
        self.assertEqual(client.nlst(), ["evo"])

    def test_library_is_not_shared(self) -> None:
        """Диски библиотеки — результат поиска, а не диски: по FTP их не видно и по имени не открыть. Настоящие файлы — на своих дисках."""
        song = "ИГРЫ/b.scl"
        shelf = Librarian(["media", "pictures"], {"media": {"Все": {"песня": f"/evo/{song}"}}, "pictures": {}})
        self.processes.append(shelf)
        self.assertIn("media", self.app.list("/"))                                       # на самой плате диск есть
        client = self.ftp()
        self.assertEqual(client.nlst(), ["evo"])
        self.assertEqual(client.nlst("/m*"), [])
        self.assertEqual([name for name, _ in client.mlsd("/", ["type"])], ["evo"])
        for ask in (lambda: client.cwd("/media"), lambda: client.nlst("/media"), lambda: client.nlst("/media/Все"), lambda: client.size("/media/Все/песня"),
                    lambda: client.retrbinary("RETR /media/Все/песня", bytes), lambda: client.storbinary("STOR /pictures/письмо.txt", io.BytesIO(b"x")),
                    lambda: client.delete("/media/Все/песня"), lambda: client.mkd("/pictures/новая"), lambda: client.rename("/media/Все/песня", "/evo/песня"),
                    lambda: client.rename(f"/evo/{song}", "/pictures/b.scl")):
            self.refused("550", ask)
        self.assertEqual(client.size(f"/evo/{song}"), 0)                                 # настоящий файл на месте

    def test_lists(self) -> None:
        self.settings.put("explorer.system", "yes")
        client = self.ftp()
        self.assertEqual(client.nlst(), ["sys", "evo"])
        lines = []
        client.retrlines("LIST", lines.append)
        self.assertEqual([(line.split()[0], line.split()[-1]) for line in lines], [("dr-xr-xr-x", "sys"), ("drwxr-xr-x", "evo")])
        names = sorted(self.tree)
        self.assertEqual(sorted(client.nlst("/evo")), names)
        client.cwd("/evo")
        for command in ("LIST", "LIST -la", "LIST -a -l .", "LIST /evo", "LIST /evo/", "LIST -la /evo"):
            lines = []
            client.retrlines(command, lines.append)
            self.assertEqual(sorted(line.split(None, 8)[8] for line in lines), names, command)
        self.assertEqual(client.nlst("*.txt"), ["ЧИТАЙ.TXT"])
        self.assertEqual(client.nlst("/evo/ИГРЫ/*.t?d"), ["Очень длинное имя.trd"])
        self.assertEqual(client.nlst("ИГРЫ/b.scl"), ["b.scl"])
        lines = []
        client.retrlines("LIST ИГРЫ", lines.append)
        self.assertEqual(sorted(int(line.split()[4]) for line in lines), [0, len(TRD)])
        facts = dict(client.mlsd("/evo/ИГРЫ", ["type", "size", "modify"]))
        self.assertEqual((facts["b.scl"]["type"], facts["Очень длинное имя.trd"]["size"]), ("file", str(len(TRD))))
        self.assertEqual(facts["b.scl"]["modify"], time.strftime("%Y%m%d%H%M%S", time.gmtime(self.app.stat("/evo/ИГРЫ/b.scl")[2])))
        self.assertEqual(client.nlst("/evo/Пусто"), [])
        self.refused("550", client.nlst, "/evo/нет")
        self.refused("550", client.nlst, "/tang")

    def test_long_list(self) -> None:
        self.app.folder("/evo/много")
        for i in range(600):
            self.app.put(f"/evo/много/файл с длинным именем номер {i:04}.txt", b"")
        client = self.ftp()
        self.assertEqual(len(client.nlst("/evo/много")), 600)
        self.assertEqual(len(list(client.mlsd("/evo/много"))), 600)

    def test_time_in_list(self) -> None:
        client = self.ftp()
        for when, shown in ((NOW - 3600, "Dec 23 11:00"), (NOW - 400 * 86400, "Nov 18  2025"), (NOW + 5 * 86400, "Dec 28  2026")):
            self.app.path("SET", "/evo/ЧИТАЙ.TXT", F["SET_TIME"], when)
            lines = []
            client.retrlines("LIST /evo/ЧИТАЙ.TXT", lines.append)
            self.assertIn(f" {shown} ЧИТАЙ.TXT", lines[0])

    def test_read(self) -> None:
        for active in (False, True):
            client = self.ftp(active=active)
            self.assertEqual(self.fetch(client, "/evo/ИГРЫ/Очень длинное имя.trd"), TRD)
            self.assertEqual(self.fetch(client, "/evo/ИГРЫ/b.scl"), b"")
            client.cwd("/evo/ИГРЫ")
            self.assertEqual(self.fetch(client, "../читай.txt"), b"abc\r\n")
            for rest in (1, 65535, 65536, 100_001, len(TRD) - 1, len(TRD)):
                self.assertEqual(self.fetch(client, "Очень длинное имя.trd", rest), TRD[rest:])
            self.refused("554", self.fetch, client, "Очень длинное имя.trd", len(TRD) + 1)
            self.assertEqual(self.fetch(client, "../читай.txt"), b"abc\r\n")            # REST действует на одну передачу
            self.refused("550", self.fetch, client, "нет")
            self.refused("550", self.fetch, client, "/evo/ИГРЫ")
            self.assertEqual(client.size("Очень длинное имя.trd"), len(TRD))

    def test_extended_active(self) -> None:
        client = self.raw()
        with socket.create_server(("127.0.0.1", 0)) as server:
            self.assertTrue(client.ask(f"EPRT |1|127.0.0.1|{server.getsockname()[1]}|").startswith(b"200"))
            client.say("RETR /evo/ЧИТАЙ.TXT")
            data, _ = server.accept()
            with data:
                self.assertEqual(data.recv(100), b"abc\r\n")
                self.assertEqual(data.recv(100), b"")
        self.assertTrue(client.answer().startswith(b"150"))
        self.assertTrue(client.answer().startswith(b"226"))

    def test_write(self) -> None:
        client, dice = self.ftp(), random.Random(1)
        for size in (0, 1, 511, 65535, 65536, 65537, 700_000):
            data = dice.randbytes(size)
            client.storbinary("STOR /evo/Новый файл.bin", io.BytesIO(data), blocksize=dice.choice((1000, 8192, 70000)))
            self.assertEqual(self.app.get("/evo/Новый файл.bin"), data)
        client.storbinary("APPE /evo/Новый файл.bin", io.BytesIO(b"hvost"))
        self.assertEqual(self.app.get("/evo/Новый файл.bin"), data + b"hvost")
        client.storbinary("STOR /evo/Новый файл.bin", io.BytesIO("середина".encode()), rest=300_000)
        self.assertEqual(self.app.get("/evo/Новый файл.bin"), data[:300_000] + "середина".encode())
        client.storbinary("APPE /evo/другой", io.BytesIO(b"1"))
        self.assertEqual(self.app.get("/evo/другой"), b"1")
        self.refused("554", lambda: client.storbinary("STOR /evo/другой", io.BytesIO(b"1"), rest=5))
        for path in ("/sys/x", "/x", "/evo", "/"):
            self.refused("550", lambda: client.storbinary("STOR " + path, io.BytesIO(b"1")))
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_folders_and_names(self) -> None:
        client = self.ftp()
        self.assertEqual(client.mkd("/evo/Новая «папка»"), "/evo/Новая «папка»")
        client.cwd("/evo/Новая «папка»")
        client.mkd("a")
        client.mkd("a/b")
        for path in ("1", "a/2", "a/b/3"):
            client.storbinary("STOR " + path, io.BytesIO(path.encode()))
        client.rename("a/2", "a/два")
        self.assertEqual(self.app.get("/evo/Новая «папка»/a/два"), b"a/2")
        client.rename("a/два", "/evo/два")
        self.refused("550", client.rename, "/evo/нет", "/evo/x")
        self.refused("550", client.rename, "/evo/два", "/sys/два")
        self.refused("550", client.delete, "a")                                         # папку — через RMD
        self.refused("550", client.rmd, "1")
        client.cwd("/")
        client.rmd("/evo/Новая «папка»")                                                # со всем, что внутри
        self.refused("550", self.fetch, client, "/evo/Новая «папка»/1")
        client.delete("/evo/два")
        for command in ("DELE /sys/x", "MKD /sys/x", "RMD /evo", "RMD /", "MKD /tang", "RNFR /evo", "MFMT 20200101000000 /sys/x"):
            self.refused("550", client.sendcmd, command)
        self.assertEqual((sorted(self.app.list("/evo")), sorted(self.app.list("/evo/ИГРЫ"))), (sorted(self.tree), sorted(self.tree["ИГРЫ"])))
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_links(self) -> None:
        """Ссылка в списке — ссылка: клиент знает, куда она ведёт, а удаляется она сама, не то, на что указывает."""
        client = self.ftp()
        self.app.link("/evo/Пусто/игры", "../ИГРЫ")
        self.app.link("/evo/Пусто/текст", "/evo/ЧИТАЙ.TXT")
        self.app.link("/evo/система", "/sys")
        lines = []
        client.retrlines("LIST /evo/Пусто", lines.append)
        self.assertEqual(sorted((line[0], line.split(None, 8)[8]) for line in lines), [("l", "игры -> ../ИГРЫ"), ("l", "текст -> /evo/ЧИТАЙ.TXT")])
        self.assertEqual({name: facts["type"] for name, facts in client.mlsd("/evo/Пусто", ["type"])}, {"игры": "OS.unix=symlink", "текст": "OS.unix=symlink"})
        self.assertEqual(sorted(client.nlst("/evo/Пусто/игры")), sorted(self.tree["ИГРЫ"]))
        self.assertEqual(self.fetch(client, "/evo/Пусто/текст"), b"abc\r\n")
        client.cwd("/evo/Пусто/игры")
        self.assertEqual(self.fetch(client, "b.scl"), b"")
        for path in ("/evo/система/x", "/evo/система/settings.txt"):
            self.refused("550", lambda: client.storbinary("STOR " + path, io.BytesIO(b"1")))
        self.refused("550", client.rmd, "/evo/Пусто/игры")
        self.refused("550", client.rename, "/evo/Пусто/текст", "/evo/читай.txt")         # ярлык поверх своего файла: файла бы не стало
        self.assertEqual(self.app.get("/evo/ЧИТАЙ.TXT"), b"abc\r\n")
        client.rename("/evo/Пусто/текст", "/evo/Пусто/другая")
        client.delete("/evo/Пусто/другая")
        client.rmd("/evo/Пусто")                                                        # внутри осталась ссылка на папку
        client.delete("/evo/система")
        self.assertEqual((sorted(self.app.list("/evo")), sorted(self.app.list("/evo/ИГРЫ"))), (sorted(set(self.tree) - {"Пусто"}), sorted(self.tree["ИГРЫ"])))

    def test_quotes(self) -> None:
        client = self.raw()
        self.app.folder("/evo/кавычек нет")
        self.assertEqual(client.ask("MKD /evo/1").split(b" ", 1)[1], b'"/evo/1" created\r\n')
        self.assertTrue(client.ask('MKD /evo/"').startswith(b"550"))                    # такого имени у FAT не бывает

    def test_time(self) -> None:
        client = self.ftp()
        self.assertEqual(client.sendcmd("MFMT 20010203040506 /evo/ЧИТАЙ.TXT"), "213 Modify=20010203040506; /evo/ЧИТАЙ.TXT")
        self.assertEqual(client.sendcmd("MDTM /evo/ЧИТАЙ.TXT"), "213 20010203040506")
        self.assertEqual(self.app.stat("/evo/ЧИТАЙ.TXT")[2], text_time((2001, 2, 3, 4, 5, 6)))
        client.sendcmd("MDTM 20200229235958 /evo/ЧИТАЙ.TXT")
        self.assertEqual(client.sendcmd("MDTM /evo/ЧИТАЙ.TXT"), "213 20200229235958")
        client.sendcmd("MFMT 20200229235958.123 /evo/ЧИТАЙ.TXT")
        for bad in ("MFMT 20210229000000 /evo/ЧИТАЙ.TXT", "MFMT 2001 x", "MFMT 20010203040506"):
            self.refused("501", client.sendcmd, bad)

    def test_disk_troubles(self) -> None:
        client = self.ftp()
        free = self.app.space("/evo")[1] * 1024
        self.app.put("/evo/почти всё", bytes(free - 600_000))
        self.refused("452", lambda: client.storbinary("STOR /evo/не влезет", io.BytesIO(bytes(1_000_000))))
        self.refused("550", client.sendcmd, "MKD /evo/a?b")
        number, _ = self.app.open_file("/evo/ЧИТАЙ.TXT", F["FOR_WRITE"])
        self.refused("550", self.fetch, client, "/evo/ЧИТАЙ.TXT")                       # файл занят
        self.app.close_file(number)
        self.disk.set(present=0)
        self.app.check("/evo")
        self.refused("550", client.nlst, "/evo")
        self.assertEqual(client.nlst("/"), [])


class NamesTest(FtpTest):
    def test_windows_names(self) -> None:
        client = self.ftp("cp1251")                                                     # так говорит Проводник
        self.assertEqual(sorted(client.nlst("/evo")), sorted(self.tree))
        name = "/evo/Я и ёлка — №1.txt"
        client.storbinary("STOR " + name.replace("—", "-"), io.BytesIO(b"1"))
        self.assertIn(name.replace("—", "-")[5:], self.app.list("/evo"))
        letters = "".join(bytes([code]).decode("cp1251", "replace") for code in range(0xA1, 0x100)).replace("\u00AD", "").replace("�", "")
        for part in (letters[:40], letters[40:]):
            client.mkd("/evo/" + part)
            self.assertIn(part, self.app.list("/evo"))
            self.assertIn(part, client.nlst("/evo"))
        raw = self.raw(login=False)
        for line, code in (("USER " + USER, b"331"), ("PASS " + PASSWORD, b"230")):
            self.assertTrue(raw.ask(line.encode("cp1251")).startswith(code))
        self.assertIn("ЧИТАЙ".encode("cp1251"), raw.take("NLST /evo"))
        raw.ask("OPTS UTF8 ON")
        self.assertIn("ЧИТАЙ".encode(), raw.take("NLST /evo"))
        raw.ask("OPTS UTF8 OFF")
        self.assertIn("ЧИТАЙ".encode("cp1251"), raw.take("NLST /evo"))

    def test_name_outside_the_code_page(self) -> None:
        self.app.put("/evo/日本 кот.txt", b"miau")
        raw = self.raw()
        lines = raw.take("NLST /evo").split(b"\r\n")
        self.assertIn("日本 кот.txt".encode(), lines)
        self.assertEqual(raw.take("RETR /evo/".encode() + "日本 кот.txt".encode()), b"miau")

    def test_explorer(self) -> None:
        """WinINet — та библиотека Windows, которой пользуется Проводник."""
        wininet = ct.WinDLL("wininet", use_last_error=True)
        for name in ("InternetOpenW", "InternetConnectW", "FtpFindFirstFileW"):
            getattr(wininet, name).restype = ct.c_void_p
        root = ct.c_void_p(wininet.InternetOpenW("check", 1, None, None, 0))
        for passive in (0x08000000, 0):
            link = ct.c_void_p(wininet.InternetConnectW(root, "127.0.0.1", self.net.ports[21], USER, PASSWORD, 1, passive, 0))
            self.assertTrue(link, ct.get_last_error())
            for call in (lambda: wininet.FtpCreateDirectoryW(link, "/evo/Папка Проводника"), lambda: wininet.FtpSetCurrentDirectoryW(link, "/evo/Папка Проводника")):
                self.assertTrue(call(), ct.get_last_error())
            path = host.BUILD.parent / f"ftp_check_{self.net.ports[21]}.bin"
            path.write_bytes(TRD)
            self.addCleanup(path.unlink, missing_ok=True)
            self.assertTrue(wininet.FtpPutFileW(link, str(path), "Копия ёлки.trd", 0x80000002, 0), ct.get_last_error())
            self.assertEqual(self.app.get("/evo/Папка Проводника/Копия ёлки.trd"), TRD)
            found = ct.create_unicode_buffer(400)                                       # WIN32_FIND_DATAW: имя — с 44-го байта
            search = ct.c_void_p(wininet.FtpFindFirstFileW(link, None, found, 0x80000000, 0))
            self.assertTrue(search, ct.get_last_error())
            self.assertEqual(ct.wstring_at(ct.addressof(found) + 44), "Копия ёлки.trd")
            wininet.InternetCloseHandle(search)
            back = path.with_suffix(".back")
            self.addCleanup(back.unlink, missing_ok=True)
            self.assertTrue(wininet.FtpGetFileW(link, "Копия ёлки.trd", str(back), False, 0, 0x80000002, 0), ct.get_last_error())
            self.assertEqual(back.read_bytes(), TRD)
            self.assertTrue(wininet.FtpRenameFileW(link, "Копия ёлки.trd", "Другое имя.trd"), ct.get_last_error())
            self.assertTrue(wininet.FtpDeleteFileW(link, "Другое имя.trd"), ct.get_last_error())
            wininet.FtpSetCurrentDirectoryW(link, "/evo")
            self.assertTrue(wininet.FtpRemoveDirectoryW(link, "Папка Проводника"), ct.get_last_error())
            self.assertNotIn("Папка Проводника", self.app.list("/evo"))
            wininet.InternetCloseHandle(link)
        wininet.InternetCloseHandle(root)


class TaleTest(FtpTest):
    """О том, что он передаёт, сервер рассказывает службе net: из этого оболочка рисует виджет."""

    def test_big_file(self) -> None:
        body, client = random.Random(1).randbytes(1500000), self.ftp()
        self.app.put("/evo/Песни.wav", body)
        self.net.slow = 0.05
        self.assertEqual(self.fetch(client, "/evo/Песни.wav"), body)
        self.net.slow = 0
        tales = self.net.tales
        self.assertEqual({(tale["number"], tale["name"], tale["way"], tale["total"], tale["pause"], tale["peer"]) for tale in tales},
                         {(tales[0]["number"], "Песни.wav", N["GOES"], len(body), 0, "127.0.0.1")})
        self.assertEqual((tales[0]["state"], tales[-1]["state"], tales[-1]["done"]), (N["FLOW_RUNS"], N["FLOW_DONE"], len(body)))
        self.assertEqual(sorted(tale["done"] for tale in tales), [tale["done"] for tale in tales])

    def test_cut_short(self) -> None:
        client = self.ftp()
        self.app.put("/evo/film.avi", bytes(1500000))
        self.net.slow = 0.05
        data = client.transfercmd("RETR /evo/film.avi")
        self.until(lambda: self.net.tales)
        data.close()
        client.close()
        self.until(lambda: self.net.tales[-1]["state"] == N["FLOW_BROKEN"])

    def test_small_files_are_one_transfer(self) -> None:
        client = self.ftp()
        for number in range(5):
            self.app.put(f"/evo/{number}.jpg", bytes(200000))
        self.net.tales.clear()
        self.net.slow = 0.05
        for _ in range(3):
            for number in range(5):
                self.fetch(client, f"/evo/{number}.jpg")
        self.net.slow = 0
        tales = self.net.tales
        self.assertEqual({(tale["number"], tale["total"], tale["pause"], tale["state"]) for tale in tales}, {(tales[0]["number"], 0, 2, N["FLOW_RUNS"])})
        self.assertGreater(len({tale["name"] for tale in tales}), 1)                    # полоса одна, а имя — нынешнего файла
        self.assertGreater(tales[-1]["done"], 1500000)


class CutTest(FtpTest):
    def test_abort(self) -> None:
        big = bytes(12_000_000)
        self.app.put("/evo/большой", big)
        client = self.raw()
        with client.passive() as data:
            self.assertTrue(client.ask("RETR /evo/большой").startswith(b"150"))
            data.recv(1000)
            client.socket.sendall(b"\xFF\xF4\xFF\xF2ABOR\r\nNOOP\r\n")
            size = 0
            while part := data.recv(1 << 20):
                size += len(part)
            self.assertLess(size, len(big) - 1000)
        self.assertEqual([client.answer()[:3] for _ in range(3)], [b"426", b"226", b"200"])
        with client.passive() as data:
            self.assertTrue(client.ask("STOR /evo/недописан").startswith(b"150"))
            data.sendall(b"x" * 100_000)
            time.sleep(0.3)
            client.say("ABOR")
            self.assertEqual([client.answer()[:3] for _ in range(2)], [b"426", b"226"])
        self.assertEqual(self.app.stat("/evo/недописан")[1], 100_000)                   # начало осталось: клиент может продолжить
        self.assertTrue(client.ask("NOOP").startswith(b"200"))

    def test_lost_connections(self) -> None:
        client = self.raw()
        data = client.passive()
        client.ask("STOR /evo/обрыв")
        data.sendall(b"y" * 5000)
        import struct
        data.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("hh", 1, 0))
        data.close()                                                                    # обрыв, а не конец файла
        self.assertTrue(client.answer().startswith(b"426"))
        data = client.passive()
        client.ask("STOR /evo/ушёл")
        data.sendall(b"z" * 5000)
        client.socket.shutdown(socket.SHUT_RDWR)
        data.close()
        self.until(lambda: "ушёл" in self.app.list("/evo"))
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_nobody_came(self) -> None:
        client = self.raw()
        client.ask("EPSV")
        self.assertTrue(client.ask("RETR /evo/ЧИТАЙ.TXT").startswith(b"150"))
        time.sleep(0.2)
        advance(21_000)
        self.assertTrue(client.answer().startswith(b"425"))
        self.assertTrue(client.ask("RETR /evo/ЧИТАЙ.TXT").startswith(b"425"))           # второй раз тот же порт не ждёт

    def test_slow_receiver(self) -> None:
        self.app.put("/evo/большой", bytes(6_000_000))
        client = self.raw()
        with client.passive():
            self.assertTrue(client.ask("RETR /evo/большой").startswith(b"150"))
            for _ in range(20):                                                         # на занятом ПК служба могла ещё не упереться
                advance(61_000)                                                         # минуту ничего не берёт
                if select.select([client.socket], [], [], 0.5)[0]:
                    break
            self.assertTrue(client.answer().startswith(b"426"))

    def test_net_restarts(self) -> None:
        client = self.raw()
        self.net.stop(restart=True)
        from winnet import Net
        self.net = Net()
        self.until(lambda: 21 in self.net.ports)
        self.raw()
        client.close()

    def test_memory_comes_back(self) -> None:
        def visit() -> None:
            client = self.ftp()
            client.storbinary("STOR /evo/проба", io.BytesIO(TRD))
            self.assertEqual(self.fetch(client, "/evo/проба"), TRD)
            client.nlst("/evo")
            client.quit()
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

    def test_all_at_once(self) -> None:
        troubles = []

        def work(number: int) -> None:
            try:
                dice = random.Random(number)
                client = self.ftp()
                client.mkd(f"/evo/{number}")
                for turn in range(6):
                    data = dice.randbytes(dice.randrange(200_000))
                    client.storbinary(f"STOR /evo/{number}/{turn}", io.BytesIO(data))
                    if self.fetch(client, f"/evo/{number}/{turn}") != data:
                        troubles.append((number, turn))
                if len(client.nlst(f"/evo/{number}")) != 6:
                    troubles.append((number, "список"))
                client.rmd(f"/evo/{number}")
            except Exception as error:
                troubles.append((number, repr(error)))

        threads = [threading.Thread(target=work, args=(i,)) for i in range(8)]
        [t.start() for t in threads]
        [t.join() for t in threads]
        self.assertEqual(troubles, [])
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_garbage(self) -> None:
        dice = random.Random(3)
        verbs = b"USER PASS LIST NLST MLSD MLST CWD RETR STOR RNFR RNTO MKD RMD DELE PORT EPRT REST OPTS MFMT MDTM SIZE TYPE ABOR EPSV PASV".split()
        for turn in range(15):
            client = self.raw()
            for _ in range(40):
                rest = bytes(dice.choice(b"/.*?|,- 0123evoIG\xD0\x98\xFF\xF4\xC0\"%:\t\0") for _ in range(dice.randrange(40)))
                client.say(dice.choice(verbs) + b" " + rest.replace(b"/evo ", b""))
            client.say("QUIT")
            client.socket.settimeout(0.2)
            while True:
                try:
                    if not client.socket.recv(65536):
                        break
                except TimeoutError:
                    advance(21_000)                                                     # служба ждёт второе соединение, а его не будет
                except OSError:
                    break
        self.raw()


if __name__ == "__main__":
    unittest.main()
