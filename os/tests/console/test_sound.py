"""Команда sound: консоль и настоящая служба audio, а ЦАП — из стенда tests/audio."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "audio")]

from bench import AudioTest, Headphones, Module, Player, begin, fit, side, tone          # noqa: E402
from fakes import Serial                                                                # noqa: E402

PROMPT = "os31> "


class ConsoleSoundTest(AudioTest):
    def setUp(self) -> None:
        super().setUp()
        self.serial = self.add(Serial())
        self.add(Module("console"))
        self.serial.wait(PROMPT)

    def run_command(self, line: str) -> str:
        self.serial.type(line + "\r")
        self.serial.wait(line + "\n")
        return self.serial.wait(PROMPT)

    def test_show_and_change(self) -> None:
        self.assertEqual(self.run_command("sound"), "  1  DAC                          volume 100\n")
        phones = Headphones(name="Наушники")
        self.assertEqual(self.run_command("sound"), "  1  DAC                          volume 100\n  2  Наушники                     volume 50, sound goes here\n")
        for line in ("sound volume 30", "sound mute", "sound use 1", "sound volume 70", "sound volume player 40"):
            self.assertEqual(self.run_command(line), "")
        player = Player(title="Песня", ms=500)
        for _ in range(4):
            player.write(tone(48000, 0.1, 440))
        self.wait(lambda: self.person.streams()[0]["state"] == 1, "играет")
        self.assertRegex(self.run_command("sound"), r"^  1  DAC {26}volume 70, sound goes here, playing at 48000 Hz(, gaps: \d+)?\n  2  Наушники {21}volume 30, muted\nplayer       plays, 48000 Hz, volume 40: Песня\n$")
        self.run_command("sound use auto")
        self.run_command("sound unmute")
        self.assertRegex(self.run_command("sound"), r"  2  Наушники {21}volume 30, sound goes here, playing at 48000 Hz(, gaps: \d+)?\n")
        phones.stop()
        self.assertIn("No such output", self.run_command("sound use 2"))
        for line in ("sound volume", "sound volume 101", "sound volume x", "sound what", "sound use"):
            self.assertIn("Usage: ", self.run_command(line))

    def test_beep(self) -> None:
        self.assertEqual(self.run_command("sound test"), "Left…\nRight…\n")
        sound = self.dac.sound()
        at = begin(sound)
        for number, start in ((0, 0), (1, 24000)):
            piece = sound[at + start + 2000:at + start + 20000]
            loud, rest = fit(side(piece, number), 48000, 440)
            self.assertAlmostEqual(loud, 6000 / 32768, delta=0.002)
            self.assertLess(rest, -60)
            self.assertEqual({frame[1 - number] for frame in piece}, {0})


class NoDacSoundTest(ConsoleSoundTest):
    with_dac = False
    test_show_and_change = test_beep = None

    def test_nothing(self) -> None:
        self.assertIn("nothing to play sound", self.run_command("sound"))
        self.assertIn("not found", self.run_command("sound volume 10").lower())


if __name__ == "__main__":
    unittest.main()
