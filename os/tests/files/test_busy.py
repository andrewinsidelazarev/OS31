"""Кто занял диск. Проверка ответов самой службы files на запросы соседнего процесса."""
import struct
import time

from bench import App, E, F, FilesTest, OsError, READ, WRITE, host, images
from audit_support import finish, poll, start


NEMO = "evo-nemo1"
PATH = "/" + NEMO
SECOND = PATH + "-p2"
OPENED = F["BUSY_INCLUDE_OPEN"]
OWNER = struct.Struct("<III24s")


def busy(client, path=PATH, opened=0):
    ret, data = client.path("BUSY", path, opened, room=OWNER.size)
    assert ret == [0] * 4, ret
    return OWNER.unpack(data)


class BusyTest(FilesTest):
    def named(self, name, kind=host.PROGRAM, rights="files files.write"):
        app = App(rights, name=name, kind=kind)
        self.processes.append(app)
        return app

    def partitions(self):
        part = images.make("exfat", {"PRIVATE.TXT": b"data"}, blocks=8192)
        return self.insert(bytes(images.mbr(18013, [(7, 64, part), (7, 9000, part)])), NEMO)

    def owner(self, client, operation, path=PATH, opened=0):
        pid, what, progress, name = busy(self.app, path, opened)
        self.assertEqual(pid, host.host().host_program_id(client.pointer))
        self.assertEqual(what, F["BUSY_" + operation])
        self.assertEqual(name, client.name.encode().ljust(24, b"\0"))
        self.assertLessEqual(progress, 1000)
        return progress

    def test_surface_on_another_partition(self):
        disk = self.partitions()
        self.insert(images.make("fat12"))
        console = self.named("console", host.SERVICE)
        disk.set(delay_ms=5)
        token = console.path("AUDIT_START", SECOND, F["AUDIT_SURFACE"])[0][0]
        self.refuse("BUSY", self.app.list, PATH)
        before = poll(console, token, SECOND)
        end = time.monotonic() + 2
        while before.permille == 0 and time.monotonic() < end:
            time.sleep(.005)
            before = poll(console, token, SECOND)
        self.assertGreater(before.permille, 0)
        first = self.owner(console, "SURFACE")
        second = self.owner(console, "SURFACE", SECOND, opened=OPENED)
        after = poll(console, token, SECOND)
        self.assertLessEqual(before.permille, first)
        self.assertLessEqual(first, second)
        self.assertLessEqual(second, after.permille)
        self.refuse("NOT_FOUND", busy, self.app, "/evo", OPENED)
        self.refuse("NOT_FOUND", busy, self.app, PATH + "-p99")
        self.refuse("BAD_HANDLE", self.app.path, "AUDIT_CANCEL", SECOND, token)
        console.path("AUDIT_CANCEL", SECOND, token)
        self.assertEqual(finish(console, token, SECOND).status, E["STOPPED"])
        self.refuse("NOT_FOUND", busy, self.app, PATH)
        self.refuse("NOT_FOUND", busy, self.app, SECOND, OPENED)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_open_files_only_for_audit_conflicts(self):
        self.partitions()
        for how, operation in ((READ, "READ"), (WRITE, "WRITE")):
            with self.subTest(operation=operation):
                client = self.named("viewer")
                handle, _ = client.open_file(PATH + "/PRIVATE.TXT", how)
                self.refuse("BUSY", start, self.app, SECOND)
                self.refuse("NOT_FOUND", busy, self.app, PATH)
                self.assertEqual(self.owner(client, operation, SECOND, opened=OPENED), 0)
                client.close_file(handle)
                self.refuse("NOT_FOUND", busy, self.app, SECOND, OPENED)

    def test_check_and_repair_release_on_exit(self):
        disk = self.insert(images.make("exfat", blocks=8192), NEMO)
        disk.set(delay_ms=5)
        for repair, operation in ((False, "CHECK"), (True, "REPAIR")):
            with self.subTest(operation=operation):
                tool = self.named("checkdisk")
                start(tool, PATH, full=True, repair=repair)
                self.owner(tool, operation)
                tool.stop()
                end = time.monotonic() + 2
                while True:
                    try:
                        busy(self.app)
                    except OsError as e:
                        self.assertEqual(e.status, E["NOT_FOUND"])
                        break
                    if time.monotonic() >= end:
                        self.fail("После выхода клиента осталась блокировка")
                    time.sleep(.005)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_format_only_after_confirmation(self):
        disk = self.insert(images.make("exfat", blocks=80000), NEMO)
        tool = self.named("checkdisk", rights="files files.write disk.format")
        ticket = tool.path("FORMAT_PREPARE", PATH, F["FAT32"])[0][0]
        self.refuse("NOT_FOUND", busy, self.app, PATH)
        disk.set(delay_ms=3)
        token = tool.path("FORMAT_START", PATH, ticket)[0][0]
        self.owner(tool, "FORMAT")
        disk.set(delay_ms=0)
        self.assertEqual(finish(tool, token, PATH).status, 0)
        self.refuse("NOT_FOUND", busy, self.app, PATH, OPENED)

    def test_rights_and_request_shape(self):
        self.partitions()
        viewer = self.named("viewer")
        handle, _ = viewer.open_file(PATH + "/PRIVATE.TXT")
        for rights in ("", "files.write"):
            self.refuse("DENIED", busy, self.program(rights), PATH, OPENED)
        for path in ("/missing", PATH + "-p99"):
            self.refuse("NOT_FOUND", busy, self.app, path, OPENED)
        self.refuse("BAD_VALUE", busy, self.app, PATH, 2)
        for path in ("/", NEMO, PATH + "/", PATH + "/PRIVATE.TXT", PATH + "\x00"):
            self.refuse("BAD_VALUE", busy, self.app, path, OPENED)
        self.refuse("TOO_BIG", self.app.path, "BUSY", PATH, OPENED, room=OWNER.size - 1)
        self.assertEqual(busy(self.program("files"), PATH, OPENED), busy(self.app, PATH, OPENED))
        viewer.close_file(handle)
