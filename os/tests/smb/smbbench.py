"""Стенд службы smb."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "host"))

from sharebench import (ABI, F, NOW, PASSWORD, USER, Module, ShareTest, advance, host, images, text_time)   # noqa: E402,F401
from smbclient import Smb, Status                                                       # noqa: E402


class SmbTest(ShareTest):
    module, port = "smb", 445

    def client(self, share: str | None = "evo", **more) -> Smb:
        client = Smb(self.net.ports[445], **{"user": USER, "password": PASSWORD, **more})
        self.addCleanup(client.close)
        return client.tree(share) if share else client

    def refused(self, code: int, function, *args, **more) -> Status:
        with self.assertRaises(Status) as caught:
            function(*args, **more)
        self.assertEqual(f"{caught.exception.code:08X}", f"{code:08X}")
        return caught.exception
