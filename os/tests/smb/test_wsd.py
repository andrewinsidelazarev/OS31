"""Плата в разделе «Сеть» Проводника Windows (modules/smb/src/wsd.rs): ответы на поиск WS-Discovery.

Windows спрашивает группу 239.255.255.250:3702 «кто здесь?» (Probe), получает ответ с адресом и по HTTP (порт 5357)
спрашивает имя компьютера. Здесь вопросы шлёт проверка, а отвечает настоящая служба smb. Сеть — заменитель на сокетах
ПК (host/winnet.py): слово группе он запоминает, а в настоящую сеть не выпускает.
"""
import http.client
import socket
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from smbbench import SmbTest                                                            # noqa: E402

NS = {"soap": "http://www.w3.org/2003/05/soap-envelope", "wsa": "http://schemas.xmlsoap.org/ws/2004/08/addressing",
      "wsd": "http://schemas.xmlsoap.org/ws/2005/04/discovery", "wsx": "http://schemas.xmlsoap.org/ws/2004/09/mex",
      "wsdp": "http://schemas.xmlsoap.org/ws/2006/02/devprof", "pub": "http://schemas.microsoft.com/windows/pub/2005/07",
      "pnpx": "http://schemas.microsoft.com/windows/pnpx/2005/10"}
DISCOVERY, TRANSFER = NS["wsd"], "http://schemas.xmlsoap.org/ws/2004/09/transfer"
UUID = "4f533331-0000-4000-8000-021122334455"                                           # из адреса сетевой карты стенда
ASKED = "urn:uuid:11111111-2222-3333-4444-555555555555"


def letter(action: str, body: str, prefix: str = "wsa", number: str = ASKED) -> bytes:
    """Письмо, как его пишет Windows; prefix — какой приставкой она назвала пространство имён адресов."""
    return (f'<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="{NS["soap"]}" xmlns:{prefix}="{NS["wsa"]}" xmlns:wsd="{DISCOVERY}" '
            f'xmlns:wsdp="{NS["wsdp"]}"><soap:Header><{prefix}:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</{prefix}:To>'
            f'<{prefix}:Action>{action}</{prefix}:Action><{prefix}:MessageID>{number}</{prefix}:MessageID></soap:Header>'
            f'<soap:Body>{body}</soap:Body></soap:Envelope>').encode()


def probe(types: str | None = "wsdp:Device", **more) -> bytes:
    return letter(f"{DISCOVERY}/Probe", "<wsd:Probe>" + (f"<wsd:Types>{types}</wsd:Types>" if types is not None else "") + "</wsd:Probe>", **more)


def resolve(uuid: str = UUID) -> bytes:
    return letter(f"{DISCOVERY}/Resolve", f"<wsd:Resolve><wsa:EndpointReference><wsa:Address>urn:uuid:{uuid}</wsa:Address></wsa:EndpointReference></wsd:Resolve>")


