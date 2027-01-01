"""Служба zifi: карта Evo — образ FAT32 под настоящей службой files, а записанный файл читает разборщик прошивки ESP32-S3."""
import ctypes as ct
import os
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "files"), str(HERE.parent / "host")]

from bench import ABI, FilesTest, Module, advance, host, images                         # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import OS_ROOT, Service                                                       # noqa: E402
from images import File                                                                 # noqa: E402

W = {name[5:]: value for name, value in ABI.items() if name.startswith("WIFI_")}
# разборщик zifi.ini из прошивки ESP32-S3 — в репозитории VDAC4: https://github.com/andrewinsidelazarev/VDAC4
FIRMWARE = Path(os.environ.get("VDAC4_DIR", r"E:\zx\Tang Nano 20k VDAC\VDAC4")) / "ESP32 S3 Zero N8R8" / "Firmware"
PATH = "/evo/zifi/zifi.ini"
LOCKED = ABI["BLOCK_FLAG_REMOVABLE"] | ABI["BLOCK_FLAG_SLOW"] | ABI["BLOCK_FLAG_READ_ONLY"]
OPEN = LOCKED & ~ABI["BLOCK_FLAG_READ_ONLY"]

# Файл, какие бывают у людей: с заметками, чужими ключами, буквами CP866 и концами строк Windows.
USUAL = ("; ZiFi settings\r\n\r\nSSID: OldHome\r\npassword: oldsecret\r\ntime: +3 ; Moscow\r\n; time: offset in hours\r\ncity: ".encode()
         + "Минск".encode("cp866") + b"\r\n;proxy_ip: 10.0.0.1\r\n\r\ncountry: BY\r\n# the end\r\n")


class Wifi(Service):
    """Служба wifi: сеть, в которой мы, и её пароль — только тому, у кого есть право."""

    def __init__(self) -> None:
        self.state, self.name, self.password, self.watchers = W["ALONE"], "", "", []
        super().__init__("wifi", "wifi", self.answer)

    def go(self, state: str, name: str = "", password: str = "") -> None:
        self.state, self.name, self.password = W[state], name, password
        for port in self.watchers:
            self.post(port, W["CHANGED"], self.state, 0)

    def answer(self, request, data):
        if request.code == W["WATCH"]:
            self.watchers.append(request.passed)
        elif request.code == W["STATE"]:
            return 0, (self.state, 0), self.name.encode() + b"\0"
        elif request.code == W["PASSWORD"]:
            return (0, (), f"{self.name}\0{self.password}".encode()) if self.state == W["JOINED"] else (ABI["OS_E_NOT_FOUND"], (), b"")
        return 0, (), b""


class Clock(Service):
    """Служба clock: пояс в минутах; None — времени ОС не знает."""

    def __init__(self, zone: int | None = 60) -> None:
        self.zone, self.watchers = zone, []
        super().__init__("clock", "clock", self.answer)

    def turn(self, zone: int) -> None:
        self.zone = zone
        for port in self.watchers:
            self.post(port, ABI["CLOCK_CHANGED"], ABI["CLOCK_FROM_NETWORK"], ABI["CLOCK_ZONE"])

    def answer(self, request, data):
        if request.code == ABI["CLOCK_WATCH"]:
            self.watchers.append(request.passed)
        elif request.code == ABI["CLOCK_GET"]:
            return 0, (1798200000, 0, self.zone & 0xFFFFFFFF, ABI["CLOCK_FROM_NETWORK"]) if self.zone is not None else (0, 0, 0, 0), b""
        return 0, (), b""


