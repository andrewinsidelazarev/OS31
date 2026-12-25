"""Команды tls и trust: человек печатает, а сертификаты проверяет настоящая служба tls."""
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "tls"), str(HERE.parent / "host")]

from bench import TlsTest, certificates, host                                           # noqa: E402
from fakes import Serial, Settings                                                      # noqa: E402

PROMPT = "os31> "


class TrustTest(TlsTest):
    trusted = ()

    def setUp(self) -> None:
        super().setUp()
        self.serial, self.settings = Serial(), Settings()
        self.console = host.Module("console")
        self.serial.wait(PROMPT)

    def tearDown(self) -> None:
        for part in (self.console, self.serial, self.settings):
            part.stop()
        super().tearDown()

    def type(self, line: str, until: str = PROMPT) -> str:
        self.serial.type(line + "\r")
        self.serial.wait(line + "\n")
        return self.serial.wait(until)

    def test_server(self) -> None:
        """Роутер с самодельным сертификатом: посмотреть, поверить, пользоваться, забыть."""
        self.certificate = "own"
        shown = self.type("tls router.home:8443")
        self.assertIn("Failed: the certificate is signed by someone the OS does not trust.\n  Issued to:   Мой роутер\n  Signed by:   itself\n  Valid:       2020-01-01 to 2049-12-31\n  Fingerprint: ", shown)
        self.assertRegex(shown, r"(?m)^  Fingerprint: ([0-9A-F]{2}:){15}[0-9A-F]{2}\n               ([0-9A-F]{2}:){15}[0-9A-F]{2}\nIf this server is yours, trust it: trust add router.home\n$")
        self.assertEqual(self.net.names[-1], ("router.home", 8443))
        shown = self.type("trust add router.home:8443", "(yes/no): ")
        self.assertIn("Мой роутер", shown)
        self.assertEqual(self.type("no"), "Nothing changed.\n")
        self.assertIn("does not trust", self.type("tls router.home"))
        self.type("trust add router.home", "(yes/no): ")
        self.assertEqual(self.type("yes"), "Done. The OS trusts this certificate for router.home.\n")
        self.assertRegex(self.type("tls router.home"), r"^Secure: TLS 1\.3, TLS1-3-[-A-Z0-9]+, took \d+ ms\.\n  Issued to:   Мой роутер\n")
        self.assertIn("The certificate is fine", self.type("trust add router.home"))
        self.assertRegex(self.type("trust"), r"^  1  Мой роутер {38}  until 2049-12-31  only for router\.home\nBuilt-in authorities: 142, turned off: 0\. All of them: trust all\n$")
        self.assertEqual(self.type("trust remove 1"), "Forgotten: Мой роутер\n")
        self.assertIn("does not trust", self.type("tls router.home"))

    def test_file_and_paste(self) -> None:
        self.files.files["/evo/my cert.pem"] = certificates.pem("root")
        shown = self.type("trust add /evo/my cert.pem", "Server name or address: ")
        self.assertIn("  Issued to:   Test Root\n", shown)
        self.assertIn("This is an authority.", shown)
        self.type("", "(yes/no): ")
        self.assertEqual(self.type("yes"), "Done. The OS trusts everyone it signed.\n")
        self.assertIn("Secure", self.type("tls shop.org"))
        self.assertIn("  1  Test Root", self.type("trust all"))
        self.serial.type("trust add\r")
        self.serial.wait("Ctrl-C to cancel.\n")
        self.serial.type(certificates.pem("own").replace(b"\n", b"\r\n"))
        self.assertIn("  Issued to:   Мой роутер\n", self.serial.wait("Server name or address: "))
        self.type("router.home", "(yes/no): ")
        self.assertIn("for router.home", self.type("yes"))
        self.assertEqual([c["name"] for c in self.app.list()[:2]], ["Test Root", "Мой роутер"])
        self.assertIn("not found", self.type("trust add /evo/none.pem"))
        self.files.files["/evo/note.txt"] = b"hello"
        self.assertIn("This is not a certificate", self.type("trust add /evo/note.txt"))
        self.serial.type("trust add\r")
        self.serial.wait("Ctrl-C to cancel.\n")
        self.serial.type("\x03")
        self.assertIn("Nothing changed", self.serial.wait(PROMPT))

    def test_builtin(self) -> None:
        shown = self.type("trust all")
        self.assertEqual(shown.count("\n"), 143)
        number = next(line.split()[0] for line in shown.splitlines() if "ISRG Root X1" in line)
        self.assertIn("Valid:       2015-06-04 to 2035-06-04", self.type(f"trust show {number}"))
        self.assertEqual(self.type(f"trust remove {number}"), f"Turned off: ISRG Root X1\nBring it back: trust return {number}\n")
        self.assertRegex(self.type("trust"), r"ISRG Root X1 +until 2035-06-04  turned off\nBuilt-in authorities: 142, turned off: 1\.")
        self.assertEqual(self.type(f"trust return {number}"), "Done.\n")
        self.assertRegex(self.type("trust"), r"^Built-in authorities: 142, turned off: 0\.")
        for line in ("trust show", "trust show 0", "trust show 500", "trust remove x", "trust return"):
            self.assertEqual(self.type(line), "Give a number from the list: trust or trust all\n")
        self.assertIn("Usage: trust,", self.type("trust what"))

    def test_refusals(self) -> None:
        self.app.trust(certificates.pem("root"))
        for name, why in (("NO_NAME", "no such name"), ("REFUSED", "does not accept connections"), ("NO_DNS", "the network is not connected")):
            self.net.choose = lambda *_, name=name: name
            self.assertIn(why, self.type("tls a.shop.org"))
        self.net.choose = lambda name, port: self.serve(name, port)
        for certificate, why in (("expired", "the certificate has expired"), ("other-name", "belongs to another server"), ("weak", "the certificate is unusable")):
            self.certificate = certificate
            self.assertIn(why, self.type("tls shop.org"))
        for line in ("tls", "tls :443", "tls a:", "tls a:0", "tls a:70000", "tls a:4x"):
            self.assertIn("Usage: tls", self.type(line))
        time.sleep(0.05)
        self.assertEqual(self.net.sockets, {})                                          # консоль за собой закрывает
