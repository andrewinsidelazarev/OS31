"""Служба bluetooth: звук на наушники и с телефона. Рядом — настоящая служба audio, а ЦАП, эфир и устройства — из Python."""
import importlib.util
import math
import struct
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE)]

from bench import B, E, I, BluetoothTest, Module, OsError, User, advance, word          # noqa: E402
import host                                                                             # noqa: E402
from host import ABI, Service                                                          # noqa: E402
from sound import AAC, ABORT, ALL, CLOSE, CONFIGURE, SINK, SOURCE, START, SUSPEND, SoundDevice, headphones, phone, sbc   # noqa: E402
from radio import ClassicHid                                                           # noqa: E402
from test_sbc import JOINT, Codec                                                       # noqa: E402

spec = importlib.util.spec_from_file_location("audio_bench", HERE.parent / "audio/bench.py")
audio = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audio)
A, Dac, Person, Player, fit, tone = audio.A, audio.Dac, audio.Person, audio.Player, audio.fit, audio.tone


def frames_of(packets: list) -> list[bytes]:
    """Кадры SBC из пакетов: у каждого 12 байтов заголовка RTP и число кадров."""
    out = []
    for data, _ in packets:
        assert data[:2] == b"\x80\x60", data[:2]
        count, body = data[12], data[13:]
        assert 0 < count < 16 and len(body) % count == 0
        out += [body[at:at + len(body) // count] for at in range(0, len(body), len(body) // count)]
    return out


class Network:
    """Службы wifi и net: входит ли плата в сеть."""

    def __init__(self, add, state: str) -> None:
        self.state, self.online = state, False
        add(Service("wifi", "wifi", lambda request, data: (0, (ABI["WIFI_" + self.state], 0, 0, 0), b"Home")))
        add(Service("net", "net", self.net))

    def net(self, request, data):
        assert request.code == ABI["NET_INFO"]
        if request.arg[0]:
            return E["NOT_FOUND"], (), b""
        return 0, (), bytes(64) + struct.pack("<I", ABI["NET_ONLINE"] if self.online else 0) + bytes(32)


class SoundTest(BluetoothTest):
    def setUp(self) -> None:
        super().setUp()
        self.person = Person()

    def add(self, one):
        if type(one).__name__ == "Air":                                                 # служба audio должна быть раньше службы bluetooth
            self.dac = super().add(Dac())
            self.audio = super().add(Module("audio"))
        return super().add(one)

    def output(self, name: str = "Phones") -> dict:
        return next((o for o in self.person.outputs() if o["name"] == name), {})

    def shown(self, name: str = "Phones", step: int = 0) -> dict:
        return self.until(lambda: self.output(name), "выход не появился", step=step)

    def search(self, device: SoundDevice, code=None) -> dict:
        """Найти поиском, а потом сопрячь: класс устройства известен из поиска."""
        self.ready()
        self.air.add(device)
        self.user.ask("SEARCH", 10)
        self.until(lambda: self.user.device(device.name), "не нашли")
        return self.pair(device, code)

    def heard(self, device: SoundDevice, codec: Codec | None = None) -> list:
        """Что прозвучало в наушниках."""
        codec, out = codec or Codec(), []
        for frame in frames_of(list(device.packets)):
            sound = codec.decode(frame)
            self.assertIsInstance(sound, list, "кадр не разобрать")
            out += sound
        return out


class HeadphonesTest(SoundTest):
    def test_play(self) -> None:
        """Сопрягли — появился выход, и звук программ идёт туда. Кончился — наушники отдыхают."""
        phones = headphones()
        found = self.search(phones)
        self.assertEqual((found["kind"], found["flags"] & ~B["CONNECTED"]), (B["SOUND"], B["KNOWN"] | B["PLAYS"]))
        shown = self.shown()
        self.assertEqual((shown["kind"], shown["current"], shown["volume"]), (A["HEADPHONES"], True, 50))
        self.until(lambda: phones.volume == 64, "громкость не поставили")               # 50 из 100 — это 64 из 127
        self.person.ask("VOLUME", 0, 100)
        self.until(lambda: phones.volume == 127, "громкость не поставили")
        player = Player(rate=44100, ms=300)
        start = time.perf_counter()
        player.play(tone(44100, 1.5, 700))
        player.drain()
        spent = time.perf_counter() - start
        self.assertAlmostEqual(spent, 1.5 + 0.18 + 0.05, delta=0.25)                    # задержка самих наушников — 180 мс
        sound = self.heard(phones)
        loud, rest = fit([frame[0] for frame in sound][8000:40000], 44100, 700)
        self.assertAlmostEqual(loud, 0.5, delta=0.005)
        self.assertLess(rest, -45)
        self.assertEqual(self.dac.starts, [])
        # Номера пакетов и время в них идут подряд: по ним наушники узнают потерю.
        heads = [struct.unpack_from(">HII", data, 2) for data, _ in phones.packets]
        size = len(frames_of(phones.packets[:1])) * 128
        self.assertEqual([h[0] for h in heads], [i & 0xFFFF for i in range(len(heads))])
        self.assertEqual([h[1] for h in heads], [i * size for i in range(len(heads))])
        self.assertEqual({stage for _, stage in phones.packets}, {"playing"})
        self.assertGreaterEqual(size, 512)                                              # мелкими пакетами эфир не занимаем
        self.until(lambda: phones.stage == "open", "не остановили", step=200)
        count = len(phones.packets)
        player.play(tone(44100, 0.3, 700))
        self.until(lambda: phones.stage == "playing" and len(phones.packets) > count, "не начали снова")
        self.assertEqual([code for code, _ in phones.said].count(START), 2)

    def test_volume_both_ways(self) -> None:
        """Число одно: крутят здесь — меняется там, крутят там — меняется здесь."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.until(lambda: phones.volume == 64 and phones.follow, "громкость не поставили")
        for level in (100, 127, 0, 32):
            self.until(lambda: phones.follow, "не слушает")
            phones.turn(level)
            self.until(lambda: self.output()["volume"] == (level * 100 + 63) // 127, "громкость наушников не дошла")   # noqa: B023
        self.person.ask("VOLUME", 0, 80)
        self.until(lambda: phones.volume == 102, "громкость не дошла до наушников")

    def test_volume_turned_fast(self) -> None:
        """О каждой перемене наушники сообщают один раз, потом их просят снова. Последний щелчок между этими просьбами не теряется."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.until(lambda: phones.volume == 64 and phones.follow, "громкость не поставили")
        for level, last in ((76, 84), (118, 127), (20, 0)):
            self.until(lambda: phones.follow, "не слушает")
            phones.turn(level, last)
            self.until(lambda: self.output()["volume"] == (last * 100 + 63) // 127, "последний щелчок потерян")   # noqa: B023

    def test_buttons(self) -> None:
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.until(lambda: phones.follow, "пульт не найден")
        for key, code in ((0x44, "PLAY"), (0x46, "PLAY"), (0x4B, "NEXT"), (0x4C, "PREVIOUS"), (0x45, "STOP")):
            phones.press(key)
            self.assertEqual(self.listener.keys(2), [(I["KEY_" + code], True, ""), (I["KEY_" + code], False, "")])
        self.until(lambda: [k[:2] for k in phones.keys].count((9, 0x7C)) == 10, "ответили не на каждую кнопку")
        volume = self.output()["volume"]
        phones.press(0x41)
        self.until(lambda: self.output()["volume"] > volume, "громче не стало")
        phones.press(0x33)                                                              # незнакомая кнопка
        phones.leave()
        self.until(lambda: not self.listener.devices(), "клавиши остались")

    def test_answers_of_remote(self) -> None:
        """Что мы отвечаем пульту: кто мы, что умеем, играет ли звук; на чужое — отказ."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.until(lambda: phones.follow, "пульт не найден")
        phones.keys.clear()
        phones.remote(bytes((1, 0xFF, 0x30, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF)))
        phones.remote(bytes((1, 0xFF, 0x31, 7, 0xFF, 0xFF, 0xFF, 0xFF)))
        phones.order_remote(1, 0x10, b"\2")
        phones.order_remote(1, 0x10, b"\3")
        phones.order_remote(1, 0x20, bytes(9))
        phones.order_remote(3, 0x31, b"\1\0\0\0\0")
        phones.order_remote(1, 0x30, b"")
        phones.remote(bytes((0, 0x48, 0x99, 1)))
        phones.remote(b"\0\0", service=b"\x11\x99")
        self.until(lambda: len(phones.keys) == 9, "ответили не на всё")
        self.assertEqual([k[:2] for k in phones.keys], [(0x0C, 0x30), (0x0C, 0x31), (0x0C, 0), (0x0C, 0), (0x0A, 0), (0x0F, 0), (0x0C, 0), (8, 0x99), ("чужой пульт", phones.keys[-1][1])])
        self.assertEqual(phones.keys[2][2], (0x10, b"\2\1\0\x19\x58"))
        self.assertEqual(phones.keys[5][2], (0x31, b"\1\2"))                            # стоит
        Player(ms=100).write(tone(48000, 0.2, 500))
        self.until(lambda: phones.keys[-1][:3] == (0x0D, 0, (0x31, b"\1\1")), "о том, что звук пошёл, не сказали")

    def test_simple_headphones(self) -> None:
        """Старые и простые: новых вопросов не знают, громкость не меняют, только 48 кГц и короткие кадры. Первым называют незнакомое сжатие."""
        phones = SoundDevice("Old", {3: (SINK, AAC), 5: (SINK, sbc(b"\x12\x15\x20\x23"))}, look=0x14, old=True, volume=None, delay=None)
        self.pair(phones)
        self.assertEqual(self.shown("Old")["kind"], A["SPEAKER"])
        self.assertEqual(phones.config, b"\1\0" + sbc(b"\x12\x15\x20\x23"))
        self.person.ask("VOLUME", 0, 50)                                                # громкость меняем мы сами
        player = Player(rate=48000, ms=200)
        player.play(tone(48000, 0.6, 700))
        player.drain()
        sound = self.heard(phones, Codec(rate=3, mode=2, bitpool=0x23))
        loud, rest = fit([frame[0] for frame in sound][6000:22000], 48000, 700)
        self.assertAlmostEqual(loud, 0.5 / 8, delta=0.002)
        self.assertLess(rest, -30)

    def test_headphones_begin(self) -> None:
        """Наушники включили: они приходят сами и договариваются сами."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        phones.leave()
        self.until(lambda: not self.output(), "выход остался")
        phones.first = True
        for _ in range(2):
            phones.said.clear()
            phones.come()
            self.shown()
            self.assertNotIn(CONFIGURE, [code for code, _ in phones.said])
            player = Player(rate=44100, ms=100)
            player.write(tone(44100, 0.1, 500))
            self.until(lambda: phones.stage == "playing", "не играет")
            phones.leave()
            self.until(lambda: not self.output(), "выход остался")

    def test_connect(self) -> None:
        """Соединить и отпустить по просьбе. Вышли из комнаты — позвать самим."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.user.ask("CONNECT", 0, data=phones.peer)
        self.until(lambda: phones.handle is None and not self.output(), "не отпустили")
        advance(10_000)
        time.sleep(0.1)
        self.assertIsNone(phones.handle)
        self.user.ask("CONNECT", 1, data=phones.peer)
        self.shown()
        # Идёт поиск, и контроллер спрашивает имя у далёкого устройства. Соединит, как только поиск кончится, а вопрос отменит.
        self.user.ask("CONNECT", 0, data=phones.peer)
        self.until(lambda: phones.handle is None and not self.output(), "не отпустили")
        far = self.air.add(ClassicHid("Far", 0x40, b"", tell_name=False))
        far.listening = False
        self.user.ask("SEARCH", 30)
        self.until(lambda: self.air.inquiring, "не ищет")
        self.air.inquiring = False
        self.air.event(0x01, b"\0")
        self.until(lambda: self.air.naming, "имя не спросили")
        self.user.ask("CONNECT", 1, data=phones.peer)
        time.sleep(0.1)
        self.assertIsNone(phones.handle)
        self.user.ask("SEARCH", 0)
        self.shown()
        self.assertIsNone(self.air.naming)
        self.air.devices.remove(far)
        phones.near = False
        phones.leave(0x08)
        self.until(lambda: not self.output(), "выход остался")
        self.until(lambda: self.user.device("Phones")["why"] == B["WHY_SILENT"], "не звали", step=200)
        phones.near = True
        self.shown(step=200)
        phones.near = False
        phones.leave(0x08)
        pages = lambda: [code for code, _ in self.air.commands].count(0x0405)           # noqa: E731
        before = pages()
        for _ in range(60):
            advance(1000)
            time.sleep(0.01)
        self.assertEqual(pages() - before, 3)                                           # и больше не звать: Wi-Fi от этого медленнее
        self.assertEqual(self.user.device("Phones")["flags"], B["KNOWN"] | B["PLAYS"])
        for why, peer in (("NOT_FOUND", bytes(7)), ("BAD_VALUE", b"123")):
            with self.assertRaises(OsError) as error:
                self.user.ask("CONNECT", 1, data=peer)
            self.assertEqual(error.exception.status, E[why])

    def start_again(self) -> None:
        self.service.stop(restart=True)
        self.parts.remove(self.service)
        self.until(lambda: not self.output(), "выход остался")
        self.service = self.add(Module("bluetooth"))
        self.user = User()
        self.ready()

    def test_wifi_first(self) -> None:
        """Радио у Bluetooth и Wi-Fi одно. Пока плата входит в сеть, наушники она сама не зовёт. Но не вечно, а по просьбе человека — сразу."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        network = Network(self.add, "JOINING")
        self.start_again()
        def silent(seconds: int) -> None:
            for _ in range(seconds * 2):
                advance(500)
                time.sleep(0.01)
            self.assertIsNone(phones.handle)
        silent(5)
        network.state = "JOINED"                                                         # вошла, но адреса ещё нет
        silent(5)
        network.online = True
        self.shown(step=100)
        network.state, network.online = "SEARCHING", False                                # сети нет, и искать её можно вечно
        self.start_again()
        silent(12)
        self.shown(step=200)
        self.start_again()
        silent(3)
        self.user.ask("CONNECT", 1, data=phones.peer)
        self.shown()
        network.state = "OFF"
        self.start_again()
        self.shown(step=10)

    def test_remembered(self) -> None:
        """Службу запустили заново: наушники она помнит и зовёт один раз."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.service.stop(restart=True)
        self.parts.remove(self.service)
        self.until(lambda: not self.output(), "выход остался")
        self.service = self.add(Module("bluetooth"))
        self.shown(step=50)
        self.assertEqual(phones.stage, "open")
        # Звали мы: нам и решать, сколько молчания — это обрыв.
        self.assertEqual([data for code, data in self.air.commands if code == 0x0C37][-1], word(phones.handle, 9600))

    def test_refusals(self) -> None:
        """Наушники отказывают на каждом шагу: ни зависаний, ни брошенного выхода."""
        for step, why in ((CONFIGURE, 0x29), (6, 0x31), (1, 0x11), (START, 0x31)):
            with self.subTest(step=step):
                phones = headphones(f"No{step}")
                phones.refuses[step] = why
                self.pair(phones)
                if step == START:
                    self.shown(phones.name)
                    Player(ms=50).write(tone(48000, 0.1, 500))
                    self.until(lambda: [code for code, _ in phones.said].count(START) > 1, "больше не пробует", step=100)   # noqa: B023
                    self.until(lambda: self.dac.starts, "звук не ушёл в ЦАП", step=100)
                    phones.refuses.clear()
                    self.until(lambda: self.output(phones.name)["current"], "звук не вернулся", step=100)   # noqa: B023
                    Player(ms=50).write(tone(48000, 0.1, 500))
                    self.until(lambda: phones.stage == "playing", "не заиграл")         # noqa: B023
                else:
                    self.until(lambda: step in [code for code, _ in phones.said], "не дошло", step=50)   # noqa: B023
                    self.assertEqual(self.output(phones.name), {})
                self.user.ask("FORGET", data=phones.peer)
                self.until(lambda: phones.handle is None, "связь осталась")             # noqa: B023

    def test_nothing_in_common(self) -> None:
        """Общего сжатия нет: поговорили и разошлись."""
        phones = SoundDevice("Strange", {1: (SINK, AAC)})
        self.pair(phones)
        self.until(lambda: phones.handle is not None and ALL in [code for code, _ in phones.said], "не спросили")
        self.assertEqual(self.output("Strange"), {})

    def test_headphones_stop(self) -> None:
        """Наушники сняли: они просят остановиться. Чуть позже предложим снова."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        player = Player(rate=44100, ms=400)
        player.play(tone(44100, 0.4, 500))
        self.until(lambda: phones.stage == "playing", "не играет")
        phones.demand(SUSPEND)
        count = len(phones.packets)
        time.sleep(0.2)
        self.assertLessEqual(len(phones.packets), count + 2)
        self.assertEqual(phones.answers[-1][:2], (SUSPEND, 2))
        self.until(lambda: phones.stage == "playing", "не предложили снова", step=100)
        phones.demand(ABORT)
        self.until(lambda: not self.output(), "выход остался")

    def test_audio_restarted(self) -> None:
        """Служба audio упала и запущена заново: наушники снова её выход."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.audio.stop(restart=True)
        self.parts.remove(self.audio)
        self.audio = Module("audio")
        self.parts.insert(self.parts.index(self.air), self.audio)
        self.person = Person()
        self.shown(step=100)
        Player(ms=50).write(tone(48000, 0.1, 500))
        self.until(lambda: phones.stage == "playing", "не играет")

    def test_music_rules_the_air(self) -> None:
        """Пока идёт музыка, радио делится с Wi-Fi иначе, а связь устроена под звук: ведём её мы, и наушники не дремлют. Кончилась — всё как было."""
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.until(lambda: phones.follow, "пульт не найден")
        self.assertFalse(self.air.music)
        self.air.masters.add(phones)
        self.air.event(0x14, struct.pack("<BHBH", 0, phones.handle, 2, 800))            # задремали
        player = Player(rate=44100, ms=300)
        player.play(tone(44100, 1.0, 500))
        self.until(lambda: phones.stage == "playing", "не играет")
        self.until(lambda: self.air.music and self.air.policy.get(phones.handle) == 0, "связь не под музыку")
        self.assertNotIn(phones, self.air.masters)
        self.until(lambda: struct.pack("<H", phones.handle) in [data for code, data in self.air.commands if code == 0x0804], "не разбудили")
        self.until(lambda: phones.stage == "open", "не остановили", step=200)
        self.until(lambda: not self.air.music and self.air.policy[phones.handle] == 5, "не вернули как было")
        player.play(tone(44100, 1.0, 500))
        self.until(lambda: self.air.music, "музыка не видна радио")
        phones.leave()                                                                  # связь пропала посреди песни
        self.until(lambda: not self.air.music, "радио всё ещё ждёт музыку")

    def test_tight_air(self) -> None:
        """Эфира чуть меньше, чем нужно: звук сжимается сильнее и не прерывается, а когда отпустило — возвращается прежний."""
        self.air.rooms = (4, 3)
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.until(lambda: phones.follow, "пульт не найден")
        real, waiting, stop = self.air.event, [], threading.Event()
        def event(code: int, body: bytes) -> None:
            waiting.append((code, body)) if code == 0x13 else real(code, body)
        def leak() -> None:                                                             # эфир пропускает 52 пакета в секунду, а нужно 69
            due = time.perf_counter()
            while not stop.is_set():
                due += 1 / 52
                time.sleep(max(due - time.perf_counter(), 0))
                if waiting:
                    real(*waiting.pop(0))
        self.air.event = event
        thread = threading.Thread(target=leak, daemon=True)
        thread.start()
        try:
            player = Player(rate=44100, ms=1000)
            player.play(tone(44100, 4.0, 500))
            player.drain()
        finally:
            stop.set()
            thread.join()
            self.air.event = real
            for one in waiting:
                real(*one)
        pools = [frame[2] for frame in frames_of(list(phones.packets))]
        self.assertEqual(pools[0], 53)
        self.assertLess(min(pools), 45)
        self.assertGreaterEqual(min(pools), 22)
        heads = [struct.unpack_from(">HI", data, 2) for data, _ in phones.packets]
        self.assertEqual([order for order, _ in heads], list(range(len(heads))))
        self.assertGreater(len(self.heard(phones)), 3.9 * 44100)                        # ни один кусок не пропал
        self.assertNotIn("broke off", host.journal())

    def test_slow_air(self) -> None:
        """Эфир не успевает: пакеты не копятся без меры, и наушники звук не теряют навсегда."""
        self.air.rooms = (4, 3)
        phones = headphones()
        self.pair(phones)
        self.shown()
        self.until(lambda: phones.follow, "пульт не найден")
        hold, self.air.lazy = self.air.inside, True
        real, waiting = self.air.event, []
        def event(code: int, body: bytes) -> None:                                      # освобождать место в десять раз медленнее звука
            waiting.append((code, body)) if code == 0x13 else real(code, body)
        self.air.event = event
        player = Player(rate=44100, ms=1000)
        player.play(tone(44100, 1.0, 500))
        time.sleep(1.0)
        count = len(phones.packets)
        self.assertLessEqual(count, 5)
        self.air.event, self.air.lazy = real, False
        for one in waiting:
            real(*one)
        self.until(lambda: len(phones.packets) > count + 5, "звук не вернулся", step=0)
        self.assertLess(len(phones.packets) - count, 40)
        del hold


class PhoneTest(SoundTest):
    def invite(self, device: SoundDevice, code=lambda *_: None, why: str = "NONE", step: int = 0) -> dict:
        """ОС видна, и её нашли на телефоне."""
        self.ready()
        if device.air is None:
            self.air.add(device)
        self.user.ask("VISIBLE", 60)
        self.until(lambda: self.air.page == 3, "не видна")
        self.assertEqual(self.user.state()[1] & B["SHOWN"], B["SHOWN"])
        device.invite()
        code(*self.user.event(B["ASKS"])[1:3])
        self.assertEqual(self.user.event(B["PAIRED"], 20, step)[1], B["WHY_" + why])
        return self.user.device(device.name)

    def yes(self, *_) -> None:
        self.user.ask("ANSWER", 1)

    def test_music_from_phone(self) -> None:
        """Телефон нашёл нас, сверил число и играет через нас."""
        device = phone()
        def compare(kind: int, number: int) -> None:
            self.assertEqual((kind, number), (B["CONFIRM"], device.number))
            self.assertEqual(self.user.details()["device"], device.peer)
            self.user.ask("ANSWER", 1)
        found = self.invite(device, compare)
        self.assertEqual((found["kind"], found["flags"] & ~B["CONNECTED"]), (B["PHONE"], B["KNOWN"] | B["CHECKED"] | B["SENDS"]))
        self.until(lambda: self.air.page == 2, "видна и дальше")
        self.until(lambda: device.stage == "playing", "не договорились")
        self.assertIn((13, 2, b""), device.answers + [(13, 2, b"")])
        self.until(lambda: (13, struct.pack(">BH", 4, 1500)) in device.said, "о задержке не сказали")
        codec, sound = Codec(bitpool=0x35, mode=JOINT), tone(44100, 1.2, 700, kind="F32")
        frames = codec.encode([pair for pair in struct.iter_unpack("<ff", sound)])
        start = time.perf_counter()
        for i in range(0, len(frames), 5):
            device.play(i // 5, i * 128, frames[i:i + 5])
            while time.perf_counter() - start < i * 128 / 44100 - 0.02:
                time.sleep(0.001)
        self.assertEqual([(s["title"], s["rate"], s["level"]) for s in self.person.streams()], [("Phone", 44100, 100)])
        time.sleep(0.3)
        heard = self.dac.sound()
        at = audio.begin(heard)
        for begin in range(at + 6000, at + 36000, 6000):                                # куски короткие: часы у телефона свои, и скорость чуть меняется
            loud, rest = fit([frame[0] / 2 ** 31 for frame in heard[begin:begin + 2000]], self.dac.rate or 44100, 700)
            self.assertAlmostEqual(loud, 0.5, delta=0.01)
            self.assertLess(rest, -35)
        self.ask_volume(device)
        device.demand(SUSPEND)
        device.leave()
        self.until(lambda: not self.person.streams(), "поток остался")
        device.come()                                                                   # на следующий день приходит сам
        self.until(lambda: device.stage == "playing", "не соединился")

    def ask_volume(self, device: SoundDevice) -> None:
        """Громкость крутят на телефоне, а убавляем мы."""
        device.keys.clear()
        self.until(lambda: any(one["psm"] == 0x17 and one["ready"] == 3 for one in device.channels.values()), "пульта нет")
        device.order_remote(3, 0x31, b"\x0D\0\0\0\0")
        device.order_remote(0, 0x50, b"\x40")
        self.until(lambda: (9, 0, (0x50, b"\x40")) in device.keys, "громкость не приняли")
        self.assertEqual(device.keys[0], (0x0F, 0, (0x31, b"\x0D\x7F")))
        self.until(lambda: self.person.streams()[0]["level"] == 50, "громкость потока прежняя")

    def test_nothing_to_compare(self) -> None:
        """Сверять нечего: всё равно спросить. Отказали — не сопрягать."""
        device = phone("Box", able=3)
        self.invite(device, lambda kind, number: (self.assertEqual((kind, number), (B["ALLOW"], 0)), self.user.ask("ANSWER", 0)), "PERSON")
        self.until(lambda: device.handle is None, "связь осталась")
        self.assertEqual((self.user.devices(), device.known), ([], None))
        self.assertEqual(self.invite(device, self.yes)["flags"] & B["KNOWN"], B["KNOWN"])

    def test_nobody_answers(self) -> None:
        device = phone()
        self.invite(device, why="PERSON", step=1000)
        self.until(lambda: device.handle is None, "связь осталась")

    def test_answer_goes_to_the_right_one(self) -> None:
        """Отказали одному, и сразу просится другой: ответ «да» — о втором."""
        first, second = phone("First"), phone("Second")
        self.invite(first, lambda *_: self.user.ask("ANSWER", 0), "PERSON")
        self.invite(second, self.yes)
        self.assertEqual((first.known, second.known is not None), (None, True))

    def test_only_while_visible(self) -> None:
        self.ready()
        device = self.air.add(phone())
        device.invite()
        self.until(lambda: "не пустили" in device.log, "пустили")
        self.user.ask("VISIBLE", 30)
        self.until(lambda: self.air.page == 3, "не видна")
        advance(30_000)
        self.until(lambda: self.air.page == 0 and self.user.state()[1] == 0, "видна и дальше")
        device.log.clear()
        device.invite()
        self.until(lambda: "не пустили" in device.log, "пустили")
        with self.assertRaises(OsError):
            self.user.ask("VISIBLE", 301)
        self.user.ask("VISIBLE", 30)
        self.user.ask("VISIBLE", 0)
        self.until(lambda: self.air.page == 0, "видна и дальше")

    def test_only_a_look(self) -> None:
        """Телефон спросил, что мы умеем, и ушёл. Человека не беспокоить."""
        self.ready()
        device = self.air.add(phone())
        device.connected = lambda: None
        self.user.ask("VISIBLE", 60)
        self.until(lambda: self.air.page == 3, "не видна")
        device.come()
        self.until(lambda: device.handle, "не пустили")
        device.leave()
        self.until(lambda: self.user.state()[1] == B["SHOWN"], "сопряжение не кончилось")
        self.assertEqual([event for event in self.user.kept if event[0] in (B["PAIRED"], B["ASKS"])], [])
        device.come()
        self.until(lambda: device.handle, "второй раз не пустили")
        self.until(lambda: device.handle is None, "молчаливого гостя держат", step=1000)

    def test_forgotten_by_phone(self) -> None:
        """На телефоне нас забыли и нашли снова: сопрячь заново. А знакомый с верным ключом просто соединяется."""
        device = phone()
        self.invite(device, self.yes)
        self.until(lambda: device.stage == "playing", "не договорились")
        device.leave()
        self.until(lambda: not self.user.device("Phone")["flags"] & B["CONNECTED"], "не заметили разрыв")
        self.user.ask("VISIBLE", 60)
        self.until(lambda: self.air.page == 3, "не видна")
        device.come()
        self.until(lambda: device.stage == "playing", "не договорились", step=10)
        self.assertEqual([event for event in self.user.kept if event[0] in (B["PAIRED"], B["ASKS"])], [])
        device.leave()
        self.until(lambda: not self.user.device("Phone")["flags"] & B["CONNECTED"], "не заметили разрыв")
        device.known = None
        self.invite(device, self.yes)
        self.until(lambda: device.stage == "playing", "не договорились")
        self.assertEqual(len(self.user.devices()), 1)

    def test_impostor(self) -> None:
        """Чужой с адресом нашего телефона: ключа нет — нет и звука."""
        device = phone()
        self.invite(device, self.yes)
        self.until(lambda: device.stage == "playing", "не договорились")
        device.leave()
        self.until(lambda: not self.user.device("Phone")["flags"] & B["CONNECTED"], "не заметили разрыв")
        device.unencrypted, device.stage, device.known = True, "", bytes(16)
        device.come()
        self.until(lambda: device.log and device.handle is None or not self.user.device("Phone")["flags"] & B["CONNECTED"], "не прогнали", step=100)
        self.assertEqual((device.stage, self.person.streams()), ("", []))

    def test_our_services(self) -> None:
        """Описание наших услуг: что ищут, то и находят; длинный ответ — кусками."""
        self.ready()
        device = self.air.add(phone())
        answers = []
        device.connected = lambda: device.ask(1)
        real = device.receive
        device.receive = lambda channel, data: answers.append(data) if device.channels.get(channel, {}).get("psm") == 1 else real(channel, data)
        self.user.ask("VISIBLE", 60)
        self.until(lambda: self.air.page == 3, "не видна")
        device.come()
        one = self.until(lambda: next((one for one in device.channels.values() if one["ready"] == 3), None), "канал не открыт")

        def ask(code: int, body: bytes) -> bytes:
            answers.clear()
            with self.air.lock:
                device.send(one["theirs"], bytes((code, 0, 9)) + struct.pack(">H", len(body)) + body)
            return self.until(lambda: answers and answers[0], "нет ответа")
        for uuid, found in ((0x110B, [2]), (0x110A, [1]), (0x110C, [3]), (0x110E, [3, 4]), (0x0100, [1, 2, 3, 4]), (0x1002, [1, 2, 3, 4]), (0x1124, [])):
            answer = ask(2, b"\x35\3\x19" + struct.pack(">H", uuid) + b"\0\x0A\0")
            count = len(found)
            self.assertEqual(answer, b"\3\0\x09" + struct.pack(f">HHH{count}I", 5 + 4 * count, count, count, *(0x10000 + n for n in found)) + b"\0", hex(uuid))
        long = b"\x35\x11\x1C" + bytes.fromhex("0000110B00001000800000805F9B34FB")
        self.assertEqual(ask(2, long + b"\0\x0A\0")[5:-1], struct.pack(">HHI", 1, 1, 0x10002))
        whole, more, pieces = b"", b"\0", 0
        while True:
            answer = ask(6, b"\x35\3\x19\1\0" + b"\0\x30" + b"\x35\5\x0A\0\0\xFF\xFF" + more)
            size = struct.unpack_from(">H", answer, 5)[0]
            whole, more, pieces = whole + answer[7:7 + size], answer[7 + size:], pieces + 1
            if more == b"\0":
                break
        self.assertGreater(pieces, 5)
        self.assertEqual(whole[0], 0x36)
        self.assertEqual(struct.unpack_from(">H", whole, 1)[0], len(whole) - 3)
        self.assertEqual(whole, ask(6, b"\x35\3\x19\1\0" + b"\xFF\xFF" + b"\x35\5\x0A\0\0\xFF\xFF\0")[7:-1])
        self.assertEqual(ask(4, struct.pack(">I", 0x10002) + b"\0\xFF\x35\3\x09\0\1\0")[7:], b"\x35\x08\x09\0\1\x35\3\x19\x11\x0B\0")
        for code, body, why in ((4, struct.pack(">I", 7) + b"\0\xFF\x35\3\x09\0\1\0", 2), (9, b"\x35\3\x19\1\0\0\x30", 3), (6, b"\x35", 3), (6, b"\x35\3\x19\1\0\0\x30\x35\3\x09\0\1\2\x7F\xFF", 5)):
            self.assertEqual(ask(code, body), b"\1\0\x09\0\2\0" + bytes((why,)))

    def test_garbage(self) -> None:
        """Сопряжённый телефон сошёл с ума: служба жива, звук не ломается."""
        device = phone()
        self.invite(device, self.yes)
        self.until(lambda: device.stage == "playing", "не договорились")
        self.until(lambda: any(one["psm"] == 0x17 and one["ready"] == 3 for one in device.channels.values()), "пульта нет")
        frame = Codec().encode([(0.1, 0.1)] * 128)[0]
        with self.air.lock:
            put = lambda one, data: device.send(one["theirs"], data)                    # noqa: E731
            control = next(one for one in device.channels.values() if one["psm"] == 0x17)
            for data in (b"", b"\x80", b"\x80\x60" + bytes(10), b"\x8F\x60" + bytes(11), b"\x90\x60" + bytes(14) + b"\xFF\xFF", b"\xA0\x60" + bytes(11) + b"\xFF",
                         b"\x80\x60" + bytes(10) + b"\1" + frame[:50], b"\x80\x60" + bytes(10) + b"\2" + frame + b"junk", b"\x80\x60" + bytes(10) + b"\x81" + frame):
                put(device.media, data)
            for data in (b"", b"\0", b"\x04\1", b"\0\3", b"\0\3\4", b"\0\3\4\4\7", b"\0\3\4\4\7\6\0\0\xFF\xFF\2\x35", b"\0\4\x3C", b"\0\2", b"\0\7\4", b"\0\7", b"\0\x0A\x3C", b"\0\5\4\7\1\0",
                         b"\0\x3F\1\2\3", b"\2\1", b"\3\7\1", b"\0\x0D\4", b"\0\1", b"\0\6\4"):
                put(device.signalling, data)
            for data in (b"", b"\0", b"\0\x11\x0E", b"\0\x11\x0E\0", b"\0\x11\x0E\0\x48\0\0\x19\x58\x31\0\0\5", b"\2\x11\x0E\x0D\x48\0\0\x19\x58\x31\0\0\2\x0D\x20", b"\4\x11\x0E\0\x48\x7C",
                         b"\0\x11\x0E\0\x48\0\0\x19\x58\x50\0\0\0", b"\0\x11\x0E\0\x48\0\0\x19\x58\x50\0\xFF\xFF\1", b"\0\x11\x0E\0\x48\x7C"):
                put(control, data)
        self.until(lambda: self.person.streams(), "звук не дошёл")
        for i in range(40):
            device.play(i, i * 640, [frame] * 5)
            time.sleep(0.01)
        self.until(lambda: self.dac.starts, "не звучит")
        self.assertEqual(device.stage, "playing")
        device.demand(CLOSE)
        self.until(lambda: not self.person.streams(), "поток остался")

    def test_both_at_once(self) -> None:
        """Телефон играет, а слушают в наушниках."""
        device, phones = phone(), headphones()
        self.invite(device, self.yes)
        self.until(lambda: device.stage == "playing", "не договорились")
        self.pair(phones)
        self.shown()
        self.person.ask("VOLUME", 0, 100)
        self.until(lambda: phones.volume == 127, "громкость не поставили")
        frames = Codec().encode([(v, v) for v in (0.5 * math.sin(2 * math.pi * 700 * i / 44100) for i in range(44100))])
        start = time.perf_counter()
        for i in range(0, len(frames), 5):
            device.play(i // 5, i * 128, frames[i:i + 5])
            while time.perf_counter() - start < i * 128 / 44100 - 0.02:
                time.sleep(0.001)
        time.sleep(0.2)
        sound = [frame[0] for frame in self.heard(phones)]
        at = next(i for i, v in enumerate(sound) if abs(v) > 0.1)
        loud, _ = fit(sound[at + 6000:at + 26000], 44100, 700)
        self.assertAlmostEqual(loud, 0.5, delta=0.03)

    def test_computer(self) -> None:
        """Компьютер умеет и то и другое: слушаем его мы, а нас он — только если попросит сам."""
        pc = SoundDevice("PC", {1: (SOURCE, sbc(b"\x3F\xFF\2\x35")), 2: (SINK, sbc())}, able=1, look=0x0C, group=1)
        self.search(pc, lambda *_: self.user.ask("ANSWER", 1))
        found = self.user.device("PC")
        self.assertEqual((found["kind"], found["flags"] & (B["PLAYS"] | B["SENDS"])), (B["COMPUTER"], B["SENDS"]))
        self.until(lambda: pc.stage == "open", "не договорились")
        self.assertEqual(pc.theirs, 2)                                                  # наш конец — приёмник
        self.assertEqual([one["name"] for one in self.person.outputs()], ["DAC"])

    def test_both_propose(self) -> None:
        """Обе стороны предложили одно и то же сразу, и обе согласились: так бывает с Windows. Канал для звука один."""
        phones = headphones(first=True)
        self.pair(phones)
        self.until(lambda: phones.stage == "open", "не договорились")
        self.shown()
        for _ in range(15):
            advance(1000)
            time.sleep(0.02)
        self.assertEqual((phones.stage, self.output(phones.name)["current"]), ("open", True))
        self.assertEqual([code for code, _ in phones.said].count(ABORT), 0)
        self.assertEqual(sum(one["psm"] == 0x19 for one in phones.channels.values()), 2)

    def test_shy_computer(self) -> None:
        """Windows говорит о своём звуке не сразу, а когда разглядит наши услуги."""
        pc = SoundDevice("PC", {1: (SOURCE, sbc(b"\x3F\xFF\2\x35"))}, able=1, look=0x0C, group=1, first=True)
        pc.shy, pc.psms = True, (1,)
        self.search(pc, lambda *_: self.user.ask("ANSWER", 1))
        self.assertEqual(self.user.device("PC")["flags"] & (B["PLAYS"] | B["SENDS"]), B["SENDS"])
        self.until(lambda: pc.handle is None, "не отпустили", step=500)
        pc.shy, pc.psms = False, (1, 0x17, 0x19)
        pc.come()
        self.until(lambda: pc.stage == "playing", "не заиграл")


if __name__ == "__main__":
    unittest.main()
