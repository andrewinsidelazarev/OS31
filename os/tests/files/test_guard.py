"""Защита физических дисков на время перезагрузки, обновления и передачи Evo."""
import struct
import threading
import time
from collections import namedtuple
from concurrent.futures import ThreadPoolExecutor

from bench import App, E, F, FilesTest, OsError, WRITE, host, images
from audit_support import finish, poll, start


NEMO = "evo-nemo1"
PATH = "/" + NEMO
FILE = PATH + "/A.TXT"
INFO = struct.Struct("<6I24s32s")
Guard = namedtuple("Guard", "process operation permille cookie count can_stop name volume")


def guard(app, action, arg=0, **kwargs):
    return app.do("GUARD", F["GUARD_" + action], arg, **kwargs)


def look(app):
    ret, raw = guard(app, "LOOK", room=INFO.size)
    assert ret == [0] * 4, ret
    return Guard(*INFO.unpack(raw))


def take(app, reason="RESTART"):
    return guard(app, "TAKE", F["BUSY_" + reason])


class GuardTest(FilesTest):
    def setUp(self):
        super().setUp()
        self.shell = self.client("shell", "system.update")

    def client(self, name, rights, kind=host.SERVICE):
        client = App(rights, name=name, kind=kind)
        self.processes.append(client)
        return client

    def owner(self, client, operation, volume="", count=1, can_stop=False):
        g = look(self.shell)
        self.assertEqual(g.process, host.host().host_program_id(client.pointer))
        self.assertEqual(g.operation, F["BUSY_" + operation])
        self.assertEqual(g.name, client.name.encode().ljust(24, b"\0"))
        self.assertEqual(g.volume, volume.encode().ljust(32, b"\0"))
        self.assertEqual((g.count, g.can_stop), (count, int(can_stop)))
        self.assertNotEqual(g.cookie, 0)
        self.assertLessEqual(g.permille, 1000)
        return g.cookie

    def wait_free(self):
        deadline = time.monotonic() + 2
        while True:
            try:
                current = look(self.shell)
            except OsError as error:
                self.assertEqual(error.status, E["NOT_FOUND"])
                return
            if time.monotonic() >= deadline:
                self.fail(f"Осталась блокировка {current}")
            time.sleep(.005)

    def test_rights_and_request_shape(self):
        for caller in (self.program(""), self.program("system.update disk screen.core"),
                       self.client("explorer", "files files.write")):
            self.refuse("DENIED", look, caller)
            self.refuse("DENIED", take, caller)
            self.refuse("DENIED", guard, caller, "DROP")
            self.refuse("DENIED", guard, caller, "STOP", 1)
        self.refuse("BAD_VALUE", self.shell.do, "GUARD", 99)
        self.refuse("BAD_VALUE", guard, self.shell, "TAKE", F["BUSY_READ"])
        self.refuse("BAD_VALUE", guard, self.shell, "TAKE", F["BUSY_SYSTEM"] + 1)
        self.refuse("BAD_VALUE", guard, self.shell, "TAKE", F["BUSY_CORE"], data=b"/evo")
        self.refuse("BAD_VALUE", guard, self.shell, "STOP", 0)
        self.refuse("TOO_BIG", guard, self.shell, "LOOK", room=INFO.size - 1)
        self.refuse("NOT_FOUND", look, self.shell)
        self.refuse("NOT_FOUND", guard, self.shell, "STOP", 1)

    def test_system_action_without_special_handler(self):
        service = self.client("maintenance", "system.update")
        take(service, "SYSTEM")
        cookie = self.owner(service, "SYSTEM")
        self.refuse("BUSY", take, self.shell)
        self.refuse("DENIED", guard, self.shell, "STOP", cookie)
        guard(service, "DROP")
        self.wait_free()

    def test_competing_services_and_disconnect(self):
        clients = [self.client("wc", "disk"), self.client("update", "screen.core")]
        reasons = ["WC", "CORE"]
        ready = threading.Barrier(2)

        def compete(i):
            self.refuse("NOT_FOUND", look, clients[i])
            ready.wait(timeout=3)
            try:
                take(clients[i], reasons[i])
            except OsError as error:
                return error.status
            return 0

        with ThreadPoolExecutor(max_workers=2) as pool:
            result = list(pool.map(compete, range(2)))
        self.assertCountEqual(result, [0, E["BUSY"]])
        first, next_ = result.index(0), result.index(E["BUSY"])
        winner, other = clients[first], clients[next_]
        cookie = self.owner(winner, reasons[first])
        self.refuse("DENIED", guard, self.shell, "STOP", cookie)
        self.refuse("DENIED", guard, other, "DROP")
        second = winner.open("files")
        self.refuse("DENIED", winner.call, second, F["GUARD"], F["GUARD_DROP"])
        self.assertEqual(look(other).cookie, cookie)
        winner.close(winner.files)
        self.wait_free()
        take(other, reasons[next_])
        self.assertNotEqual(self.owner(other, reasons[next_]), cookie)
        other.stop()
        self.wait_free()

    def test_open_files_between_look_and_take(self):
        self.insert(images.make("fat12", {"B.TXT": b"old"}))
        self.insert(images.make("exfat", {"A.TXT": b"data"}, blocks=8192), NEMO)
        reader = self.client("explorer", "files")
        writer = self.client("smb", "files files.write")
        self.refuse("NOT_FOUND", look, self.shell)
        source, _ = reader.open_file(FILE)
        first = self.owner(reader, "READ", NEMO)
        self.refuse("BUSY", take, self.shell)
        target, _ = writer.open_file("/evo/B.TXT", WRITE)
        self.assertEqual(look(self.shell).count, 2)
        self.refuse("DENIED", guard, self.shell, "STOP", first)
        self.assertEqual(reader.read(source, 0, 4), b"data")
        reader.close_file(source)
        second = self.owner(writer, "WRITE", "evo")
        self.refuse("DENIED", guard, self.shell, "STOP", second)
        self.refuse("BUSY", take, self.shell, "EVO")
        self.assertEqual(writer.write(target, 0, b"new"), 3)
        writer.close_file(target)
        take(self.shell)
        guard(self.shell, "DROP")
        self.assertEqual(self.app.get("/evo/B.TXT"), b"new")

    def test_removal_without_an_open_file_blocks_take(self):
        disk = self.insert(images.make("fat12", {"A.TXT": b"old"}))
        disk.set(delay_ms=250)
        with ThreadPoolExecutor(max_workers=1) as pool:
            removal = pool.submit(self.app.remove, "/evo/A.TXT")
            try:
                deadline = time.monotonic() + 2
                while True:
                    try:
                        self.owner(self.app, "WRITE", "evo")
                        break
                    except OsError as error:
                        self.assertEqual(error.status, E["NOT_FOUND"])
                        if removal.done() or time.monotonic() >= deadline:
                            self.fail("Во время удаления TAKE не защищён")
                        time.sleep(.005)
                self.refuse("BUSY", take, self.shell)
            finally:
                disk.set(delay_ms=0)
            removal.result()
        take(self.shell)
        guard(self.shell, "DROP")
        self.assertEqual(self.app.list("/evo"), {})

    def test_reservation_blocks_mutations_and_redirects(self):
        disk = self.insert(images.make("exfat", {"A.TXT": b"data"}, blocks=8192), NEMO)
        self.app.link("/sys/alias", FILE)
        update = self.client("update", "screen.core files files.write system.write")
        tool = self.program("files files.write disk.format")
        ticket = tool.path("FORMAT_PREPARE", PATH, F["EXFAT"])[0][0]
        take(update, "UPDATE")
        self.refuse("BUSY", start, tool, PATH)
        self.refuse("BUSY", tool.path, "FORMAT_START", PATH, ticket)
        self.refuse("BUSY", self.app.open_file, "/sys/alias")
        self.refuse("BUSY", update.open_file, "/sys/alias", WRITE)
        self.refuse("BUSY", update.open_file, FILE, WRITE)
        self.refuse("BUSY", self.app.folder, PATH + "/folder")
        self.refuse("BUSY", self.app.rename, FILE, PATH + "/B.TXT")
        self.refuse("BUSY", self.app.link, PATH + "/link", FILE)
        self.refuse("BUSY", self.app.path, "SET", FILE, F["SET_TIME"], 1000000000)
        self.refuse("BUSY", self.app.remove, FILE)
        self.refuse("BUSY", self.app.put, "/sys/user", b"blocked")
        update.put("/sys/firmware", b"ok")
        self.assertEqual(self.app.get("/sys/firmware"), b"ok")
        self.app.flush(PATH)
        self.assertEqual(disk.counts()["writes"], 0)
        guard(update, "DROP")
        h, _ = self.app.open_file("/sys/alias")
        self.owner(self.app, "READ", NEMO)
        self.assertEqual(self.app.read(h, 0, 4), b"data")
        self.app.close_file(h)
        h, _ = self.app.open_file("/sys/firmware", WRITE)
        self.owner(self.app, "WRITE", "sys")
        self.refuse("BUSY", take, update, "UPDATE")
        self.app.close_file(h)

    def test_own_source_across_connections_and_background_reads(self):
        self.insert(images.make("fat12", {"A.TXT": b"game"}))
        path = "/evo/A.TXT"
        loader = self.client("evorun", "disk files files.write")
        source, _ = loader.open_file(path)
        connection = loader.open("files")
        self.refuse("BUSY", take, loader, "RESTART")
        self.refuse("BUSY", take, self.shell, "EVO")
        for reason in ("EVO", "WC", "CORE", "UPDATE"):
            with self.subTest(reason=reason):
                loader.call(connection, F["GUARD"], F["GUARD_TAKE"], F["BUSY_" + reason])
                self.owner(loader, reason)
                self.assertEqual(loader.read(source, 0, 4), b"game")
                self.assertEqual(loader.get(path), b"game")
                self.refuse("BUSY", self.app.open_file, path)
                self.refuse("BUSY", loader.open_file, path, WRITE)
                loader.call(connection, F["GUARD"], F["GUARD_DROP"])
                self.owner(loader, "READ", "evo")
        loader.close_file(source)
        library = self.client("library", "files")
        h, _ = library.open_file(path)
        take(self.shell)
        library.close_file(h)
        guard(self.shell, "DROP")
        program = self.client("library", "files", host.PROGRAM)
        program.open_file(path)
        self.owner(program, "READ", "evo")
        self.refuse("BUSY", take, self.shell)
        program.stop()
        self.wait_free()

    def test_stop_only_the_confirmed_audit(self):
        part = images.make("exfat", blocks=8192)
        disk = self.insert(bytes(images.mbr(18013, [(7, 64, part), (7, 9000, part)])), NEMO)
        self.insert(images.make("fat12", {"B.TXT": b"data"}))
        path = PATH + "-p2"
        tool = self.client("checkdisk", "files", host.PROGRAM)
        wc = self.client("wc", "disk")
        update = self.client("update", "screen.core")
        disk.set(delay_ms=5)
        previous = None
        handle, _ = self.app.open_file("/evo/B.TXT")
        for operation in ("SURFACE", "SURFACE", "CHECK"):
            flags = F["AUDIT_SURFACE"] if operation == "SURFACE" else F["AUDIT_FULL"]
            token = tool.path("AUDIT_START", path, flags)[0][0]
            if previous is None:
                # Прерывать проверку бессмысленно, пока другой процесс всё равно занят.
                self.owner(self.app, "READ", "evo", count=2)
                self.app.close_file(handle)
            cookie = self.owner(tool, operation, path[1:], can_stop=True)
            self.refuse("BUSY", take, wc, "WC")
            self.refuse("DENIED", guard, wc, "STOP", cookie)
            self.refuse("DENIED", guard, update, "STOP", cookie)
            if previous is not None:
                self.assertNotEqual(previous, cookie)
                self.refuse("NOT_FOUND", guard, self.shell, "STOP", previous)
            self.assertFalse(poll(tool, token, path).done)
            self.assertEqual(look(self.shell).cookie, cookie)
            guard(self.shell, "STOP", cookie)
            self.assertEqual(finish(tool, token, path).status, E["STOPPED"])
            self.wait_free()
            previous = cookie
        self.assertEqual(disk.counts()["writes"], 0)

    def test_repair_and_format_are_not_interruptible(self):
        disk = self.insert(images.make("exfat", blocks=80000), NEMO)
        tool = self.program("files files.write disk.format")
        for operation in ("REPAIR", "FORMAT"):
            disk.set(delay_ms=3)
            if operation == "REPAIR":
                token = start(tool, PATH, full=True, repair=True)
            else:
                ticket = tool.path("FORMAT_PREPARE", PATH, F["FAT32"])[0][0]
                self.refuse("NOT_FOUND", look, self.shell)
                token = tool.path("FORMAT_START", PATH, ticket)[0][0]
            cookie = self.owner(tool, operation, NEMO)
            self.refuse("DENIED", guard, self.shell, "STOP", cookie)
            self.refuse("BUSY", take, self.shell)
            disk.set(delay_ms=0)
            report = finish(tool, token, PATH)
            self.assertEqual((report.status, report.complete), (0, 1))
            self.wait_free()
        self.sound(disk.image())
