"""Выходы, громкость человека и её память."""
import struct
import time
import unittest

from bench import A, ABI, AudioTest, Client, E, Headphones, P, Person, Player, Service, advance, begin, fit, host, side, tone


def player_outputs(player: Player) -> list[dict]:
    """Какие есть выходы, может узнать любая программа, без прав."""
    return Person.outputs(player)


class OutputTest(AudioTest):
    def test_headphones(self) -> None:
        """Наушники включились — звук переходит на них; выключились — обратно, и программа об этом узнаёт."""
        player = Player(events=True, ms=1000)
        for _ in range(3):
            player.write(tone(48000, 0.3, 500))
        self.wait(lambda: self.dac.frames, "играет ЦАП")
        phones = Headphones(rate=44100)
        self.assertEqual(phones.event("EV_START"), (phones.number, 44100, 0, 0))
        got = player.receive(player.news, 1000)[0]
        self.assertEqual((got.code, *got.arg[:2]), (A["EV_MOVED"], player.number, 0))
        self.wait(lambda: self.dac.starts == [48000, 0], "ЦАП замолчал")
        self.assertEqual(phones.volume, 50)
        self.person.ask("VOLUME", 0, 100)
        loud, rest = fit(side(phones.gather(8820))[2000:8000], 44100, 500)
        self.assertAlmostEqual(loud, 0.5, delta=0.001)
        self.assertLess(rest, -75)
        self.assertEqual([(o["name"], o["current"], o["rate"], o["volume"]) for o in self.person.outputs()], [("DAC", False, 0, 100), ("Наушники", True, 44100, 100)])
        phones.stop()
        got = player.receive(player.news, 1000)[0]
        self.assertEqual((got.code, *got.arg[:2]), (A["EV_MOVED"], player.number, 1))
        self.wait(lambda: self.dac.starts == [48000, 0, 48000], "снова ЦАП")

    def test_choice(self) -> None:
        """Выбор человека важнее последнего появившегося и помнится."""
        one, two = Headphones("bt-1", "Первые"), Headphones("bt-2", "Вторые")
        current = lambda: next(o["name"] for o in self.person.outputs() if o["current"])  # noqa: E731
        self.assertEqual(current(), "Вторые")
        self.person.ask("CHOOSE", one.number)
        self.assertEqual(current(), "Первые")
        three = Headphones("bt-3", "Третьи")
        self.assertEqual(current(), "Первые")
        one.stop()
        self.wait(lambda: current() == "Третьи", "запасной")
        again = Headphones("bt-1", "Первые")
        self.assertEqual(current(), "Первые")
        advance(2500)
        self.person.ask("OUTPUTS", room=1000)
        self.wait(lambda: self.settings.text("audio.output") == "bt-1", "выбор записан")
        self.person.ask("CHOOSE", 0)
        self.assertEqual(current(), "Первые")                                           # он и есть последний
        self.refused("NOT_FOUND", self.person.ask, "CHOOSE", 99)
        three.call(three.link, A["DETACH"], three.number)
        self.refused("NOT_FOUND", three.call, three.link, A["DETACH"], three.number)
        self.refused("NOT_FOUND", three.call, three.link, A["DETACH"], again.number)     # чужой
        self.refused("NOT_FOUND", two.call, two.link, A["TURNED"], again.number, 10)
        self.refused("NOT_FOUND", two.call, two.link, A["PULL"], again.number, room=80)

    def test_own_output(self) -> None:
        """Программа отправила свой поток на другой выход: играют оба сразу, каждый — только своё; громкость у каждого своя."""
        phones = Headphones(rate=44100)
        system, player = Player("game", ms=1000), Player(events=True, ms=1000)
        dac = next(o["number"] for o in player_outputs(player) if o["name"] == "DAC")
        self.assertEqual(system.ask("DIRECT", system.number, dac)[0][0], 0)              # звуки системы — в ЦАП, а музыка — куда всё: в наушники
        self.refused("NOT_FOUND", player.ask, "DIRECT", system.number, dac)              # чужой поток
        self.refused("NOT_FOUND", player.ask, "DIRECT", player.number, 99)
        for _ in range(3):
            system.write(tone(48000, 0.3, 500))
            player.write(tone(48000, 0.3, 800))
        self.assertEqual(phones.event("EV_START")[1], 44100)
        self.wait(lambda: len(self.dac.frames) > 160000, "играет ЦАП")
        self.assertEqual(self.dac.starts, [48000])
        self.assertLess(fit(side(self.dac.sound())[4000:16000], 48000, 500)[1], -75)       # в ЦАП — один тон, второго не слышно
        self.person.ask("VOLUME", phones.number, 100)
        self.assertLess(fit(side(phones.gather(8820))[2000:8000], 44100, 800)[1], -75)
        self.assertEqual([(o["name"], o["current"], o["rate"]) for o in self.person.outputs()], [("DAC", False, 48000), ("Наушники", True, 44100)])

    def test_own_output_returns(self) -> None:
        """Наушники, на которые программа отправила музыку, выключились: она идёт со всеми. Включились — возвращается на них сама."""
        phones, player = Headphones("bt-7", rate=48000), Player(events=True, ms=1000)
        self.person.ask("CHOOSE", next(o["number"] for o in self.person.outputs() if o["name"] == "DAC"))
        self.assertEqual(player.receive(player.news, 1000)[0].arg[1], 0)                  # весь звук ушёл в ЦАП, и она с ним
        player.ask("DIRECT", player.number, phones.number)
        self.assertEqual(player.receive(player.news, 1000)[0].arg[1], 0)
        for _ in range(3):
            player.write(tone(48000, 0.3, 500))
        phones.event("EV_START")
        self.assertFalse(self.dac.starts)
        phones.stop()
        self.assertEqual(player.receive(player.news, 1000)[0].arg[1], 1)                  # прежний выход пропал: проигрывателю сделать паузу
        self.wait(lambda: self.dac.starts == [48000], "звук со всеми")
        again = Headphones("bt-7", rate=48000)
        again.event("EV_START")
        self.assertEqual(player.receive(player.news, 1000)[0].arg[1], 0)
        self.wait(lambda: self.dac.starts == [48000, 0], "ЦАП свободен")

    def test_volume_of_what_is_heard(self) -> None:
        """Весь звук ОС идёт в ЦАП, а музыку проигрыватель отправил в наушники: ручка громкости и её клавиши — о наушниках."""
        phones = Headphones("bt-7", rate=48000)
        dac = next(o["number"] for o in self.person.outputs() if o["name"] == "DAC")
        self.person.ask("CHOOSE", dac)

        def heard(*wanted: int) -> None:
            """Чья сейчас ручка громкости, и какая громкость у ЦАПа и у наушников."""
            self.assertEqual([o["number"] for o in self.person.outputs() if o["heard"]], [wanted[0]])
            self.assertEqual({o["number"]: o["volume"] for o in self.person.outputs()}, {dac: wanted[1], phones.number: wanted[2]})
        heard(dac, 100, 50)                                                             # тихо: туда, куда идёт весь звук
        player = Player(events=True, ms=1000)
        heard(dac, 100, 50)
        player.ask("DIRECT", player.number, phones.number)
        self.person.ask("VOLUME", 0, 30)
        heard(phones.number, 100, 30)
        game = Player("game", ms=1000)                                                  # звуки игры — в ЦАПе, но слушают музыку
        self.person.ask("VOLUME", 0, 35)
        heard(phones.number, 100, 35)
        player.ask("PAUSE", player.number, 1)                                           # музыка стоит, звучит одна игра
        self.person.ask("VOLUME", 0, 80)
        heard(dac, 80, 35)
        game.stop()
        self.wait(lambda: len(self.person.streams()) == 1, "игра ушла")
        heard(phones.number, 80, 35)                                                    # на паузе — где музыка зазвучит снова
        self.person.ask("VOLUME", 0, A["SAME"], 1)
        self.assertEqual({o["name"]: o["muted"] for o in self.person.outputs()}, {"DAC": False, "Наушники": True})
        self.person.ask("VOLUME", dac, 90)                                              # номер назван — он и меняется
        heard(phones.number, 90, 35)
        player.stop()
        self.wait(lambda: not self.person.streams(), "проигрыватель ушёл")
        heard(dac, 90, 35)

    def test_stuck(self) -> None:
        """Выход не забирает звук: он не должен остановить программы."""
        phones = Headphones()
        player = Player(ms=100)
        player.write(tone(48000, 0.1, 500))
        phones.event("EV_START")
        self.assertFalse(self.dac.starts)
        time.sleep(0.2)                                                                 # служба посчитала, сколько ей спать, и уснула
        advance(6500)
        self.wait(lambda: self.dac.starts, "звук ушёл в ЦАП")
        # Ожил — получает звук обратно.
        phones.pull(480)
        self.wait(lambda: any(o["current"] and o["number"] == phones.number for o in self.person.outputs()), "снова наушники")

    def test_idle_output(self) -> None:
        phones = Headphones()
        self.refused("STOPPED", phones.pull, 480)
        self.refused("BAD_VALUE", phones.pull, 0)
        self.refused("TOO_BIG", phones.pull, A["PULL_LIMIT"] // 8 + 1)
        news = phones.port()
        for id in (b"", b"\0x", b"A\0x", b"a.b\0x", b"a" * 41 + b"\0x", b"noname"):
            self.refused("BAD_VALUE", phones.call, phones.link, A["ATTACH"], A["HEADPHONES"], P["RATE_48000"], data=id, give=news)
        self.refused("BAD_VALUE", phones.call, phones.link, A["ATTACH"], 9, P["RATE_48000"], data=b"a\0a", give=news)
        self.refused("BAD_VALUE", phones.call, phones.link, A["ATTACH"], 2, 0, data=b"a\0a", give=news)
        self.refused("BAD_VALUE", phones.call, phones.link, A["ATTACH"], 2, 4, data=b"a\0a")
        for i in range(6):
            phones.call(phones.link, A["ATTACH"], 2, 4, data=f"x{i}\0x".encode(), give=news)
        self.refused("FULL", phones.call, phones.link, A["ATTACH"], 2, 4, data=b"a\0a", give=news)

    def test_own_volume(self) -> None:
        """Наушники сами меняют громкость: служба отсчётов не трогает, а число держит общим."""
        phones = Headphones(own_volume=True)
        self.assertEqual(phones.event("EV_VOLUME")[:2], (phones.number, 50))
        self.person.ask("VOLUME", 0, 70)
        self.assertEqual(phones.event("EV_VOLUME")[:2], (phones.number, 70))
        self.person.ask("VOLUME", 0, A["SAME"], 1)
        self.assertEqual(phones.event("EV_VOLUME")[:2], (phones.number, 0))
        phones.call(phones.link, A["TURNED"], phones.number, 30)
        shown = next(o for o in self.person.outputs() if o["current"])
        self.assertEqual((shown["volume"], shown["muted"]), (30, False))
        self.refused("BAD_VALUE", phones.call, phones.link, A["TURNED"], phones.number, 101)
        player = Player(ms=100)
        player.write(struct.pack("<2h", 1000, -1000) * 4800)
        phones.event("EV_START")
        self.assertIn((1000 << 16, -1000 << 16), phones.gather(960))

    def test_dac_fails(self) -> None:
        """ЦАП отказал: программы идут дальше, просто без звука."""
        self.dac.fault = E["IO"]
        player = Player(ms=100)
        start = time.perf_counter()
        player.play(tone(48000, 0.4, 500))
        player.drain()
        spent = time.perf_counter() - start                                             # не разом и не застряв: песня в 0,4 с так и идёт 0,4 с и запас
        self.assertTrue(0.35 < spent < 0.9, spent)                                      # верхняя граница с запасом на занятый ПК: обычно 0,47
        self.assertEqual(self.person.outputs(), [])

    def test_watchers(self) -> None:
        self.person.ask("WATCH", give=self.person.news)
        self.person.ask("VOLUME", 0, 10)
        self.assertEqual(self.person.receive(self.person.news, 1000)[0].code, A["EV_CHANGED"])
        for _ in range(3):
            self.person.ask("WATCH", give=self.person.news)
        self.refused("FULL", self.person.ask, "WATCH", give=self.person.news)
        self.refused("BAD_VALUE", self.person.ask, "WATCH")


class NoDacTest(AudioTest):
    with_dac = False

    def test_silence(self) -> None:
        """На плате нет ЦАП: программа играет в тишину с той же скоростью."""
        player = Player(ms=100)
        start = time.perf_counter()
        player.play(tone(48000, 0.5, 500))
        player.drain()
        spent = time.perf_counter() - start
        self.assertTrue(0.4 < spent < 0.8, spent)                                       # на занятом компьютере чуть дольше; без тактов вышло бы сразу
        self.assertEqual(self.person.outputs(), [])
        self.refused("NOT_FOUND", self.person.ask, "VOLUME", 0, 50)
        phones = Headphones()
        player.write(tone(48000, 0.1, 500))
        self.assertEqual(phones.event("EV_START")[1], 48000)


class MemoryTest(AudioTest):
    settings_at_start = {"audio_volume_dac": "40", "audio_program_player": "50", "audio_volume_bad": "900"}

    def test_remembered(self) -> None:
        self.assertEqual(self.person.outputs()[0]["volume"], 40)
        player = Player("PLAYER", kind="F32")
        self.assertEqual((self.person.streams()[0]["name"], self.person.streams()[0]["program"]), ("player", 50))
        player.play(tone(48000, 0.3, 500, 0.9, "F32"))
        player.drain()
        sound = side(self.dac.sound())
        at = next(i for i, v in enumerate(sound) if v)
        self.assertAlmostEqual(fit(sound[at + 1000:at + 10000], 48000, 500)[0], 0.9 * 0.4 ** 3 * 0.5 ** 3, delta=0.0002)
        # Крутят громкость — на диск уходит только то, на чём остановились.
        for volume in range(41, 61):
            self.person.ask("VOLUME", 0, volume)
        self.person.ask("PROGRAM", 100, data=b"player")
        self.assertEqual(self.settings.log, [])
        advance(2500)
        self.person.ask("OUTPUTS", room=1000)
        self.wait(lambda: len(self.settings.log) == 2, "записано")
        self.assertEqual((self.settings.text("audio.volume.dac"), self.settings.text("audio.program.player")), ("60", None))
        for name in (b"", b"a b", b"a" * 40, "ы".encode()):
            self.refused("BAD_VALUE", self.person.ask, "PROGRAM", 10, data=name)
        self.refused("BAD_VALUE", self.person.ask, "PROGRAM", 101, data=b"x")
        self.refused("BAD_VALUE", self.person.ask, "VOLUME", 0, 101)


class KeysTest(AudioTest):
    """Клавиши громкости на клавиатуре."""

    def setUp(self) -> None:
        super().setUp()
        self.ports = []
        self.keyboard = self.add(Service("input", "input", self.answer))

    def answer(self, request, data):
        if request.code == ABI["INPUT_LISTEN"]:
            self.ports.append(request.passed)
        return 0, (), b""

    def test_keys(self) -> None:
        self.person.outputs()                                                           # служба input появилась позже: любое событие — и её найдут
        self.wait(lambda: self.person.outputs() and self.ports, "слушает клавиши")

        def press(name: str, flags: str = "PRESSED") -> dict:
            self.keyboard.post(self.ports[-1], ABI["INPUT_EV_KEY"], 1, ABI["INPUT_KEY_" + name] | ABI["INPUT_" + flags], 0, 0)
            time.sleep(0.03)
            return self.person.outputs()[0]
        self.assertEqual(press("QUIETER")["volume"], 95)
        self.assertEqual(press("QUIETER")["volume"], 90)
        self.assertTrue(press("MUTE")["muted"])
        self.assertFalse(press("MUTE")["muted"])
        self.assertTrue(press("MUTE")["muted"])
        shown = press("LOUDER")
        self.assertEqual((shown["volume"], shown["muted"]), (95, False))                # прибавили — значит, хотят слышать
        self.assertEqual([press("LOUDER")["volume"] for _ in range(3)][-1], 100)
        self.assertEqual(press("A")["volume"], 100)


if __name__ == "__main__":
    unittest.main()
