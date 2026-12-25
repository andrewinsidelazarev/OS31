"""Наушники, колонка, телефон и компьютер в эфире: сопряжение с любой стороны, переговоры о звуке (AVDTP), сам звук и пульт (AVRCP)."""
import os
import struct

from radio import ClassicHid, word

DISCOVER, ABILITIES, CONFIGURE, CONFIGURATION, OPEN, START, CLOSE, SUSPEND, ABORT, ALL, DELAY = 1, 2, 3, 4, 6, 7, 8, 9, 10, 12, 13
SINK, SOURCE = 1, 0
EVERYTHING = bytes((0xFF, 0xFF, 2, 53))                                                 # любые частоты, каналы, длины; до 53 разрядов
AAC = bytes((7, 8, 0, 2, 0x80, 1, 4, 0x83, 0xE8, 0))                                    # сжатие, которого мы не знаем


def sbc(able: bytes = EVERYTHING) -> bytes:
    return b"\7\6\0\0" + able


class SoundDevice(ClassicHid):
    """ends — концы: номер → (SINK или SOURCE, описание сжатия). first — договаривается само, а не ждёт нас. old — не знает новых вопросов.
    volume — меняет громкость само и об этом говорит."""

    def __init__(self, name: str, ends: dict, able: int = 3, look: int = 0x18, group: int = 4, first: bool = False, old: bool = False, volume: int | None = 64, delay: int | None = 180) -> None:
        super().__init__(name, look, b"", able)
        self.hid, self.group, self.psms = False, group, (1, 0x17, 0x19)
        self.ends, self.first, self.simple, self.volume, self.delay = ends, first, old, volume, delay
        self.want = next((kind for kind, _ in ends.values()), SINK)
        self.said, self.packets, self.answers, self.keys = [], [], [], []               # о чём шла речь; звук; ответы нам; что ответили на кнопки
        self.refuses = {}                                                               # вопрос → код отказа
        self.config, self.stage, self.label, self.script = None, "", 0, None
        self.follow = self.theirs = None                                                # кому сообщать о громкости; каким номером конца хозяин себя назвал
        self.invites = False                                                            # хочет сопрячься само
        self.shy = False                                                                # о своём звуке пока молчит
        self.commands = 0
        self.mtu_out = 672

    def closed(self) -> None:
        super().closed()
        self.stage, self.script, self.config, self.follow, self.signalling, self.media = "", None, None, None, None, None
    signalling = media = None

    # ---- Сопряжение с той стороны ----

    def invite(self) -> None:
        """Человек нашёл ОС в списке телефона и нажал на неё."""
        self.invites, self.asking = True, self.known is not None
        self.come()

    def connected(self) -> None:
        if not self.calls:
            return
        self.calls = False
        if self.invites:
            self.air.event(0x17, self.address) if self.asking else self.introduce()
        elif self.first and self.unencrypted:
            self.ask(0x19)
        elif self.known:
            self.air.event(0x17, self.address)                                          # проверить ключ и зашифровать

    def introduce(self) -> None:
        self.air.event(0x32, self.address + bytes((self.able, 0, 5)))
        self.air.event(0x31, self.address)

    def told(self, code: int, data: bytes) -> None:
        if self.calls_us():
            if code == 0x040B:
                self.trusted = data == self.known
                self.encrypt(0 if self.trusted else 5)
            elif code == 0x040C and self.invites:
                self.introduce()
            elif code == 0x042B:
                assert data == b"\1\0\5"
                self.number = int.from_bytes(os.urandom(4), "big") % 1000000
                self.air.event(0x33, self.address + struct.pack("<I", self.number))
            elif code == 0x042C:
                self.known, self.trusted, self.invites = os.urandom(16), True, False
                self.air.event(0x36, b"\0" + self.address)
                self.air.event(0x18, self.address + self.known + bytes((5 if self.able != 3 else 4,)))
                self.encrypt(0)
            else:
                self.log.append(("отказ", code))
                self.leave(0x05)
            return
        super().told(code, data)

    def calls_us(self) -> bool:
        return self.handle is not None and self.guest
    guest = False

    def come(self) -> None:
        self.guest = True
        super().come()

    def encrypt(self, why: int) -> None:
        self.secure = why == 0
        self.air.event(0x08, struct.pack("<BHB", why, self.handle, self.secure))
        if self.secure:
            if self.first:
                self.ask(0x19)
        else:
            self.leave(0x05)

    def leave(self, reason: int = 0x13) -> None:
        super().leave(reason)
        self.guest = False

    # ---- Каналы ----

    def records(self, service: int) -> bytes:
        kinds = [] if self.shy else [kind for kind, _ in self.ends.values()]
        if service == 0x110B and SINK in kinds or service == 0x110A and SOURCE in kinds:
            return b"\x35\x08\x09\0\1\x35\3\x19" + struct.pack(">H", service)
        return b""

    def opened(self, one: dict) -> None:
        if one["psm"] == 0x19 and self.signalling is None:
            self.signalling = one
            if self.first and self.config is None:
                self.negotiate()
        elif one["psm"] == 0x19:
            self.media, self.stage = one, "open"
            if self.script:
                self.go(None)

    def receive(self, channel: int, data: bytes) -> None:
        one = self.channels.get(channel) if channel != 1 else None
        if one is None or one["psm"] == 1:
            super().receive(channel, data)
        elif one["psm"] == 0x17:
            self.avctp(one, data)
        elif one is self.signalling:
            self.avdtp(data)
        elif one is self.media:
            assert len(data) <= self.mtu_out, len(data)
            self.packets.append((data, self.stage))

    # ---- Переговоры ----

    def tell(self, kind: int, label: int, code: int, body: bytes = b"") -> None:
        self.send(self.signalling["theirs"], bytes((label << 4 | kind, code)) + body)

    def avdtp(self, data: bytes) -> None:
        label, kind, code, body = data[0] >> 4, data[0] & 3, data[1], data[2:]
        if kind:
            self.answers.append((code, kind, body))
            if self.script:
                self.go((kind, body))
            return
        self.said.append((code, body))
        if code in self.refuses:
            why = self.refuses[code]
            self.tell(3, label, code, bytes((0, why) if code == CONFIGURE else (why,)))
        elif code == ALL and self.simple:
            self.tell(1, label, code)
        else:
            self.tell(2, label, code, self.agree_to(code, body))
            if code == CONFIGURE and self.delay is not None and body.endswith(b"\x08\0") and self.want == SINK:
                self.request(DELAY, bytes((self.theirs << 2,)) + struct.pack(">H", self.delay * 10))

    def agree_to(self, code: int, body: bytes) -> bytes:
        if code == DISCOVER:
            return b"".join(bytes((seid << 2, kind << 3)) for seid, (kind, _) in self.ends.items())
        if code in (ABILITIES, ALL):
            return b"\1\0" + self.ends[body[0] >> 2][1] + (b"\x08\0" if code == ALL and self.delay is not None else b"")
        if code == CONFIGURE:
            assert self.ends[body[0] >> 2][1][3:4] != b"\2", "выбрали незнакомое сжатие"
            self.config, self.theirs, self.stage = body[2:], body[1] >> 2, "agreed"
        if code in (START, SUSPEND):
            self.stage = "playing" if code == START else "open"
        if code in (CLOSE, ABORT):
            self.stage, self.media = "", None
        return b""

    def negotiate(self) -> None:
        """Договориться самому: сценарий, где каждый шаг ждёт ответа на прежний."""
        self.script = self.steps()
        next(self.script)

    def go(self, answer) -> None:
        try:
            self.script.send(answer)
        except StopIteration:
            self.script = None

    def request(self, code: int, body: bytes = b"") -> None:
        self.label = self.label + 1 & 15
        self.tell(0, self.label, code, body)

    def steps(self):
        self.request(DISCOVER)
        kind, body = yield
        want = 1 - self.want                                                            # нашему приёмнику нужен чужой источник
        theirs = next(body[at] >> 2 for at in range(0, len(body), 2) if body[at + 1] >> 3 & 1 == want and not body[at] & 2)
        self.request(ABILITIES if self.simple else ALL, bytes((theirs << 2,)))
        kind, able = yield
        assert kind == 2 and able.startswith(b"\1\0\7\6\0\0"), able
        mine = next(iter(self.ends))
        self.theirs = theirs
        self.wish = getattr(self, "wish", b"\x21\x15\2\x35")                            # 44100, joint, 16 блоков, 8 полос, loudness, 53
        reports = b"\x08\0" if b"\x08\0" in able[6:] else b""
        self.request(CONFIGURE, bytes((theirs << 2, mine << 2)) + b"\1\0\7\6\0\0" + self.wish + reports)
        kind, _ = yield
        if kind != 2:
            return
        self.config = b"\1\0\7\6\0\0" + self.wish
        if self.want == SINK and self.delay is not None:
            self.request(DELAY, bytes((theirs << 2,)) + struct.pack(">H", self.delay * 10))
            yield
        self.request(OPEN, bytes((theirs << 2,)))
        kind, _ = yield
        if kind != 2:
            return
        self.ask(0x19)
        yield
        if self.want == SOURCE:
            self.request(START, bytes((theirs << 2,)))
            kind, _ = yield
            self.stage = "playing" if kind == 2 else self.stage

    def demand(self, code: int) -> None:
        """Остановить или начать самому."""
        with self.air.lock:
            self.request(code, bytes((self.theirs << 2,)))
            self.stage = {START: "playing", SUSPEND: "open", CLOSE: "", ABORT: ""}[code]

    def play(self, order: int, time: int, frames: list[bytes]) -> None:
        """Телефон шлёт звук."""
        with self.air.lock:
            self.send(self.media["theirs"], struct.pack(">BBHII", 0x80, 0x60, order & 0xFFFF, time & 0xFFFFFFFF, 7) + bytes((len(frames),)) + b"".join(frames), 1021)

    # ---- Пульт ----

    def avctp(self, one: dict, data: bytes) -> None:
        head, frame = data[0], data[3:]
        if data[1:3] != b"\x11\x0E":
            self.keys.append(("чужой пульт", data))
            return
        if head & 2:                                                                    # ответ нам
            self.keys.append((frame[0], frame[2], frame[3:] if frame[2] else (frame[6], frame[10:])))
            return
        kind, what = frame[0], frame[6]
        body = frame[10:]
        def say(kind: int, data: bytes) -> None:
            self.send(one["theirs"], bytes((head | 2,)) + b"\x11\x0E" + bytes((kind, 0x48, 0, 0, 0x19, 0x58, what, 0)) + struct.pack(">H", len(data)) + data)
        if self.volume is None:
            say(0x0C, b"\3\1\1") if what == 0x10 else say(0x0A, b"\1")
        elif what == 0x10:
            say(0x0C, b"\3\2\1\x0D")
        elif what == 0x31:
            assert (kind, body) == (3, b"\x0D\0\0\0\0"), body
            self.follow = lambda level: say(0x0D, bytes((0x0D, level)))
            say(0x0F, bytes((0x0D, self.volume)))
        elif what == 0x50:
            assert kind == 0
            self.volume = body[0]
            say(9, body)

    def turn(self, volume: int, last: int | None = None) -> None:
        """Человек покрутил громкость на наушниках. `last` — и успел ещё раз, когда хозяин ещё не попросил сообщать снова."""
        with self.air.lock:
            self.volume, follow, self.follow = volume, self.follow, None
            assert follow, "хозяин не просил сообщать"
            follow(volume)
            self.volume = volume if last is None else last

    def remote(self, frame: bytes, service: bytes = b"\x11\x0E") -> None:
        """Сообщение пульта хозяину."""
        with self.air.lock:
            one = next(one for one in self.channels.values() if one["psm"] == 0x17 and one["ready"] == 3)
            self.commands += 1
            self.send(one["theirs"], bytes(((self.commands & 15) << 4,)) + service + frame)

    def press(self, key: int) -> None:
        for state in (0, 0x80):
            self.remote(bytes((0, 0x48, 0x7C, key | state, 0)))

    def order_remote(self, kind: int, what: int, data: bytes) -> None:
        self.remote(bytes((kind, 0x48, 0, 0, 0x19, 0x58, what, 0)) + struct.pack(">H", len(data)) + data)


def headphones(name: str = "Phones", **more) -> SoundDevice:
    return SoundDevice(name, {1: (SINK, sbc())}, **more)


def phone(name: str = "Phone", **more) -> SoundDevice:
    return SoundDevice(name, {1: (SOURCE, sbc(b"\x3F\xFF\2\x35"))}, **dict(dict(able=1, look=0x0C, group=2, first=True), **more))


__all__ = [name for name in globals() if not name.startswith("_")] + ["word"]
