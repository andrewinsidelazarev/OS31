"""Служба bluetooth: сопряжение, клавиши и мыши, память об устройствах."""
import struct
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE)]

from bench import B, E, GAMEPAD, I, KEYBOARD, MEDIA, MOUSE, PLAIN_MOUSE, BluetoothTest, ClassicHid, HidLe, LeDevice, Listener, Module, OsError, User, advance, host, part, word   # noqa: E402, F401


class NameTest(BluetoothTest):
    """Под каким именем плату видят телефоны."""
    settings_at_start = {"bluetooth.name": "Кухня"}

    def said(self, code: int) -> bytes:
        return next((data for number, data in reversed(self.air.commands) if number == code), b"")

    def test_name(self) -> None:
        self.ready()
        name = "Кухня".encode()
        self.assertEqual(self.said(0x0C13), name.ljust(248, b"\0"))
        self.assertEqual(self.said(0x0C52)[1:3 + len(name)], bytes((len(name) + 1, 9)) + name)
        self.settings.put("bluetooth.name", "Hall")                                     # сменили — назвались по-новому сразу
        self.until(lambda: self.said(0x0C13) == b"Hall".ljust(248, b"\0"), "прежнее имя")
        self.settings.put("bluetooth.name", "")
        self.until(lambda: self.said(0x0C13).startswith(b"OS31\0"), "без обычного имени")
        self.settings.put("bluetooth.name", "я" * 100)                                  # длинное обрезается по букве
        self.until(lambda: self.said(0x0C13) == ("я" * 30).encode().ljust(248, b"\0"), "не обрезано")