class WsdTest(SmbTest):
    def ask(self, packet: bytes, wait: float = 3) -> ET.Element | None:
        """Послать службе на порт поиска и разобрать ответ; None — не ответила."""
        self.until(lambda: 3702 in self.net.ports)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as asker:
            asker.bind(("127.0.0.1", 0))
            asker.settimeout(wait)
            asker.sendto(packet, ("127.0.0.1", self.net.ports[3702]))
            try:
                return ET.fromstring(asker.recvfrom(8192)[0])                           # заодно — что это правильный XML
            except (socket.timeout, ConnectionError):
                return None

    def check_card(self, answer: ET.Element, match: str, action: str) -> None:
        """Ответ «кто я»: на чей вопрос, номер устройства, вид и адрес подробностей."""
        text = lambda path: answer.findtext(path, namespaces=NS)                        # noqa: E731
        self.assertEqual(text("soap:Header/wsa:Action"), f"{DISCOVERY}/{action}")
        self.assertEqual(text("soap:Header/wsa:RelatesTo"), ASKED)
        self.assertEqual(text("soap:Header/wsa:To"), NS["wsa"] + "/role/anonymous")
        self.assertRegex(text("soap:Header/wsa:MessageID"), r"^urn:uuid:[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-8[0-9a-f]{3}-[0-9a-f]{12}$")
        self.assertTrue(answer.find("soap:Header/wsd:AppSequence", NS).get("InstanceId").isdigit())
        found = f"soap:Body/wsd:{match}es/wsd:{match}/"
        self.assertEqual(text(found + "wsa:EndpointReference/wsa:Address"), f"urn:uuid:{UUID}")
        self.assertEqual(text(found + "wsd:Types"), "wsdp:Device pub:Computer")
        self.assertEqual(text(found + "wsd:XAddrs"), f"http://127.0.0.1:5357/{UUID}")
        self.assertEqual(text(found + "wsd:MetadataVersion"), "1")

    def test_hello_to_the_group(self) -> None:
        """Доступ открыт — служба вступает в группу поиска и говорит ей «я появился»."""
        self.until(lambda: len(self.net.groups) >= 2)
        self.assertEqual(set(self.net.joined.values()), {"239.255.255.250"})
        address, port, text = self.net.groups[0]
        self.assertEqual((address, port, self.net.groups[1][2]), ("239.255.255.250", 3702, text))   # дважды одно и то же
        hello = ET.fromstring(text)
        self.assertEqual(hello.findtext("soap:Header/wsa:Action", namespaces=NS), f"{DISCOVERY}/Hello")
        self.assertEqual(hello.findtext("soap:Body/wsd:Hello/wsa:EndpointReference/wsa:Address", namespaces=NS), f"urn:uuid:{UUID}")
        self.assertEqual(hello.findtext("soap:Body/wsd:Hello/wsd:XAddrs", namespaces=NS), f"http://127.0.0.1:5357/{UUID}")

    def test_who_is_here(self) -> None:
        for name, packet in (("устройства", probe()), ("кто угодно", probe(None)), ("другая приставка", probe(prefix="a")),
                             ("среди прочих", probe("wprt:PrintDeviceType wsdp:Device"))):
            with self.subTest(name):
                self.check_card(self.ask(packet), "ProbeMatch", "ProbeMatches")
        self.check_card(self.ask(resolve()), "ResolveMatch", "ResolveMatches")          # «где устройство с таким номером?»

    def test_not_to_us(self) -> None:
        silent = {
            "ищут принтеры": probe("wprt:PrintDeviceType"),
            "ищут в другом месте": letter(f"{DISCOVERY}/Probe", "<wsd:Probe><wsd:Scopes>ldap:///ou=floor2</wsd:Scopes></wsd:Probe>"),
            "чужой номер устройства": resolve("4f533331-0000-4000-8000-000000000001"),
            "чужое «я появился»": letter(f"{DISCOVERY}/Hello", "<wsd:Hello/>"),
            "без номера сообщения": probe().replace(b"<wsa:MessageID>" + ASKED.encode() + b"</wsa:MessageID>", b""),
            "не XML": b"who is here?",
            "не текст": bytes(range(128, 256)),
            "пусто": b"",
        }
        for why, packet in silent.items():
            with self.subTest(why):
                self.assertIsNone(self.ask(packet, wait=0.3))
        self.assertIsNotNone(self.ask(probe()))                                         # служба после этого жива

    def post(self, path: str, body: bytes, kind: str = "application/soap+xml") -> tuple[int, bytes]:
        self.until(lambda: 5357 in self.net.ports)
        link = http.client.HTTPConnection("127.0.0.1", self.net.ports[5357], timeout=10)
        self.addCleanup(link.close)
        link.request("POST", path, body, {"Content-Type": kind})
        answer = link.getresponse()
        return answer.status, answer.read()

    def test_details(self) -> None:
        """Подробности по HTTP: имя компьютера и рабочая группа — с ними значок и появляется в «Сети»."""
        get = letter(f"{TRANSFER}/Get", "")
        status, body = self.post(f"/{UUID}", get)
        self.assertEqual(status, 200)
        answer = ET.fromstring(body)
        text = lambda path: answer.findtext(path, namespaces=NS)                        # noqa: E731
        self.assertEqual((text("soap:Header/wsa:Action"), text("soap:Header/wsa:RelatesTo")), (f"{TRANSFER}/GetResponse", ASKED))
        sections = {section.get("Dialect").rsplit("/", 1)[1]: section for section in answer.findall("soap:Body/wsx:Metadata/wsx:MetadataSection", NS)}
        self.assertEqual(sorted(sections), ["Relationship", "ThisDevice", "ThisModel"])
        self.assertEqual(sections["ThisDevice"].findtext("wsdp:ThisDevice/wsdp:FriendlyName", namespaces=NS), "OS31")
        self.assertEqual(sections["ThisModel"].findtext("wsdp:ThisModel/pnpx:DeviceCategory", namespaces=NS), "Computers")
        host = sections["Relationship"].find("wsdp:Relationship/wsdp:Host", NS)
        self.assertEqual(host.findtext("pub:Computer", namespaces=NS), "OS31/Workgroup:WORKGROUP")
        self.assertEqual((host.findtext("wsdp:Types", namespaces=NS), host.findtext("wsa:EndpointReference/wsa:Address", namespaces=NS)),
                         ("pub:Computer", f"urn:uuid:{UUID}"))
        self.assertEqual(self.post(f"/{UUID}", probe())[0], 400)                        # не тот вопрос
        self.assertEqual(self.post(f"/{UUID}", b"hello")[0], 400)
        self.assertEqual(self.post(f"/{UUID}", get)[0], 200)                            # служба жива

    def test_closed_share_says_bye(self) -> None:
        self.assertIsNotNone(self.ask(probe()))
        self.settings.put("smb.open", "no")
        bye = lambda: [text for _, _, text in self.net.groups if b"/Bye" in text]       # noqa: E731
        self.until(lambda: len(bye()) >= 2)
        farewell = ET.fromstring(bye()[0])
        self.assertEqual(farewell.findtext("soap:Body/wsd:Bye/wsa:EndpointReference/wsa:Address", namespaces=NS), f"urn:uuid:{UUID}")
        self.until(lambda: self.ask(probe(), wait=0.3) is None)                         # и порт поиска закрыт
        before = len(self.net.groups)
        del self.net.ports[3702]
        self.settings.put("smb.open", "yes")
        self.until(lambda: 3702 in self.net.ports and len(self.net.groups) > before)    # открыли снова — снова «я появился»
        self.assertIsNotNone(self.ask(probe()))


if __name__ == "__main__":
    import unittest
    unittest.main()
