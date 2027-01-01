"""Подключённый клиент FTP не может изменить том, пока CheckDisk занимает диск."""
import io

from ftpbench import FtpTest
from audit_support import finish, start
from bench import E


class AuditShareTest(FtpTest):
    def test_write_while_checking(self):
        client = self.ftp()
        before = self.disk.image()
        self.disk.set(delay_ms=5)
        token = start(self.app, full=True)
        try:
            self.refused("550", client.storbinary, "STOR /evo/TEST.BIN", io.BytesIO(b"test"))
        finally:
            self.app.path("AUDIT_CANCEL", "/evo", token)
            result = finish(self.app, token)
            self.disk.set(delay_ms=0)
        self.assertEqual(result.status, E["STOPPED"])
        self.assertEqual(self.disk.image(), before)
        client.storbinary("STOR /evo/TEST.BIN", io.BytesIO(b"test"))
        self.assertEqual(self.app.get("/evo/TEST.BIN"), b"test")
