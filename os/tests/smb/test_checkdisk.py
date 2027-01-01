"""Подключённый клиент SMB не может изменить том, пока CheckDisk занимает диск."""
from smbbench import SmbTest
from audit_support import finish, start
from bench import E


class AuditShareTest(SmbTest):
    def test_write_while_checking(self):
        client = self.client()
        before = self.disk.image()
        self.disk.set(delay_ms=5)
        token = start(self.app, full=True)
        try:
            self.refused(0xC0000043, client.put_file, "TEST.BIN", b"test")
        finally:
            self.app.path("AUDIT_CANCEL", "/evo", token)
            result = finish(self.app, token)
            self.disk.set(delay_ms=0)
        self.assertEqual(result.status, E["STOPPED"])
        self.assertEqual(self.disk.image(), before)
        client.put_file("TEST.BIN", b"test")
        self.assertEqual(self.app.get("/evo/TEST.BIN"), b"test")
