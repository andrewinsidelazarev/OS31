"""Консоль для того, кто видит её впервые: справка, F1, Tab, опечатки, город вместо пояса."""
import unittest

from test_console import PROMPT, ConsoleTest


class FriendlyTest(ConsoleTest):
    modules = ("clock", "console")

    def press(self, keys: str) -> str:
        """Набрать без Enter; что напечатано до следующего приглашения."""
        self.serial.type(keys)
        return self.serial.wait(PROMPT)

    def tab(self, typed: str, shown: str) -> None:
        """Набрать typed, Tab — в строке стало shown. Строку потом забыть."""
        self.serial.type(typed + "\t")
        self.serial.wait(shown)
        self.assertEqual(self.press("\x03"), "^C\n", typed)

    def test_help_is_one_page(self) -> None:
        lines = self.run_command("help").splitlines()
        self.assertLessEqual(len(lines), 25)                                            # окно при 90 %: 27 строк, из них две — команда и приглашение
        self.assertLessEqual(max(map(len, lines)), 80)
        self.assertEqual(self.run_command("?").splitlines(), lines)
        for line in lines[:-2]:                                                         # о каждой есть и подробно, и первая строка та же
            word = line.split()[0]
            about = self.run_command("help " + word).splitlines()
            self.assertEqual(about[0].split(), line.split())
            self.assertTrue(all(a.split()[0] == word and len(a) <= 110 for a in about), about)

    def test_help_key(self) -> None:
        for key in ("\x1b[11~", "\x1bOP"):
            shown = self.press("wifi jo" + key)
            self.assertIn("wifi join ", shown)
            self.assertNotIn("bluetooth", shown)
            self.serial.wait("wifi jo")                                                 # набранное на месте
            self.press("\x03")
        self.assertIn("bluetooth", self.press("\x1b[11~"))

    def test_tab(self) -> None:
        self.tab("wi", "wifi ")
        self.tab("WIFI J", "WIFI Join")
        self.tab("mem", "memory")
        self.tab("set sc", "set screen.")
        self.tab("time z", "time zone ")
        self.tab("time zone ro", "time zone rome")
        self.tab("time zone los\t", "time zone los Angeles")
        shown = self.press("wifi \t")
        self.assertEqual(shown.split("\n")[1], "wifi join   wifi scan   wifi forget   wifi off   wifi on")
        self.press("\x03")
        shown = self.press("s\t")
        self.assertEqual(shown.split("\n")[1], "stop   sound   share   settings   set")
        self.press("\x03")
        for typed in ("zzz", "find ", "run ", "sound volume ", "stop ", "set net.name "):  # дальше — своё: молчит
            self.serial.type(typed + "\t")
            self.assertEqual(self.press("\x03"), typed + "^C\n")
        self.assertIn("memory", self.press("\t"))                                       # ещё ничего не набрано — показать всё

    def test_typos(self) -> None:
        for typed, meant in {"wfii": "wifi", "hlep": None, "bluetoth": "bluetooth", "udpate": "update", "Setings net.": "settings", "tme": "time"}.items():
            shown = self.run_command(typed)
            if meant:
                self.assertIn(f"Did you mean: {meant}?", shown, typed)
        self.assertEqual(self.run_command("abracadabra"), 'There is no command "abracadabra". All commands: help\n')
        self.assertIn("Programs:", self.run_command("MEMORY"))

    def test_city(self) -> None:
        self.settings.put("clock.zone", None)
        self.assertIn("Your city is not chosen", self.run_command("time"))
        shown = self.run_command("time zone")
        self.assertTrue({"Rome", "Los Angeles", "Minsk"} <= {line[i:i + 15].strip() for line in shown.splitlines() for i in range(0, 75, 15)}, shown)
        self.assertLessEqual(len(shown.splitlines()), 14)
        self.assertIn('There is no "Atlantis" in the list', self.run_command("time zone Atlantis"))
        self.assertIn("Usage: time", self.run_command("time travel"))
        self.assertNotIn("not chosen", self.run_command("time zone los angeles"))
        self.assertEqual(self.settings.text("clock.zone"), "Los Angeles")


del ConsoleTest                                                                         # чужие проверки второй раз не нужны

if __name__ == "__main__":
    unittest.main()