class LeTest(BluetoothTest):
    def keyboard(self, name: str = "Keys", **more) -> HidLe:
        return HidLe(name, 0x3C1, KEYBOARD + MEDIA + MOUSE, (1, 2, 3), 1, **more)

    def test_mouse(self) -> None:
        mouse = HidLe("MX Mouse", 0x3C2, PLAIN_MOUSE, (0,))
        found = self.pair(mouse)
        self.assertEqual((found["kind"], found["peer"], found["flags"]), (B["MOUSE"], mouse.peer, B["KNOWN"] | B["CONNECTED"]))
        self.assertEqual(self.listener.devices(), [(I["MOUSE"], "MX Mouse")])
        mouse.report(0, bytes((1, 5, 0xFB, 1)))
        event = self.listener.events()[0]
        self.assertEqual((event[0], event[2], event[3]), (I["EV_MOUSE"], 5 | 0xFFFB << 16, 1 | 1 << 16))
        self.until(lambda: self.user.device("MX Mouse")["battery"] == 87)
        mouse.battery[0] = 50
        mouse.notify(mouse.battery_row, b"\x32")
        self.until(lambda: self.user.device("MX Mouse")["battery"] == 50)

    def test_keyboard_with_everything(self) -> None:
        """Клавиатура с клавишами громкости и с мышью внутри: три устройства в одном. Лампочка Caps Lock."""
        keys = self.keyboard()
        self.assertEqual(self.pair(keys)["kind"], B["COMBO"])
        self.assertEqual(sorted(self.listener.devices()), [(I["KEYBOARD"], "Keys"), (I["MOUSE"], "Keys")])
        self.type(keys, "az1")
        self.assertEqual(self.listener.keys(6), [(4, True, "a"), (4, False, "a"), (29, True, "z"), (29, False, "z"), (30, True, "1"), (30, False, "1")])
        keys.report(1, bytes((0x22, 0, 4, 5, 0, 0, 0, 0)))                              # оба Shift, A и B сразу
        self.assertEqual(sorted(self.listener.keys(4)), [(4, True, "A"), (5, True, "B"), (225, True, ""), (229, True, "")])
        keys.report(1, bytes((0x02, 0, 5, 0, 0, 0, 0, 0)))                              # A и правый Shift отпустили, B держат
        self.assertEqual(sorted(self.listener.keys(2)), [(4, False, "A"), (229, False, "")])
        keys.report(1, bytes((0x02, 0, 1, 1, 1, 1, 1, 1)))                              # нажато слишком много: ничего не менять
        keys.report(1, bytes(8))
        self.assertEqual(sorted(self.listener.keys(2)), [(5, False, "b"), (225, False, "")])
        keys.report(2, word(0xE9))
        keys.report(2, word(0))
        self.assertEqual(self.listener.keys(2), [(I["KEY_LOUDER"], True, ""), (I["KEY_LOUDER"], False, "")])
        keys.report(2, word(0xCD))
        keys.report(2, word(0xB5))
        self.assertEqual(self.listener.keys(3), [(I["KEY_PLAY"], True, ""), (I["KEY_PLAY"], False, ""), (I["KEY_NEXT"], True, "")])
        keys.report(2, word(0))
        self.listener.events()
        keys.report(3, struct.pack("<BBBBbb", 2, 0x01, 0xE0, 0xFF, -1, 3))              # x = 1, y = -2: по 12 разрядов
        self.assertEqual([e[2:4] for e in self.listener.events(2)], [(1 | 0xFFFE << 16, 0xFFFF | 2 << 16), (0, 2 << 16 | 3 << 24)])   # боковое колесо — отдельно
        self.until(lambda: keys.lit() == [b"\0"], "лампочки не погашены в начале")
        keys.report(1, bytes((0, 0, 57, 0, 0, 0, 0, 0)))
        keys.report(1, bytes(8))
        self.until(lambda: keys.lit() == [b"\0", b"\2"], "Caps Lock не зажёгся")
        self.listener.events(2)
        self.type(keys, "q")
        self.assertEqual(self.listener.keys(2), [(20, True, "Q"), (20, False, "Q")])

    def test_gamepad(self) -> None:
        pad = HidLe("Pad", 0x3C4, GAMEPAD, (1,))
        self.assertEqual(self.pair(pad)["kind"], B["GAMEPAD"])
        self.assertEqual(self.listener.devices(), [(I["GAMEPAD"], "Pad")])
        still = struct.pack("<HHHHHHBH", 32768, 32768, 32768, 32768, 0, 0, 0, 0)
        pad.report(1, still)
        self.listener.events(20, 0.5)
        pad.report(1, struct.pack("<HHHHHHBH", 65535, 0, 32768, 32768, 1023, 0, 2, 0x201))
        events = self.listener.events(7, 1)
        buttons = {(e[2] & 0xFF, bool(e[2] & I["PRESSED"])) for e in events if e[0] == I["EV_BUTTON"]}
        axes = {e[2]: e[3] - (1 << 32 if e[3] >> 31 else 0) for e in events if e[0] == I["EV_AXIS"]}
        self.assertEqual(buttons, {(1, True), (10, True), (I["PAD_UP"], True), (I["PAD_RIGHT"], True)})
        self.assertEqual(axes, {I["AXIS_X"]: 32767, I["AXIS_Y"]: -32768, I["AXIS_BRAKE"]: 32767})
        pad.report(1, still)
        events = self.listener.events(7, 1)
        self.assertEqual({(e[2] & 0xFF, bool(e[2] & I["PRESSED"])) for e in events if e[0] == I["EV_BUTTON"]}, {(1, False), (10, False), (I["PAD_UP"], False), (I["PAD_RIGHT"], False)})

    def test_gamepad_faster_than_program(self) -> None:
        """Рычажок шлёт сотни положений, а программа занята: важно последнее, и ни одна кнопка не пропала."""
        pad = HidLe("Pad", 0x3C4, GAMEPAD, (1,))
        self.pair(pad)
        state = lambda x, buttons: struct.pack("<HHHHHHBH", x, 32768, 32768, 32768, 0, 0, 0, buttons)   # noqa: E731
        pad.report(1, state(32768, 0))
        self.listener.events(20, 0.5)
        for turn in range(600):
            pad.report(1, state(32768 + turn * 10, 1 if 200 <= turn < 400 else 0))
            if turn % 50 == 0:
                self.until(lambda: not self.air.queue, "служба не забирает")
        events = self.listener.events(1000, 1)
        self.assertEqual([bool(e[2] & I["PRESSED"]) for e in events if e[0] == I["EV_BUTTON"]], [True, False])
        self.assertEqual([e for e in events if e[0] == I["EV_AXIS"]][-1][2:4], (I["AXIS_X"], 5990))
        self.assertNotIn(I["EV_LOST"], [e[0] for e in events])

    def test_every_way_to_pair(self) -> None:
        """Новый способ и старый, и чем сверять число."""
        ways = [(able, new) for able in (3, 2, 0, 1) for new in (True, False)]
        for able, new in ways:
            with self.subTest(able=able, new=new):
                device = HidLe(f"K{able}{new:d}", 0x3C1, KEYBOARD, (1,), 1, able=able, new=new)
                def code(kind: int, number: int) -> None:
                    if able == 2:
                        self.assertEqual(kind, B["SHOW"])
                        device.type(number)
                    elif kind == B["CONFIRM"]:
                        self.assertEqual((able, new, number), (1, True, device.shown))
                        self.user.ask("ANSWER", 1)
                    else:
                        self.assertEqual((kind, number), (B["ENTER"], 0))
                        self.user.ask("ANSWER", 1, device.shown)
                found = self.pair(device, code if able != 3 else None)
                self.assertEqual(bool(found["flags"] & B["CHECKED"]), able != 3)
                self.type(device, "k")
                self.assertEqual(self.listener.keys(2)[0], (14, True, "k"))
                self.assertEqual(self.user.details()["question"], 0)
                self.user.ask("FORGET", data=device.peer)
                self.until(lambda: device.handle is None, "связь не разорвана")
                self.assertEqual(self.user.devices(), [])

    def test_wrong_number(self) -> None:
        for able, new in ((2, True), (2, False), (0, True), (0, False)):
            with self.subTest(able=able, new=new):
                device = HidLe(f"W{able}{new:d}", 0x3C1, KEYBOARD, (1,), 1, able=able, new=new)
                wrong = lambda kind, number: device.type((number + 1) % 1000000) if able == 2 else self.user.ask("ANSWER", 1, (device.shown + 1) % 1000000)   # noqa: E731, B023
                self.pair(device, wrong, "CODE")
                self.assertEqual(self.user.devices(), [])
                self.until(lambda: device.handle is None, "связь не разорвана")

    def test_person_refuses_or_is_away(self) -> None:
        device = HidLe("Screen", 0x3C1, KEYBOARD, (1,), 1, able=1)
        self.pair(device, lambda *_: self.user.ask("ANSWER", 0), "PERSON")
        self.pair(device, lambda *_: None, "PERSON", 1000)
        self.until(lambda: device.handle is None, "связь не разорвана")
        with self.assertRaises(OsError) as error:
            self.user.ask("ANSWER", 1)
        self.assertEqual(error.exception.status, E["NOT_FOUND"])

    def test_silent_and_absent(self) -> None:
        self.ready()
        device = HidLe("Far", 0x3C1, KEYBOARD, (1,))
        device.near = False
        self.air.add(device)
        self.user.ask("PAIR", data=device.peer)
        with self.assertRaises(OsError) as error:
            self.user.ask("PAIR", data=device.peer)
        self.assertEqual(error.exception.status, E["BUSY"])
        self.until(lambda: self.air.dialing, "не зовёт")
        self.assertEqual(self.user.event(B["PAIRED"], step=1000)[1], B["WHY_SILENT"])
        self.assertIsNone(self.air.dialing)
        device.near = True                                                              # соединяется, но молчит
        device.receive = lambda channel, data: None
        self.user.ask("PAIR", data=device.peer)
        self.until(lambda: device.handle, "не соединилось")
        self.until(lambda: self.user.kept or self.user.state()[1] == 0, "сопряжение не кончилось", step=1000)
        self.assertEqual(self.user.event(B["PAIRED"])[1], B["WHY_SILENT"])

    def test_liars(self) -> None:
        """Обманщик при сопряжении: точка не на кривой, наш же открытый ключ, не то число, ключ длиннее возможного."""
        for lie in ("not on curve", "mirror", "wrong number", "huge keys"):
            with self.subTest(lie=lie):
                device = HidLe(lie, 0x3C1, KEYBOARD, (1,))
                device.lies = lie
                self.ready()
                self.air.add(device)
                self.user.ask("PAIR", data=device.peer)
                self.assertNotEqual(self.user.event(B["PAIRED"], 30)[1], B["WHY_NONE"])
                self.assertEqual(self.user.devices(), [])
                self.until(lambda: device.handle is None, "связь не разорвана")

    def test_short_key(self) -> None:
        """Ключ короче шестнадцати байтов: стандарт разрешает, служба — нет."""
        device = HidLe("Weak", 0x3C1, KEYBOARD, (1,), new=False)
        device.size = 7
        self.ready()
        self.air.add(device)
        self.user.ask("PAIR", data=device.peer)
        self.assertNotEqual(self.user.event(B["PAIRED"], 30)[1], B["WHY_NONE"])

    def test_comes_back(self) -> None:
        """Мышь уснула и проснулась; служба упала; адаптер сбился; input упала — всё возвращается само."""
        mouse = HidLe("Mouse", 0x3C2, PLAIN_MOUSE, (0,), private=True)
        self.pair(mouse)
        def works() -> None:
            self.connected(mouse)
            mouse.report(0, bytes((0, 7, 0, 0)))
            self.assertEqual([e[2] for e in self.listener.events()], [7])
        works()
        for _ in range(3):
            mouse.leave(0x08)
            self.until(lambda: not self.user.device("Mouse")["flags"] & B["CONNECTED"], "не заметили разрыв")
            self.assertEqual(self.listener.devices(), [])
            mouse.move()                                                                # адрес новый: узнать можно только по ключу
            mouse.call()
            works()
        pairs = [entry for entry in mouse.log if entry[0] == "ключ"]
        self.air.reset()                                                                # адаптер сбился: драйвер включает его заново
        self.air.post(self.air.watcher, 1, 1)
        self.until(lambda: self.user.state()[0] != B["READY"], "не заметили сбой")
        self.air.post(self.air.watcher, 1, 2)
        self.until(lambda: self.user.state()[0] == B["READY"], "не включился заново", step=100)
        mouse.move()
        mouse.call()
        works()
        self.input.stop(restart=True)
        self.parts[self.parts.index(self.input)] = self.input = Module("input")
        self.listener = Listener()
        self.until(lambda: self.listener.devices(), "input не узнала о мыши")
        works()
        self.service.stop(restart=True)
        mouse.leave()
        self.parts[-1] = self.service = Module("bluetooth")
        self.user = User()
        self.ready()
        mouse.call()
        works()
        self.assertEqual([entry for entry in mouse.log if entry[0] == "ключ"], pairs)   # заново не сопрягались
        self.assertEqual(len([entry for entry in mouse.log if entry[0] == "запись" and len(entry[2]) == 2]) % 6, 0)   # «присылай» пишется при каждой связи

    def test_pace(self) -> None:
        """Мышь сама выбирает темп разговора. Но обрывом считается только долгое молчание: пока контроллер зовёт наушники, ему не до мыши."""
        mouse = HidLe("Mouse", 0x3C2, PLAIN_MOUSE, (0,))
        self.pair(mouse)
        self.connected(mouse)
        dialled = [data for code, data in self.air.commands if code == 0x200D][-1]
        self.assertEqual(struct.unpack_from("<HHHH", data := dialled, len(data) - 12), (6, 12, 0, 600))
        paces = lambda: [entry[1] for entry in mouse.log if entry[0] == "темп"]           # noqa: E731
        for wish, given in (((6, 9, 44, 216), (6, 9, 44, 600)), ((12, 24, 4, 900), (12, 24, 4, 900))):
            for how in ("host", "controller"):
                count = len(paces())
                if how == "host":                                                        # просит словами или через контроллер
                    mouse.send(5, struct.pack("<BBH4H", 0x12, 7, 8, *wish))
                else:
                    self.air.event(0x3E, struct.pack("<BH4H", 6, mouse.handle, *wish))
                self.until(lambda: len(paces()) > count, "темп не сменили")            # noqa: B023
                self.assertEqual(paces()[-1], given)

    def test_forgotten_by_device(self) -> None:
        mouse = HidLe("Mouse", 0x3C2, PLAIN_MOUSE, (0,))
        self.pair(mouse)
        mouse.leave()
        mouse.keys_gone = True
        mouse.stays = True
        mouse.call()
        self.until(lambda: self.user.device("Mouse")["why"] == B["WHY_FORGOTTEN"], "причины нет", step=20)
        self.assertFalse(self.listener.devices())
        tries = lambda: sum(code == 0x200D for code, _ in self.air.commands)            # noqa: E731
        self.assertLess(tries(), 5)
        mouse.call()
        self.pair(mouse)                                                                # сопрячь заново: место то же
        self.assertEqual(len(self.user.devices()), 1)
        mouse.report(0, bytes((0, 7, 0, 0)))
        self.assertTrue(self.listener.events())

    def test_stranger_with_known_address(self) -> None:
        """Самозванец с адресом нашей клавиатуры, но без ключа: его нажатия никуда не уйдут."""
        keys = HidLe("Keys", 0x3C1, KEYBOARD, (1,), 1)
        self.pair(keys)
        keys.leave()
        keys.near = False
        fake = HidLe("Keys", 0x3C1, KEYBOARD, (1,), 1)
        fake.address, fake.stays = keys.address, True
        connected = fake.connected
        def shout() -> None:
            connected()
            self.type(fake, "rm")
            tries.append(1)
        tries = []
        fake.connected = shout
        self.air.add(fake)
        self.until(lambda: tries, "не соединились", step=20)
        self.until(lambda: self.user.device("Keys")["why"] == B["WHY_FORGOTTEN"], "не поняли, что ключа нет", step=20)
        self.type(fake, "rm")
        self.assertEqual(self.listener.events(1, 0.5), [])

    def test_two_mice_and_forgetting(self) -> None:
        one, two = HidLe("One", 0x3C2, PLAIN_MOUSE, (0,)), HidLe("Two", 0x3C2, MOUSE, (3,), new=False)
        self.pair(one)
        self.pair(two)
        one.report(0, bytes((0, 1, 0, 0)))
        two.report(3, bytes((1, 2, 0, 0, 0, 0)))
        events = self.listener.events(2)
        self.assertEqual({(e[2], e[3]) for e in events}, {(1, 0), (2, 1 << 16)})
        self.assertNotEqual(events[0][1], events[1][1])
        two.leave()                                                                     # кнопка была нажата: отпустить
        self.assertEqual([e[3] for e in self.listener.events()], [0])
        self.user.ask("FORGET", data=two.peer)
        two.call()
        self.user.ask("SWITCH", 1)
        advance(5000)
        self.assertIsNone(self.until(lambda: self.user.state() == (B["READY"], 0, 1)) and two.handle)
        self.assertEqual([d["name"] for d in self.user.devices()], ["One"])
        self.assertEqual([key for key in self.settings.values if key.startswith("bluetooth.2")], [])
        with self.assertRaises(OsError):
            self.user.ask("FORGET", data=two.peer)

    def test_sixteen_devices(self) -> None:
        for number in range(1, 17):
            self.settings.values |= {f"bluetooth.{number}.device": (f"1 C6:55:44:33:22:{number + 100:02X} 2".encode(), 0), f"bluetooth.{number}.name": (b"M%d" % number, 0),
                                     f"bluetooth.{number}.key": (b"11" * 43, 1)}
        self.settings.values["bluetooth.9.device"] = b"nonsense", 0
        self.service.stop(restart=True)
        self.parts[-1] = self.service = Module("bluetooth")
        self.user = User()
        self.ready()
        self.assertEqual(len(self.user.devices()), 15)                                  # непонятая запись остальным не мешает
        self.pair(HidLe("Last", 0x3C2, PLAIN_MOUSE, (0,)))
        self.assertIn(b"Last", self.settings.values["bluetooth.9.name"])
        self.pair(HidLe("Extra", 0x3C2, PLAIN_MOUSE, (0,)), why="FULL")

    def test_switch(self) -> None:
        mouse = HidLe("Mouse", 0x3C2, PLAIN_MOUSE, (0,))
        self.pair(mouse)
        self.user.ask("SWITCH", 0)
        self.until(lambda: self.user.state() == (B["OFF"], 0, 0) and not self.air.on, "не выключился")
        self.assertEqual((self.settings.text("bluetooth.on"), self.listener.devices()), ("0", []))
        for name, data in (("SEARCH", b""), ("PAIR", mouse.peer), ("OPEN", mouse.peer)):
            with self.assertRaises(OsError) as error:
                self.user.ask(name, 5, data=data)
            self.assertEqual(error.exception.status, E["STOPPED"])
        self.settings.put("bluetooth.on", "1")                                          # и просто настройкой
        self.ready()
        mouse.call()
        self.connected(mouse)

    def test_no_adapter(self) -> None:
        self.air.trouble = "broken"
        self.user.ask("SWITCH", 0)
        self.until(lambda: self.user.state()[0] == B["OFF"], "не выключился")
        self.user.ask("SWITCH", 1)
        self.until(lambda: self.user.state()[0] == B["BROKEN"], "не поняли, что сломан")
        powers = self.air.powers
        advance(500)
        self.until(lambda: self.air.powers >= powers + 2, "не пробует ещё", step=200)
        self.air.trouble = None
        self.until(lambda: self.user.state()[0] == B["READY"], "не заработал", step=200)

    def test_little_room(self) -> None:
        """У контроллера одно место для пакета, и освобождает он его не сразу."""
        self.air.rooms, self.air.lazy = (1, 1), True
        self.user.ask("SWITCH", 0)
        self.until(lambda: self.user.state()[0] == B["OFF"], "не выключился")
        self.user.ask("SWITCH", 1)
        keys = self.keyboard()
        self.pair(keys)
        self.type(keys, "abc")
        self.assertEqual(len(self.listener.keys(6)), 6)

    def test_hostile_talk(self) -> None:
        """Сопряжённое устройство сошло с ума и шлёт что попало: служба жива, остальные работают."""
        import random
        chance = random.Random(4)
        good, bad = HidLe("Good", 0x3C2, PLAIN_MOUSE, (0,)), HidLe("Bad", 0x3C1, KEYBOARD, (1,), 1)
        self.pair(good)
        self.pair(bad)
        for turn in range(400):
            bad.send(chance.choice((0, 1, 4, 4, 5, 6, 6, 0x40, 0xFFFF)), chance.randbytes(chance.choice((0, 1, 2, 3, 5, 23, 65, 300))), chance.choice((1, 27, 251)))
            with self.air.lock:                                                         # и сам контроллер: обрывки событий
                if turn % 4 == 0:
                    body = chance.randbytes(chance.choice((0, 1, 5, 12)))
                    self.air.put(bytes((4, chance.choice((0x07, 0x13, 0x16, 0x17, 0x18, 0x22, 0x2F, 0x31, 0x33, 0x3E, 0xFF)), len(body))) + body)
            if bad.handle is None:
                bad.call()
                self.until(lambda: bad.handle is not None, "не вернулось", step=1000, timeout=5)
        self.connected(good)
        self.listener.events(1000, 0.3)
        good.report(0, bytes((0, 9, 0, 0)))
        self.assertIn(9, [e[2] for e in self.listener.events(20, 1)])

    def test_strange_descriptions(self) -> None:
        """Описание кнопок с ошибками: сопряжение либо выходит, либо нет, но служба жива и лишнего не нажимает."""
        import random
        chance = random.Random(5)
        self.ready()
        for turn in range(12):
            source = bytearray(chance.choice((KEYBOARD + MEDIA, MOUSE, GAMEPAD)))
            for _ in range(chance.randrange(1, 12)):
                source[chance.randrange(len(source))] = chance.randrange(256)
            device = HidLe(f"S{turn}", 0, bytes(source) if turn else b"", (0, 1, 2, 3))
            self.air.add(device)
            self.user.ask("PAIR", data=device.peer)
            if self.user.event(B["PAIRED"], 30)[1] == 0:
                for number in (0, 1, 2, 3):
                    for size in (0, 1, 8, 20):
                        device.report(number, chance.randbytes(size))
                self.user.ask("FORGET", data=device.peer)
            device.near = False
        self.listener.events(10000, 0.5)
        self.assertEqual(self.listener.devices(), [])
        self.assertEqual(self.user.state(), (B["READY"], 0, 0))


