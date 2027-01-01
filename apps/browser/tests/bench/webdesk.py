"""Стол с браузером: настоящие службы ОС screen, files, shell и сама программа, а интернет — сайты в коробке (tools/webcache.py).

Посредник должен уже работать: порт 8737 — защищённые соединения, 8738 — обычные.
"""
import os
import sys
import time
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
os.environ.setdefault("OS_BENCH_DIR", str(ROOT / "target/host"))
OS = ROOT.parents[1] / "os"
sys.path[:0] = [str(OS / "tests" / name) for name in ("shell", "host", "screen", "terminal", "formats")]
import host                                                                             # noqa: E402
import winnet                                                                           # noqa: E402
from disks import RealDisks                                                             # noqa: E402
from plain import plain                                                                 # noqa: E402
from test_shell import Desk                                                             # noqa: E402

# test_shell добавляет свои каталоги в начало пути. В os/tests/shell тоже есть test_memory.py.
sys.path.insert(0, str(Path(__file__).resolve().parent))
BROWSER = plain()
PROXY_PORT = int(os.environ.get("TSAFARI_TEST_PORT", "8737"))
FONTS = Path(r"C:\Windows\Fonts")
FACES = [f"Liberation{family}-{kind}.ttf" for family in ("Sans", "Serif", "Mono") for kind in ("Regular", "Bold", "Italic", "BoldItalic")]


class Everywhere(dict):
    """Любое имя сервера ведёт к посреднику. Те, что записаны отдельно, — куда записаны: на другой порт или «FORBIDDEN»."""

    def __init__(self, port: int, **own) -> None:
        super().__init__(own)
        self.port = port

    def __contains__(self, name) -> bool:
        return not str(name).endswith(".absent")

    def get(self, name, other=None):
        return dict.get(self, name, self.port)


class WebDesk(Desk):
    def __init__(self, address: str = "", tree: dict | None = None, own: dict | None = None, data: dict | None = None, fonts: bool = True, flags: int | None = None, **settings) -> None:
        disk = dict(tree or {})
        if fonts:
            disk["SYSTEM31"] = {**disk.get("SYSTEM31", {}), "FONTS": {face: (FONTS / face).read_bytes() for face in FACES}}
        # Новый рабочий стол получает свои порты. Службы предыдущего теста уже остановлены.
        host.forget()
        self.web, self.tls = winnet.Net(), winnet.Tls()
        self.web.names, self.tls.names = Everywhere(PROXY_PORT + 1, **(own or {})), Everywhere(PROXY_PORT, **(own or {}))
        super().__init__(settings=settings, own={"net": self.web}, more=(self.tls,), pictures=("png", "jpeg", "webp"), disks={"evo": disk}, real=lambda **trees: RealDisks(flags, **trees))
        for name, text in (data or {}).items():                                         # своё у программы осталось с прошлых запусков
            for folder in ("/sys/data", "/sys/data/TSafari"):
                self.disks.app.path("FOLDER", folder)
            self.disks.app.put(f"/sys/data/TSafari/{name}", text)
        self.address, self.browser, self.language = address, None, settings.get("shell_language", "ru")

    def begin(self) -> None:
        self.see({"en": "Evo card", "it": "Scheda Evo"}.get(self.language, "Карта Evo"))
        self.clipboard = host.Module("clipboard")
        self.open()

    def open(self) -> None:
        # Стенд запускает всё как службы, а браузер — программа: у неё другие права и другая доля памяти.
        with mock.patch.object(host, "SERVICE", host.PROGRAM):
            self.browser = host.Module("browser", folder=BROWSER, place=("/sys/SYSTEM31/APPS/TSafari.app", "", "/sys/data/TSafari"), arguments=self.address)

    def stop(self) -> None:
        faults = self.browser.faults() if self.browser else 0
        if self.browser:
            self.browser.stop()
            self.clipboard.stop()
        super().stop()
        assert faults == 0, host.journal()

    def shot(self, folder: Path, name: str) -> None:
        from quick import shot
        folder.mkdir(parents=True, exist_ok=True)
        self.tang.settle()
        shot(self.tang, folder / f"{name}.png")

    def look(self) -> int:
        """Число, которое меняется вместе с картинкой: у Tang на стенде запомнена каждая сороковая точка."""
        with self.tang.lock:
            return hash(tuple(tuple(s.points.items()) for s in self.tang.surfaces.values()))

    def quiet(self, still: float = 1.0, timeout: float = 60) -> float:
        """Дождаться, пока экран перестанет меняться. Ответ — сколько это заняло."""
        start = last = time.monotonic()
        seen = None
        while time.monotonic() - last < still:
            now = getattr(self.tang, "count", None) or sum(len(s.points) for s in self.tang.surfaces.values())
            if now != seen:
                seen, last = now, time.monotonic()
            assert time.monotonic() - start < timeout, "экран всё меняется"
            time.sleep(0.05)
        return last - start
