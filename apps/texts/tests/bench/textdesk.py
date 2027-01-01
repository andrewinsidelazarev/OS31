"""Стол с «Текстами»: настоящие службы ОС screen, files, shell и сама программа; диски — в памяти ПК."""
import shutil
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OS = ROOT.parents[1] / "os"
sys.path[:0] = [str(OS / "tests" / name) for name in ("shell", "host", "screen", "terminal")]
import host                                                                             # noqa: E402
from disks import RealDisks                                                             # noqa: E402
from test_shell import Desk                                                             # noqa: E402

# host.Module копирует всю папку модуля. Не передаём ему сборки, тесты и кэш Cargo.
_project = tempfile.TemporaryDirectory()
TEXTS = Path(_project.name) / "texts"
TEXTS.mkdir()
for name in ("module.txt", "Cargo.toml", "fonts.txt"):
    shutil.copyfile(ROOT / name, TEXTS / name)
for name in ("src", "words", "engine"):
    shutil.copytree(ROOT / name, TEXTS / name, ignore=shutil.ignore_patterns("target", "Cargo.lock"))
FONTS = Path(r"C:\Windows\Fonts")
FACES = [f"Liberation{name}.ttf" for name in ("Serif-Regular", "Serif-Bold", "Serif-Italic", "Serif-BoldItalic", "Sans-Regular", "Sans-Bold", "Mono-Regular")]


class TextDesk(Desk):
    def __init__(self, tree: dict | None = None, path: str = "", fonts: bool = True, flags: int | None = None, own: dict | None = None, extra: dict | None = None, pictures: tuple = (),
                 weather=None, audio=None, **settings) -> None:
        """tree — что лежит на карте Evo, path — какой файл открыть, own — свои службы вместо обычных (сеть), extra — ещё файлы в SYSTEM31/FONTS,
        pictures — какие картинки умеет система: png, jpeg, weather и audio — службы погоды и звука."""
        disk = dict(tree or {})
        if fonts:
            disk["SYSTEM31"] = {"FONTS": {face: (FONTS / face).read_bytes() for face in FACES} | (extra or {})}
        super().__init__(settings=settings, own=own, pictures=pictures, disks={"evo": disk}, more=tuple(one for one in (weather, audio) if one), real=lambda **trees: RealDisks(flags, **trees))
        if weather:
            weather.settings = self.settings
        self.texts, self.language = None, settings.get("shell_language", "ru")
        self.path = path

    def begin(self) -> None:
        self.see({"en": "Evo card", "it": "Scheda Evo"}.get(self.language, "Карта Evo"))
        self.clipboard = host.Module("clipboard")                                       # буфер обмена — отдельная служба ОС
        self.texts = host.Module("texts", folder=TEXTS, arguments=self.path)

    def stop(self) -> None:
        faults = self.texts.faults() if self.texts else 0
        if self.texts:
            self.texts.stop()
            self.clipboard.stop()
        super().stop()
        assert faults == 0, host.journal()

    # ---- Что видно ----

    def sheet(self) -> dict:
        """Точки окна программы: её поверхность — единственная величиной во весь экран, кроме самих кадров."""
        with self.tang.lock:
            frame = self.tang.flipped
            found = [s for s in self.tang.surfaces.values() if s.form == 0 and s is not frame and (s.width, s.height) == tuple(self.hand.limit)]
            return dict(found[-1].points) if found else {}