class ZifiTest(FilesTest):
    def setUp(self) -> None:
        super().setUp()
        self.settings, self.wifi, self.clock, self.zifi, self.lines = None, None, None, None, []
        self.library = ct.CDLL(str(host.compile_dll("s3_config", [HERE / "reader.cpp", FIRMWARE / "src/config.cpp"], [FIRMWARE / "include"], [], False)))

    def tearDown(self) -> None:
        journal = self.journal()
        for part in (self.zifi, self.clock, self.wifi, self.settings):
            if part:
                part.stop()
        self.assertFalse([line for line in journal if "secret" in line], journal)       # паролей в журнале не бывает
        super().tearDown()

    def begin(self, text: bytes | None = USUAL, flags: int = OPEN, zone: int | None = 60, **settings) -> None:
        self.settings, self.wifi, self.clock = Settings(**({"evodisk_write": "yes"} | settings)), Wifi(), Clock(zone)
        if text is not None:
            self.card(text, flags)
        self.zifi = Module("zifi")
        self.settled()

    def journal(self) -> list[str]:
        """Журнал с начала проверки: host.journal отдаёт каждую строку один раз."""
        self.lines += host.journal()
        return self.lines

    def card(self, text: bytes | None, flags: int = OPEN) -> None:
        self.disk = self.insert(images.make("fat32", {"zifi": {"other.txt": File(b"x")} | ({"zifi.ini": File(text)} if text is not None else {})}), flags=flags)

    def settled(self) -> None:
        """Служба ждёт секунду тишины, прежде чем взяться за дело."""
        for _ in range(12):
            time.sleep(0.02)
            advance(150)
        time.sleep(0.05)

    def wait(self, what, about: str = "") -> None:
        end = time.monotonic() + 10
        while not what():
            self.assertLess(time.monotonic(), end, (about, self.journal()))
            time.sleep(0.01)
            advance(100)

    def text(self) -> bytes:
        for _ in range(200):
            try:
                return self.app.get(PATH)
            except host.OsError as error:
                # Занят — служба как раз пишет. Нет носителя — записи только что дали разрешение, и том открывают заново: файл,
                # который в этот миг был открыт у другого, закрывается (modules/files/fat.cpp, FatDisk::look).
                self.assertIn(error.status, (ABI["OS_E_BUSY"], ABI["OS_E_NO_MEDIA"]))
                time.sleep(0.01)
        self.fail("файл всё время занят")

    def becomes(self, text: bytes) -> None:
        try:
            self.wait(lambda: self.text() == text)
        except AssertionError:
            self.assertEqual(self.text(), text, self.journal())

    def stays(self, text: bytes = USUAL) -> None:
        self.settled()
        self.settled()
        self.assertEqual(self.text(), text, self.journal())

    def s3(self) -> list[str]:
        """Что в этом файле прочтёт прошивка S3: сеть, пароль, пояс, прокси и его порт."""
        return self.s3_all()[:5]

    def s3_all(self) -> list[str]:
        """То же и ещё город со страной: их читает служба погоды прошивки. Город в старом файле — буквами CP866."""
        text, out = self.text(), ct.create_string_buffer(400)
        good = self.library.s3_read(text, ct.c_size_t(len(text)), out, ct.c_size_t(400))
        self.assertTrue(good, out.value)
        return out.value.decode(errors="replace").split("\n")

    def test_network(self) -> None:
        self.begin()
        self.wifi.go("JOINING", "Дом")
        self.stays()
        self.wifi.go("JOINED", "Дом", "newsecret")
        self.becomes(USUAL.replace(b"OldHome", "Дом".encode()).replace(b"oldsecret", b"newsecret"))
        self.assertEqual(self.s3(), ["Дом", "newsecret", "3", "", "49281"])
        self.assertTrue(any("zifi.ini on the Evo card: wifi updated" in line for line in self.journal()))
        self.assertNotIn("newsecret", self.settings.text("zifi.done"))
        self.assertTrue(self.settings.values["zifi.done"][1])                           # тайная: след пароля другим ни к чему
        self.app.flush("/evo")                                                          # завершить пересчёт FSInfo от предыдущей записи
        writes = self.disk.counts()["writes"]
        self.wifi.go("SEARCHING")
        self.wifi.go("JOINED", "Дом", "newsecret")                                      # та же сеть — не перемена
        self.settled()
        self.assertEqual(self.disk.counts()["writes"], writes)

    def test_first_look_is_not_a_change(self) -> None:
        """ОС уже настроена, а службу поставили только что: в файле ничего не меняется, пока человек чего-нибудь не сменит."""
        self.begin(clock_zone="Rome", net_proxy_on="yes", net_proxy_address="10.1.1.1:8080")
        self.stays()
        self.clock.turn(120)
        self.becomes(USUAL.replace(b"time: +3 ;", b"time: 2 ;"))

    def test_time(self) -> None:
        self.begin()
        self.clock.turn(120)                                                            # город не выбирали
        self.stays()
        self.settings.put("clock.zone", "Rome")
        self.becomes(USUAL.replace(b"time: +3 ;", b"time: 2 ;"))                        # заметка за числом осталась
        self.clock.turn(-300)
        self.wait(lambda: self.s3()[2] == "-5")
        self.clock.turn(330)                                                            # Индия: половины часа прошивка S3 не знает
        self.wait(lambda: any("time is not changed" in line for line in self.journal()))
        self.assertEqual(self.s3()[2], "-5")
        self.clock.turn(0)
        self.wait(lambda: self.s3()[2] == "0")

    def test_same_time(self) -> None:
        self.begin()
        self.clock.turn(180)
        self.settings.put("clock.zone", "Moscow")
        self.stays()                                                                    # «+3» и есть 3
        self.assertIn("time 180", self.settings.text("zifi.done"))

    def test_proxy(self) -> None:
        self.begin()
        self.settings.put("net.proxy.address", "proxy.lan:8080")
        self.stays()                                                                    # адрес есть, а прокси выключен
        self.settings.put("net.proxy.on", "yes")
        on = USUAL.replace(b";proxy_ip: 10.0.0.1", b"proxy_ip: proxy.lan") + b"proxy_port: 8080\r\n"
        self.becomes(on)
        self.assertEqual(self.s3()[3:], ["proxy.lan", "8080"])
        self.settings.put("net.proxy.kind", "socks")                                    # такого прокси S3 не знает
        off = on.replace(b"proxy_ip", b";proxy_ip").replace(b"proxy_port", b";proxy_port")
        self.becomes(off)
        self.assertEqual(self.s3()[3:], ["", "49281"])
        self.settings.put("net.proxy.kind", "http")
        self.becomes(on)
        self.settings.put("net.proxy.address", "192.168.1.5")                           # порт не назван
        self.wait(lambda: self.s3()[3:] == ["192.168.1.5", "3128"])

    def test_place(self) -> None:
        """Место для погоды, выбранное в ОС, получает и заставка Wild Commander: city и country."""
        self.begin()
        self.stays()                                                                    # места в ОС не выбирали — строки человека целы
        for key, value in (("weather.at", "46.07,11.12"), ("weather.country", "IT"), ("weather.place", "Trento")):
            self.settings.put(key, value)
        self.wait(lambda: self.s3_all()[5:] == ["Trento", "IT"])
        trento = USUAL.replace("Минск".encode("cp866"), b"Trento").replace(b"country: BY", b"country: IT")
        self.becomes(trento)                                                            # остальное в файле — как было
        self.assertTrue(any("zifi.ini on the Evo card: place updated" in line for line in self.journal()))
        self.settings.put("weather.place", "Тренто")                                    # по-русски — буквами UTF-8: прошивка их понимает
        self.wait(lambda: self.s3_all()[5:] == ["Тренто", "IT"])
        self.settings.put("weather.country", None)                                      # страна неизвестна (место назвали в консоли) —
        self.settings.put("weather.place", "Springfield")                               # прежнюю выключаем: с ней город не нашёлся бы
        self.wait(lambda: self.s3_all()[5:] == ["Springfield", ""])
        self.assertIn(b";country: IT", self.text())
        self.settings.put("weather.country", "US")
        self.wait(lambda: self.s3_all()[5:] == ["Springfield", "US"])
        self.assertEqual(self.text(), trento.replace(b"Trento", b"Springfield").replace(b"country: IT", b"country: US"))

    def test_waits_for_permission(self) -> None:
        """Запись на карту выключена: перемена ждёт, и перезапуск ОС её не забывает."""
        self.begin(flags=LOCKED, evodisk_write="no")
        self.wifi.go("JOINED", "Home", "secret-1")
        self.stays()
        infos = self.disk.counts()["infos"]
        for _ in range(30):
            advance(20000)
            time.sleep(0.005)
        self.assertEqual(self.disk.counts()["infos"], infos)                            # без разрешения карту не тревожим
        self.zifi.stop()
        self.zifi = Module("zifi")
        self.stays()
        self.disk.set(flags=OPEN)
        self.settings.put("evodisk.write", "yes")
        self.wait(lambda: self.s3()[:2] == ["Home", "secret-1"])

    def test_waits_for_the_card(self) -> None:
        self.begin(None)
        self.wifi.go("JOINED", "Home", "secret-1")
        self.settings.put("clock.zone", "Rome")
        self.settled()
        self.card(USUAL)
        self.wait(lambda: self.s3()[:3] == ["Home", "secret-1", "1"])

    PLACE = {"weather_place": "Fucine", "weather_country": "IT", "weather_at": "46.31,10.73"}

    def made(self) -> bool:
        return "zifi.ini" in self.app.list("/evo/zifi")

    def test_no_file(self) -> None:
        """Файла на загрузочном устройстве нет — ОС создаёт его и записывает всё, что знает, а не только то, что сменили."""
        self.begin(None, clock_zone="Rome", net_proxy_on="yes", net_proxy_address="10.1.1.1:8080", **self.PLACE)
        self.card(None)                                                                 # карту вставили, когда служба уже работала
        self.wait(lambda: "zifi" in self.app.list("/evo") and self.made())
        self.becomes(b"; ZiFi settings, created by OS31\r\ntime: 1\r\nproxy_ip: 10.1.1.1\r\nproxy_port: 8080\r\ncity: Fucine\r\ncountry: IT\r\n")
        self.wifi.go("JOINED", "Home", "secret-1")                                      # сеть нашлась позже — дописывается
        self.wait(lambda: b"SSID" in self.text())                                       # без неё прошивка S3 файл не примет вовсе
        self.wait(lambda: self.s3_all() == ["Home", "secret-1", "1", "10.1.1.1", "8080", "Fucine", "IT"])
        self.assertEqual(sorted(self.app.list("/evo/zifi")), ["other.txt", "zifi.ini"])  # временного файла не осталось
        self.assertTrue(any("zifi.ini on the Evo card: created, time, proxy, place updated" in line for line in self.journal()), self.journal())
        self.app.flush("/evo")                                                          # создание файла могло оставить FSInfo на фоновый пересчёт
        text, writes = self.text(), self.disk.counts()["writes"]
        self.zifi.stop()                                                                # следующее включение: файл есть, писать нечего
        self.zifi = Module("zifi")
        self.stays(text)
        self.assertEqual(self.disk.counts()["writes"], writes)
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_old_changes_and_a_new_card(self) -> None:
        """Обо всём уже позаботились — но на другой карте. На этой файла нет, значит, нет в нём и настроек."""
        done = "wifi \ntime 60\nproxy off\nplace Fucine/IT"
        self.begin(None, clock_zone="Rome", zifi_done=done, **self.PLACE)
        self.wifi.go("JOINED", "Home", "secret-1")
        self.settled()
        self.disk = self.insert(images.make("fat32", {"game.scl": File(b"x")}), flags=OPEN)   # нет и папки
        self.wait(lambda: "zifi" in self.app.list("/evo") and self.made())
        self.wait(lambda: self.s3_all() == ["Home", "secret-1", "1", "", "49281", "Fucine", "IT"])

    def test_file_was_deleted(self) -> None:
        """Файл удалили, пока ОС работала: со следующей переменой он появляется снова — целиком."""
        self.begin(None, clock_zone="Rome", **self.PLACE)
        self.wifi.go("JOINED", "Home", "secret-1")
        self.settled()
        self.card(None)
        self.wait(self.made)
        self.app.remove(PATH)
        self.settings.put("weather.place", "Ossana")
        self.wait(self.made)
        self.wait(lambda: self.s3_all() == ["Home", "secret-1", "1", "", "49281", "Ossana", "IT"])

    def test_nothing_to_say(self) -> None:
        """Ни одной настройки ещё нет — пустой файл не создаётся. Нет разрешения на запись — не создаётся никакой."""
        self.begin(None)
        self.card(None)
        self.settled()
        self.settled()
        self.assertFalse(self.made())
        self.settings.put("evodisk.write", "no")
        for key, value in (("weather.at", "46.31,10.73"), ("weather.country", "IT"), ("weather.place", "Fucine")):
            self.settings.put(key, value)
        self.settled()
        self.settled()
        self.assertFalse(self.made())
        self.settings.put("evodisk.write", "yes")
        self.wait(self.made)
        self.becomes(b"; ZiFi settings, created by OS31\r\ncity: Fucine\r\ncountry: IT\r\n")

    def test_quotes(self) -> None:
        """Пробел по краям пароля виден только в кавычках, а кавычка в начале не записывается никак."""
        self.begin(b'ssid : "Old"  ; mine\npassword:x')
        self.wifi.go("JOINED", "Home net", " secret ")
        self.becomes(b'ssid : "Home net"  ; mine\npassword:" secret "')
        self.assertEqual(self.s3()[:2], ["Home net", " secret "])
        self.wifi.go("JOINED", "Cafe", 'se"cret;#')
        self.becomes(b'ssid : "Cafe"  ; mine\npassword:se"cret;#')
        self.assertEqual(self.s3()[:2], ["Cafe", 'se"cret;#'])
        self.wifi.go("JOINED", "Cafe", '"secret')
        self.wait(lambda: any("wifi is not changed" in line for line in self.journal()))
        self.assertEqual(self.s3()[:2], ["Cafe", 'se"cret;#'])                          # или всё, или ничего: имя без пароля хуже прежнего
        self.wifi.go("JOINED", "Free")                                                  # без пароля
        self.becomes(b'ssid : "Free"  ; mine\npassword:')
        self.assertEqual(self.s3()[:2], ["Free", ""])

    def test_strange_files(self) -> None:
        """Повторы ключа, метка UTF-8, нет конца последней строки, нет самих ключей."""
        self.begin(b"\xef\xbb\xbfSSID: a\nssid: b\n\n\npassword: c\npassword: d", net_proxy_on="yes", net_proxy_address="p:1")
        self.wifi.go("JOINED", "Home", "secret-1")
        self.becomes(b"\xef\xbb\xbfSSID: a\nssid: Home\n\n\npassword: c\npassword: secret-1")
        self.settings.put("clock.zone", "Rome")
        self.becomes(b"\xef\xbb\xbfSSID: a\nssid: Home\n\n\npassword: c\npassword: secret-1\ntime: 1\n")
        self.assertEqual(self.s3()[:3], ["Home", "secret-1", "1"])

    def test_too_long(self) -> None:
        """Прошивка S3 читает килобайт: длиннее файл не станет, а ключ из 64 букв она не примет."""
        text = b"SSID: a\npassword: b\n" + b"; note\n" * 142
        self.assertLess(len(text), 1024)
        self.begin(text)
        self.wifi.go("JOINED", "Home", "f" * 64)
        self.wait(lambda: any("wifi is not changed" in line for line in self.journal()))
        self.settings.put("net.proxy.address", "long-name.example.org:8080")
        self.settings.put("net.proxy.on", "yes")
        self.wait(lambda: any("proxy is not changed" in line for line in self.journal()))
        self.assertEqual(self.text(), text)

    def test_write_fails(self) -> None:
        self.begin()
        self.disk.set(fail_writes=1000)
        self.wifi.go("JOINED", "Home", "secret-1")
        self.wait(lambda: any("not written" in line for line in self.journal()))
        self.disk.set(fail_writes=0)
        self.wait(lambda: self.s3()[:2] == ["Home", "secret-1"])
        self.app.flush("/evo")
        self.sound(self.disk.image())

    def test_services_restart(self) -> None:
        self.begin()
        self.wifi.stop(restart=True)
        self.wifi = Wifi()
        self.settled()
        self.wait(lambda: self.wifi.watchers)
        self.wifi.go("JOINED", "Home", "secret-1")
        self.wait(lambda: self.s3()[:2] == ["Home", "secret-1"])


if __name__ == "__main__":
    unittest.main()