class ClassicTest(BluetoothTest):
    def test_mouse(self) -> None:
        """Мышь без кнопок для сверки: сопрягается сама, потом сама и приходит."""
        mouse = ClassicHid("Old Mouse", 0x80, PLAIN_MOUSE)
        found = self.pair(mouse)
        self.assertEqual((found["kind"], found["flags"], found["name"]), (B["MOUSE"], B["KNOWN"] | B["CONNECTED"], "Old Mouse"))
        self.connected(mouse)
        self.until(lambda: mouse.channel(0x13), "канал не открыт")
        mouse.report(bytes((1, 3, 4, 0)))
        self.assertEqual([e[2:4] for e in self.listener.events()], [(3 | 4 << 16, 1 << 16)])
        self.assertEqual(self.air.page, 2)
        for _ in range(3):
            mouse.leave()
            self.until(lambda: not self.user.device("Old Mouse")["flags"] & B["CONNECTED"], "не заметили разрыв")
            mouse.come()
            self.connected(mouse)
            self.until(lambda: mouse.channel(0x13), "канал не открыт")
            mouse.report(bytes((0, 8, 0, 0)))
            self.until(lambda: 8 in [e[2] for e in self.listener.events(1, 0.2)], "мышь не двигается")
        self.assertNotIn("канал без шифрования", mouse.log)
        self.user.ask("FORGET", data=mouse.peer)
        self.until(lambda: self.air.page == 0 and mouse.handle is None, "не забыли")
        mouse.come()
        self.until(lambda: "не пустили" in mouse.log, "забытое устройство пустили")

    def test_keyboard_with_number(self) -> None:
        keys = ClassicHid("Classic Keys", 0x40, KEYBOARD + MEDIA, able=2)
        found = self.pair(keys, lambda kind, number: (self.assertEqual(kind, B["SHOW"]), keys.type(number)))
        self.assertEqual(found["flags"], B["KNOWN"] | B["CONNECTED"] | B["CHECKED"])
        self.until(lambda: keys.channel(0x13), "канал не открыт")
        keys.report(bytes((1, 0, 0, 11, 0, 0, 0, 0, 0)))
        keys.report(bytes((1, 0, 0, 0, 0, 0, 0, 0, 0)))
        keys.report(bytes((2, 0xE2, 0)))
        self.assertEqual(self.listener.keys(3), [(11, True, "h"), (11, False, "h"), (I["KEY_MUTE"], True, "")])
        keys.report(bytes((1, 0, 0, 57, 0, 0, 0, 0, 0)))
        lights = lambda: [data for psm, data in (e for e in keys.log if isinstance(e, tuple) and e[0] == 0x13)]   # noqa: E731
        self.until(lambda: b"\xA2\1\2" in lights(), "Caps Lock не зажёгся")

    def test_wrong_number(self) -> None:
        keys = ClassicHid("Classic Keys", 0x40, KEYBOARD, able=2)
        self.pair(keys, lambda kind, number: keys.type((number + 1) % 1000000), "CODE")
        self.assertEqual(self.user.devices(), [])

    def test_before_2007(self) -> None:
        """Старый способ: общее число. У мыши — 0000."""
        mouse, keys = ClassicHid("Mouse 2005", 0x80, PLAIN_MOUSE, old=True), ClassicHid("Keys 2005", 0x40, KEYBOARD, old=True)
        self.pair(mouse)
        self.ready()
        self.air.add(keys)
        self.user.ask("SEARCH", 5)
        self.until(lambda: self.user.device("Keys 2005"), "не нашли")
        self.pair(keys, lambda kind, number: (self.assertEqual(kind, B["SHOW"]), self.until(lambda: keys.pin), keys.type(number)))
        self.assertEqual(len(self.user.devices()), 2)

    def test_two_screens(self) -> None:
        """Устройство с экраном: сверить число на обоих."""
        device = ClassicHid("Remote", 0x40, KEYBOARD, able=1)
        def compare(kind: int, number: int) -> None:
            self.assertEqual((kind, number), (B["CONFIRM"], device.number))
            self.user.ask("ANSWER", 1)
        self.assertTrue(self.pair(device, compare)["flags"] & B["CHECKED"])
        self.pair(device, lambda *_: self.user.ask("ANSWER", 0), "PERSON")

    def test_search(self) -> None:
        """Поиск: и Classic, и LE; имя, которого в ответе нет, спросить отдельно."""
        self.air.add(ClassicHid("Quiet", 0x40, KEYBOARD, tell_name=False))
        self.air.add(ClassicHid("Loud", 0x80, PLAIN_MOUSE))
        self.air.add(HidLe("Low", 0x3C1, KEYBOARD))
        self.air.add(LeDevice("Heat", 0x300))
        self.ready()
        self.assertEqual(self.user.devices(), [])
        self.user.ask("SEARCH", 10)
        self.until(lambda: len([d for d in self.user.devices() if d["name"]]) == 3, "нашлись не все")
        self.assertEqual(self.user.state()[1], B["SEARCHING"])
        self.air.inquiring = False
        self.air.event(0x01, b"\0")
        self.until(lambda: self.user.device("Quiet"), "имя не спросили")
        found = {d["name"]: (d["kind"], d["signal"], d["flags"]) for d in self.user.devices()}
        self.assertEqual(found, {"Quiet": (B["KEYBOARD"], -40, 0), "Loud": (B["MOUSE"], -40, 0), "Low": (B["KEYBOARD"], -50, 0), "Heat": (B["SENSOR"], -50, 0)})
        self.assertEqual([d["signal"] for d in self.user.devices()], [-40, -40, -50, -50])
        while self.user.receive(self.user.news, 0):
            pass
        advance(10_000)
        self.until(lambda: self.user.state()[1] == 0 and not self.air.scanning, "поиск не кончился")
        self.assertEqual(self.user.event(B["CHANGED"])[2], 0)
        self.assertEqual(len(self.user.devices()), 4)

    def test_pair_while_asking_name(self) -> None:
        """Поиск кончился, а контроллер ещё зовёт далёкое устройство, чтобы спросить имя. Сопряжению это не помеха."""
        far, mouse = self.air.add(ClassicHid("Far", 0x40, KEYBOARD, tell_name=False)), self.air.add(ClassicHid("Mouse", 0x80, PLAIN_MOUSE))
        far.listening = False
        self.ready()
        self.user.ask("SEARCH", 10)
        self.until(lambda: self.user.device("Mouse"), "мышь не нашлась")
        self.air.inquiring = False
        self.air.event(0x01, b"\0")
        self.until(lambda: self.air.naming, "имя не спросили")
        self.pair(mouse)
        self.assertIsNone(self.air.naming)

    def test_silent_neighbour(self) -> None:
        """Одно устройство на вопрос об имени не ответило — остальных всё равно спросили."""
        far = self.air.add(ClassicHid("Far", 0x40, KEYBOARD, tell_name=False))
        others = [self.air.add(ClassicHid(f"Quiet {i}", 0x40, KEYBOARD, tell_name=False)) for i in range(3)]
        far.listening = False
        self.ready()
        self.user.ask("SEARCH", 30)
        self.until(lambda: len(self.user.devices()) == 4, "нашлись не все")
        self.air.inquiring = False
        self.air.event(0x01, b"\0")
        self.until(lambda: self.air.naming, "имя не спросили")
        self.air.nameless()
        self.until(lambda: all(self.user.device(one.name) for one in others), "чьё-то имя потерялось")

    def test_search_after_long_sleep(self) -> None:
        """Служба минуту спала: поиск всё равно длится столько, сколько просили."""
        self.air.add(HidLe("Low", 0x3C1, KEYBOARD))
        self.ready()
        advance(60_000)
        self.user.ask("SEARCH", 10)
        self.until(lambda: self.user.device("Low"), "не нашли", timeout=3)
        self.assertEqual(self.user.state()[1], B["SEARCHING"])

    def test_search_is_stopped(self) -> None:
        self.ready()
        self.user.ask("SEARCH", 60)
        self.until(lambda: self.air.inquiring and self.air.scanning, "не ищет")
        self.user.ask("SEARCH", 0)
        self.until(lambda: not self.air.inquiring and not self.air.scanning, "ищет дальше")
        with self.assertRaises(OsError):
            self.user.ask("SEARCH", 61)

    def test_impostor(self) -> None:
        """Чужой с адресом нашей клавиатуры ключа не знает: ни каналов, ни нажатий."""
        keys = ClassicHid("Keys", 0x40, KEYBOARD, able=2)
        self.pair(keys, lambda kind, number: keys.type(number))
        self.until(lambda: keys.channel(0x13), "канал не открыт")
        keys.leave()
        self.until(lambda: not self.listener.devices(), "не заметили разрыв")
        keys.unencrypted = True
        keys.come()
        self.until(lambda: keys.log and keys.handle is None, "не прогнали", step=100)
        self.assertEqual((self.listener.devices(), self.user.device("Keys")["why"] != 0), ([], True))

    def test_uninvited(self) -> None:
        """Никто не просил сопрягаться: незнакомому — отказ."""
        self.ready()
        stranger = self.air.add(ClassicHid("Stranger", 0x40, KEYBOARD))
        stranger.come()
        self.until(lambda: "не пустили" in stranger.log, "пустили")

    def test_not_a_keyboard(self) -> None:
        """Наушники: сопрягаются, но службе input показывать нечего."""
        phones = ClassicHid("Phones", 0x18, b"")
        phones.hid, phones.look = False, 0x18
        found = self.pair(phones)
        self.assertEqual((found["name"], found["flags"] & B["KNOWN"], self.listener.devices()), ("Phones", B["KNOWN"], []))
        self.until(lambda: phones.handle is None, "связь без дела")
        self.user.ask("FORGET", data=phones.peer)
        self.assertEqual(self.air.twice, 0)                                             # разорвать связь просят один раз

    def test_silent_channel(self) -> None:
        """Соединилась, но дальше молчит: не ждать вечно."""
        mouse = ClassicHid("Mouse", 0x80, PLAIN_MOUSE)
        mouse.signal_in = lambda *_: None
        self.ready()
        self.air.add(mouse)
        self.user.ask("PAIR", data=mouse.peer)
        self.until(lambda: self.user.state()[1] == 0, "сопряжение не кончается", step=1000)


if __name__ == "__main__":
    unittest.main()
