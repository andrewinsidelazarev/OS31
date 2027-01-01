"""Стол с «Музыкой»: настоящие shell, screen, files, formats, library, clipboard и сама программа; звук записывается вместо ЦАПа."""
import io
import math
import random
import struct
import sys
import time
from array import array

from test_shell import Desk                                                             # он же находит остальные папки проверок
from disks import RealDisks
import formatbench
import host
from fakes import Audio, Cards
from host import ABI
from PIL import Image


def cover(color: tuple, size: int = 300) -> bytes:
    out = io.BytesIO()
    Image.new("RGB", (size, size), color).save(out, "JPEG", quality=95)
    return out.getvalue()


def song(seconds: float = 1, tone: int = 440, rate: int = 8000, wild: bool = False, **tags) -> bytes:
    """WAV: один канал, 16 разрядов, ровный тон; подписи — в LIST INFO. wild — шум, который то громче, то тише: столбики спектра ходят."""
    pairs = {"title": b"INAM", "artist": b"IART", "album": b"IPRD", "year": b"ICRD"}
    words = b"".join(pairs[name] + struct.pack("<I", len(text.encode()) + 1) + text.encode() + bytes(1 + (len(text.encode()) + 1) % 2) for name, text in tags.items())
    period = array("h", (int(12000 * math.sin(2 * math.pi * tone * at / rate)) for at in range(rate)))
    if wild:
        dice = random.Random(7)
        loud = [dice.choice((300, 2000, 9000, 24000)) for _ in range(20)]
        period = array("h", (dice.randint(-loud[at * 20 // rate], loud[at * 20 // rate]) for at in range(rate)))
    sound = (period.tobytes() * (int(seconds) + 1))[:int(seconds * rate) * 2]
    body = b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16) + (b"LIST" + struct.pack("<I", 4 + len(words)) + b"INFO" + words if words else b"") + b"data" + struct.pack("<I", len(sound)) + sound
    return b"RIFF" + struct.pack("<I", len(body)) + body


SEA = (30, 120, 170)
TREE = {
    "Волны": {
        "01 Берег.wav": song(20, 330, title="Берег на двоих", artist="Нора Лето", album="Небо из бумаги", year="2025"),
        "02 Море.wav": song(225, 440, title="Море после шести", artist="Тихая орбита", album="На краю волны", year="2026"),
        "03 Маяк.wav": song(30, 550, title="Улица маяков", artist="Обратный ветер"),
        "10 station.wav": song(12, 660),
        "cover.jpg": cover(SEA),
        "Письмо.txt": b"text",
    },
    "Порт": {"Медный спутник.wav": song(15, 220, title="Медный спутник", artist="Порт 47", album="Сигналы", year="1998"), "Битая.wav": b"RIFF\x10\0\0\0WAVEfmt "},
}


class MusicDesk(Desk):
    def __init__(self, tree: dict | None = None, speed: float = 1, cards: int | None = None, formats: tuple = (), modules: tuple = (), **how) -> None:
        """cards — звуковые карты Evo играют эту музыку: EVO_CARD_...; formats — модули форматов сверх обычных; modules — службы."""
        self.audio = Audio(speed)
        self.music = None
        self.cards = Cards(cards, speed) if cards is not None else None
        super().__init__(disks={"evo": tree or TREE}, real=RealDisks, pictures=("jpeg", "png", "wav", "mp3", "aac", "ay", "saa", "tracker", "midi", "plain", *formats), extra=("clipboard", "library", *modules),
                         more=(self.audio, *([self.cards] if self.cards else [])), **how)
        self.evo = self.parts[1]
        self.see("Карта Evo")
        self.program = host.Client("program", host.PROGRAM, "programs files")
        self.shell = self.program.open("shell")

    def begin(self) -> None:
        self.music = host.Module("music", folder=host.OS_ROOT / "apps" / "music", place=("/sys/SYSTEM31/APPS/Music.app", "", "/sys/data/Music"))
        time.sleep(0.5)                                                                 # программа успевает сказать оболочке, что играет файлы

    def leave(self) -> None:
        """Закрыть программу, как человек, и дождаться, пока она всё запишет."""
        self.see("Все клавиши")
        self.keyboard.press("f4", ABI["INPUT_ALT"])
        self.see(hidden=["Все клавиши"])
        time.sleep(0.5)
        faults = self.music.faults()
        self.music.stop()
        self.music = None
        assert faults == 0, host.journal()

    def show(self, path: str) -> None:
        """Как Enter или двойной щелчок по файлу: открыть его просит оболочку."""
        self.program.call(self.shell, ABI["SHELL_OPEN"], data=path.encode())

    def stop(self) -> None:
        faults = self.music.faults() if self.music else 0
        if self.music:
            self.music.stop()
        self.program.stop()
        super().stop()
        assert faults == 0, host.journal()
