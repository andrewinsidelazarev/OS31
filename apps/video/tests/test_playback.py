"""Проверка внешнего видеоплеера на стенде Windows."""
from pathlib import Path
import sys
import unittest

APP = Path(__file__).resolve().parents[1]
OS = APP.parents[1] / "os"
sys.path.insert(0, str(OS / "tests/shell"))
import test_video_player as bench
from test_shell import Desk
from disks import RealDisks
import host
import movies
import rust_abi


def card_module():
    """Временная копия Cargo с теми же путями к SDK и кодекам, что у app.ps1."""
    place = Path("apps/videocard")
    inputs = [APP / "Cargo.toml", APP / "module.txt", *sorted(APP.glob("src/*.rs")), *sorted(APP.glob("words/*.txt"))]
    sources = {place / p.relative_to(APP): p.read_bytes() for p in inputs}
    for folder in ("sdk/rust", "formats/common", "formats/mp3/src", "formats/mjpeg/src", "formats/v31/src"):
        for p in sorted((OS / folder).rglob("*")):
            if p.suffix in (".rs", ".toml", ".txt") and "target" not in p.parts:
                sources[p.relative_to(OS)] = p.read_bytes()
    depth = Path("apps/music/src/depth.rs")
    sources[depth] = (OS / depth).read_bytes()
    sources[Path("sdk/rust/src/abi.rs")] = rust_abi.translate(OS / "abi").encode()
    return host.cargo_dll("videocard", place, sources, [host.build_host()])


class CardPlayback(unittest.TestCase):
    def start(self, movie=""):
        # У нового рабочего стола должны быть свои службы и порты.
        host.forget()
        self.audio = bench.VideoAudio()
        self.audio.speed = 0.1
        tree = {"A sample.v31": movies.stream(), "Second.tgv": movies.tgv(80, audio=False)}
        d = Desk(disks={"evo": tree}, real=RealDisks, pictures=("v31", "tgv"), extra=("library",), more=(self.audio,))
        self.addCleanup(d.stop)
        d.see("Карта Evo")
        player = host.Module("videocard", dll=card_module(), folder=APP, arguments=movie)
        self.addCleanup(player.stop)
        self.addCleanup(lambda: self.assertEqual(player.faults(), 0, host.journal()))
        return d

    def test_from_start_menu(self):
        d = self.start()
        d.see("Нажмите Enter")
        d.keyboard.press("\r")
        d.see("Библиотека видео", "A sample.v31", "Second.tgv", timeout=12)
        d.keyboard.press("\r")
        d.see("A sample.v31", "Пауза", hidden=["Библиотека видео"])

    def test_from_console(self):
        d = self.start("/evo/A sample.v31")
        d.see("A sample.v31", "Пауза")
        d.keyboard.press(" ")
        d.see("Продолжить")
        d.keyboard.press("f11")
        d.see("Esc")
        d.keyboard.press("\r")
        d.see("Текущая папка", "Second.tgv")


if __name__ == "__main__":
    unittest.main(verbosity=2)
