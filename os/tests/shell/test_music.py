"""«Музыка»: настоящие shell, screen, files, formats, library, clipboard и сама программа; звук записывается вместо ЦАПа.

На плате «Музыка» — приложение на диске ОС, и запускает его оболочка. Здесь её код запущен заранее: она говорит оболочке «я играю
файлы», и дальше всё идёт как на плате, когда программа уже работает, — файл приходит ей событием.
"""
import array
import json
import math
import random
import struct
import sys
import re
import threading
import time
import unittest
import zlib
from pathlib import Path
from urllib.parse import quote

from musicdesk import SEA, TREE, MusicDesk, cover, song
from ffmpeg import ffmpeg
import host
from host import ABI, Module
from stations import Station
from winnet import Net, Tls
sys.path += [str(Path(__file__).resolve().parents[1] / name) for name in ("music", "archives")]
import aytunes                                                                          # noqa: E402
import miditunes                                                                        # noqa: E402
import moontunes                                                                        # noqa: E402
import saatunes                                                                         # noqa: E402
import tunes                                                                            # noqa: E402
from packs import zipped                                                                # noqa: E402

CTRL = ABI["INPUT_CTRL"]
AY, TURBO, FM, SAA, GS, MIDI, OPL4 = (ABI[f"EVO_CARD_{name}"] for name in ("AY", "TURBO", "FM", "SAA", "GS", "MIDI", "OPL4"))
# Короткие песни: очередь доходит до конца сама за секунды.
SHORT = {"Коротко": {"1.wav": song(1, 300, title="Первая"), "2.wav": song(1, 400, title="Вторая"), "3.wav": song(1, 500, title="Третья")}}
# Название на плитке «Сейчас играет»: в крупном шрифте «М» и «ш» такие широкие, что проверка принимает промежуток за пробел.
SEA_SONG = "оре после"
WAVES = ("Берег на двоих", "Море после шести", "Улица маяков", "10 station.wav")


def forged(data: bytes, want: int) -> bytes:
    """Те же байты, но с такой CRC-32: последние четыре подобраны."""
    table = [0] * 256
    for one in range(256):
        value = one
        for _ in range(8):
            value = value >> 1 ^ 0xEDB88320 if value & 1 else value >> 1
        table[one] = value
    after = want ^ 0xFFFFFFFF
    for _ in range(4):
        at = next(one for one in range(256) if table[one] >> 24 == after >> 24)
        after = (after ^ table[at]) << 8 & 0xFFFFFFFF | at
    whole = data[:-4] + (after ^ zlib.crc32(data[:-4]) ^ 0xFFFFFFFF).to_bytes(4, "little")
    assert zlib.crc32(whole) == want
    return whole


class MusicTest(unittest.TestCase):
    def start(self, tree: dict | None = None, speed: float = 1, begin: bool = True, **how) -> MusicDesk:
        self.d = MusicDesk(tree, speed, **how)
        self.addCleanup(self.d.stop)
        if begin:
            self.d.begin()
            self.d.see("Выберите песню", "Очередь · 0", "В очереди пока нет песен")
        return self.d

    def play(self, **how) -> MusicDesk:
        """Открыта вторая песня папки «Волны»."""
        d = self.start(**how)
        d.show("/evo/Волны/02 Море.wav")
        d.see("ИГРАЕТ", "Море после шести", "2 из 4", "3:45", *WAVES, timeout=20)         # подписи соседних песен читаются следом
        return d

    def wait(self, what, timeout: float = 8) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, (self.d.tang.lines(), self.d.audio.level, self.d.audio.direct))
            time.sleep(0.01)

    def order(self) -> list:
        """Песни очереди сверху вниз — как они стоят в списке справа."""
        self.d.tang.settle()
        rows = [(place[1], name) for name in WAVES for place in self.d.places(name) if place[0] > 820]
        return [WAVES.index(name) + 1 for _, name in sorted(rows)]

    def ordered(self, *wanted: int) -> None:
        self.wait(lambda: self.order() == list(wanted))

    def row(self, name: str) -> tuple:
        """Место строки списка с этим названием."""
        self.d.see(name)
        self.d.tang.settle()
        x, y = next(place for place in self.d.places(name) if place[0] > 820)
        return x + 4, y - 4

    def tone(self) -> int:
        """Какая нота звучит сейчас: по числу перемен знака в последней восьмой секунды."""
        rate, data = self.d.audio.heard()[-1]
        mono = self.d.audio.opened[-1][1] & ABI["AUDIO_MONO"]
        wave = array.array("h", data[:len(data) // 4 * 4])[::1 if mono else 2][-rate // 8:]
        turns = sum(1 for a, b in zip(wave, wave[1:]) if a < 0 <= b)
        return round(turns * rate / max(len(wave), 1))

    def test_reading_is_seen(self) -> None:
        """Большой файл с медленного диска: плашка «Читаю файл» сама служит полосой — её заливает слева направо, пока он читается."""
        rng = random.Random(5)
        d = self.start(tree={"Большая.xm": tunes.big_xm(bytes(rng.randrange(256) for _ in range(300_000)))})
        disk = d.disks.disks["evo"][0]
        disk.set(delay_ms=16)                                                           # медленнее, чем проверка успевает снимать экран даже на занятом ПК
        d.show("/evo/Большая.xm")
        d.see("Читаю файл…", timeout=20)
        points = lambda color: color >> 19 << 11 | (color >> 10 & 63) << 5 | color >> 3 & 31

        def filled() -> tuple:
            """Сколько точек окна цвета прочитанной и ещё не прочитанной части. Команды приходят частями, и снимок посреди перерисовки
            показал бы плашку недорисованной, поэтому годится только тот, до и после которого команд не было."""
            while "Читаю файл…" in d.tang.lines():                                      # заиграло — спектр рисуется без конца, тишины уже не будет
                before = len(d.tang.words)
                time.sleep(0.1)
                with d.tang.lock:
                    window = next(s for s in d.tang.surfaces.values() if (s.form, s.width, s.height) == (0, 1120, 600))
                    colors = list(window.points.values())
                time.sleep(0.03)
                if len(d.tang.words) == before: break
            else: return 0, 0
            return colors.count(points(0x645030)), colors.count(points(0x30291F))

        seen = []
        while "Читаю файл…" in d.tang.lines():
            seen.append(filled())
            time.sleep(0.05)
        while seen and not sum(seen[-1]): seen.pop()                                    # плашку уже сменил спектр
        done = [one for one, _ in seen]
        self.assertEqual(done, sorted(done))
        self.assertGreater(len(set(done)), 3, seen)
        self.assertEqual({one + rest for one, rest in seen if one + rest}, {max(done[-1] + seen[-1][1], 1)}, seen)   # плашка одна и та же, меняется только граница
        disk.set(delay_ms=0)
        d.see("ИГРАЕТ", timeout=20)

    def test_pause_while_opening(self) -> None:
        """Паузу нажали, пока файл ещё читается: он откроется и будет ждать, а не заиграет."""
        rng = random.Random(5)
        d = self.start(tree={"Большая.xm": tunes.big_xm(bytes(rng.randrange(256) for _ in range(300_000)))})
        disk = d.disks.disks["evo"][0]
        disk.set(delay_ms=8)
        d.show("/evo/Большая.xm")
        d.see("Читаю файл…", "Пауза", timeout=20)                                       # кнопка говорит то, что сделает
        d.keyboard.press(" ")
        d.see("ПАУЗА", "Играть", hidden=["Читаю файл…"])
        d.keyboard.press(" ")                                                           # передумали — снова читает
        d.see("Читаю файл…")
        d.keyboard.press(" ")
        d.see("ПАУЗА")
        disk.set(delay_ms=0)
        time.sleep(2)
        d.see("ПАУЗА", hidden=["ИГРАЕТ"])
        self.assertEqual(sum(len(sound) for _, sound in d.audio.heard()), 0)
        d.keyboard.press(" ")
        d.see("ИГРАЕТ")

    def test_late_list(self) -> None:
        """Открыли список, а пока он читался — песню: играть остаётся песня, поздний список её не перебивает."""
        d = self.start(tree={"a.wav": song(20, 440), "СПИСКИ": {"b.wav": song(20, 660), "b.m3u": b"b.wav\n" + b"#\n" * 40_000}})
        disk = d.disks.disks["evo"][0]
        disk.set(delay_ms=10)
        d.show("/evo/СПИСКИ/b.m3u")
        time.sleep(0.1)
        d.show("/evo/a.wav")
        time.sleep(0.3)
        disk.set(delay_ms=0)
        d.see("ИГРАЕТ", "1 из 1")
        time.sleep(1)
        d.see("ИГРАЕТ", "1 из 1")
        self.wait(lambda: abs(self.tone() - 440) <= 20)

    # ---- Очередь ----

    def test_folder_becomes_the_queue(self) -> None:
        d = self.play()
        d.see("Тихая орбита", "На краю волны", "2026", "WAV · 16 бит · 8 кГц · моно", "Спектр", "Очередь · 4", "0:20", "0:30", "0:12", "Нора Лето", hidden=["Письмо", "cover", "wav ·"])
        self.ordered(1, 2, 3, 4)                                                        # «10» — после «03»: числа в именах — это числа
        self.assertEqual(self.d.audio.opened[-1][0], 8000)                              # частота — самой песни, без пересчёта
        self.wait(lambda: abs(self.tone() - 440) <= 20)

    def test_lists_of_songs(self) -> None:
        """Файл-список открывает «Музыка», а не «Просмотр»: очередью становится то, что в нём записано, и в том же порядке."""
        lines = ["#EXTM3U", "#EXTINF:30,Обратный ветер - Улица маяков", r"..\Волны\03 Маяк.wav", "", "#EXTINF:20,Берег", r"D:\Волны\01 Берег.wav",
                 "/evo/Волны/02 Море.wav", "10%20station.wav", "rtsp://radio.example/live"]
        numbers = ["[playlist]", "NumberOfEntries=2", "File2=Волны/02 Море.wav", "Title2=Море", "File1=/Волны/01 Берег.wav", "Version=2"]
        d = self.start(TREE | {"Списки": {"вечер.m3u": "\r\n".join(lines).encode("cp1251"), "10 station.wav": song(12, 660), "пусто.m3u8": b"#EXTM3U\n"},
                               "утро.PLS": "\n".join(numbers).encode()})
        d.show("/evo/Списки/вечер.m3u")
        d.see("ИГРАЕТ", "Улица маяков", "1 из 4", *WAVES, timeout=20)
        self.ordered(3, 1, 2, 4)
        d.show("/evo/утро.PLS")
        d.see("ИГРАЕТ", "Берег на двоих", "1 из 2", "Море после шести", hidden=["Улица маяков"])
        self.ordered(1, 2)
        d.show("/evo/Списки/пусто.m3u8")
        d.see("В списке нет песен", hidden=["Море после шести"])

    def test_names_from_a_list(self) -> None:
        """Внутри файла названия нет, а в списке оно записано: песню зовут так, как в списке — и до того, как её сыграли, и после, и в следующий раз."""
        lines = ["#EXTM3U", "#EXTINF:12,Первая &amp; первая", "a.wav", "#EXTINF:12,Чужое имя", "/evo/Волны/03 Маяк.wav", "b.wav"]
        d = self.start(TREE | {"Списки": {"вечер.m3u": "\r\n".join(lines).encode("cp1251"), "a.wav": song(2, 660), "b.wav": song(2, 440)}})
        d.show("/evo/Списки/вечер.m3u")
        d.see("ИГРАЕТ", "Первая & первая", "1 из 3", "Улица маяков", "b.wav", hidden=["a.wav", "Чужое имя"], timeout=20)
        d.see("2 из 3", "Первая & первая", timeout=20)

    def test_station(self) -> None:
        """Станция из списка: вместо длины — «Эфир», вместо имени файла — то, что она о себе говорит."""
        # Ровный тон: заодно видно, что звучит именно она.
        tone = ffmpeg("-f", "lavfi", "-i", "sine=440:r=44100:d=20", "-ac", "1", "-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0", "-id3v2_version", "0", "-f", "mp3", "-")
        station = Station(tone, 128)
        self.addCleanup(station.stop)
        lines = ["#EXTM3U", "#EXTINF:-1,Морское радио", station.url(), "#EXTINF:-1,Пустая волна", station.url("/gone"), station.url("/third")]
        station.answers["/gone"] = 404, {}, b""
        d = self.start(TREE | {"радио.m3u": "\n".join(lines).encode()}, own={"net": Net()})
        self.addCleanup(d.net.stop)
        d.show("/evo/радио.m3u")
        d.see("ИГРАЕТ", SEA_SONG, "Тихая орбита", "Морское радио", "Пустая волна", f"127.0.0.1:{station.port}/third", "Эфир", "1 из 3", "128 кбит/с", timeout=20, hidden=["0:20"])
        station.title = ""
        d.see(hidden=[SEA_SONG])
        station.title = "Порт 47 - Улица маяков"
        d.see("Улица маяков", "Порт 47")
        d.keyboard.press(" ")
        d.see("ПАУЗА", "Морское радио", "Эфир")
        self.wait(lambda: not d.net.sockets)
        d.keyboard.press(" ")
        d.see("ИГРАЕТ", "Улица маяков")
        self.away(d)
        d.see("Играет")
        d.click("Играет")
        d.see("Улица маяков", "Порт 47", "Эфир")
        d.keyboard.press("esc")
        d.show("/evo/радио.m3u")
        self.wait(lambda: len(station.asked) == 3)
        d.see("ИГРАЕТ", "1 из 3")
        d.keyboard.press("pgdn")                                                        # второй станции нет — играет третья. Имени у неё в списке не было: назвалась сама
        d.see("ИГРАЕТ", "Радио «Берег»", "3 из 3", "Пустая волна", "По этому адресу ничего нет", timeout=12)

    def test_songs_by_links(self) -> None:
        """Список ссылок на файлы: это не станции. Песня скачивается, у неё есть длина, а «Эфир» не пишем нигде."""
        station = Station(bytes(4000), 128)
        self.addCleanup(station.stop)
        go = threading.Event()
        self.addCleanup(go.set)
        first, second = song(20, 440), song(30, 300, title="На краю волны", artist="Нора Лето")

        def slow(who) -> tuple:
            who.wfile.write(f"HTTP/1.1 200 OK\r\nContent-Length: {len(first)}\r\n\r\n".encode() + first[:len(first) // 2])
            go.wait(20)
            who.wfile.write(first[len(first) // 2:])
            raise OSError                                                               # всё уже сказано

        station.answers["/get/a.wav"] = slow
        lines = ["#EXTM3U", "#EXTINF:-1,Don&#039;t &amp; Do", station.url("/get/a.wav"), "#EXTINF:-1,Волна", station.file("/get/b.wav", second), "#EXTINF:-1,Пропала", station.url("/get/c.wav")]
        station.answers["/get/c.wav"] = 404, {}, b""
        d = self.start(TREE | {"ссылки.m3u": "\n".join(lines).encode()}, own={"net": Net()})
        self.addCleanup(d.net.stop)
        d.show("/evo/ссылки.m3u")
        d.see("СКАЧИВАЮ", "Скачиваю песню…", "Don't & Do", "1 из 3", hidden=["Эфир"])
        go.set()
        d.see("ИГРАЕТ", "Don't & Do", "0:20", hidden=["Эфир", "Скачиваю песню…"])
        self.wait(lambda: abs(self.tone() - 440) <= 20)
        d.keyboard.press("pgdn")
        d.see("ИГРАЕТ", "Нора Лето", "0:30", "2 из 3", hidden=["Эфир"])
        d.keyboard.press("pgdn")
        d.see("По этому адресу ничего нет", hidden=["Эфир"])
        # Третью пробовали скачать ещё наперёд, а когда дошла её очередь, спросили снова: вдруг появилась.
        self.assertEqual((station.asked[:2], set(station.asked[2:])), (["/get/a.wav", "/get/b.wav"], {"/get/c.wav"}))

    def test_network_is_closed_to_the_player(self) -> None:
        """Человек закрыл «Музыке» сеть. Плеер говорит об этом, а не «сервер не отвечает», и не пробует снова и снова."""
        net = Net()
        self.addCleanup(net.stop)
        net.names = {"music.example": "FORBIDDEN"}
        d = self.start(TREE | {"ссылки.m3u": b"#EXTM3U\nhttp://music.example/a.mp3\n"}, own={"net": net})
        d.show("/evo/ссылки.m3u")
        d.see("Плееру закрыт выход в сеть", hidden=["Сервер не отвечает", "Соединяюсь"])

    def far(self, tree: dict) -> MusicDesk:
        """«Музыка», у которой есть интернет: справочник обложек и картинки в нём — на этом же ПК."""
        self.far_net = Station(bytes(4000), 128)
        self.addCleanup(self.far_net.stop)
        names = {"api.deezer.com": self.far_net.port, "img.example": self.far_net.port}
        nets = {"net": Net(), "tls": Tls()}
        for net in nets.values():
            net.names = names
        d = self.start(tree, own=nets, settings={"screen_theme": "light"})
        self.addCleanup(lambda: [net.stop() for net in nets.values()])
        return d

    def known(self, question: str, *songs: tuple) -> None:
        """Справочник: на такой вопрос он отвечает этими записями — исполнитель и адрес обложки."""
        data = [{"id": 1, "title": "x", "artist": {"id": 2, "name": artist, "picture_big": "https://img.example/face.jpg"}, "album": {"id": 3, "title": "\"", "cover_big": url}} for artist, url in songs]
        self.far_net.answers[f"/search?limit=5&q={quote(question, safe='')}"] = 200, {"Content-Type": "application/json"}, json.dumps({"data": data, "total": len(data)}).encode()

    def cover_is(self, *wanted) -> None:
        """В окне — обложка такого цвета; без цвета — пластинка: диск на этом месте тёмный."""
        def right() -> bool:
            with self.d.tang.lock:
                c = next((s.points.get((100, 140), 0) for s in self.d.tang.surfaces.values() if (s.form, s.width, s.height) == (0, 1120, 600)), 0)
            seen = (c >> 11) * 8, (c >> 5 & 63) * 4, (c & 31) * 8
            return all(abs(one - two) < 14 for one, two in zip(seen, wanted)) if wanted else 0 < sum(seen) < 390
        self.wait(right, 12)

    def covers_of(self, kind: str, mime: str, *codec: str) -> None:
        """Обложка песни из эфира: сперва по адресу от станции, потом по исполнителю и названию. Чужая хуже, чем никакой."""
        red, green, blue = (200, 40, 40), (40, 170, 60), (40, 60, 200)
        station = Station(ffmpeg("-f", "lavfi", "-i", "sine=440:r=44100:d=20", "-ac", "2", *codec, "-b:a", "128k", "-"), 128, mime=mime)
        self.addCleanup(station.stop)
        station.title = "Тихая орбита - Море & после"
        d = self.far({"радио.m3u": f"#EXTM3U\n#EXTINF:-1,Морское радио\n{station.url()}\n".encode()})
        self.known("Тихая орбита Море & после", ("Чужие", "https://img.example/alien.jpg"), ("Тихая Орбита feat. Ёж", "https://img.example/red.jpg"))
        for name, color in (("alien", blue), ("red", red), ("green", green)):
            self.far_net.answers[f"/{name}.jpg"] = 200, {"Content-Type": "image/jpeg"}, cover(color)
        d.show("/evo/радио.m3u")
        d.see("ИГРАЕТ", kind.upper(), timeout=20)
        self.cover_is(*red)
        station.title, station.art = "Порт 47 - Маяк", "http://img.example/green.jpg"
        self.cover_is(*green)
        self.assertEqual(self.far_net.asked.count("/green.jpg"), 1)
        station.title, station.art = "Порт 47 - Без обложки", ""                # справочник ответил «ничего» — остаётся пластинка
        self.known("Порт 47 Без обложки")
        d.see("Без обложки")
        self.cover_is()
        station.title = "Тихая орбита - Море & после"
        self.cover_is(*red)
        self.away(d)                                                            # виджету на столе — та же обложка, и второй раз в сеть за ней не ходят
        asked = len(self.far_net.asked)
        d.see("Играет")
        time.sleep(0.5)
        self.assertEqual(len(self.far_net.asked), asked)

    def test_covers_of_a_station(self) -> None:
        self.covers_of("mp3", "audio/mpeg", "-c:a", "libmp3lame", "-write_xing", "0", "-id3v2_version", "0", "-f", "mp3")

    def test_covers_of_an_aac_station(self) -> None:
        self.covers_of("aac", "audio/aacp", "-c:a", "aac", "-f", "adts")

    def test_cover_by_the_file_name(self) -> None:
        """В файле нет ни обложки, ни подписей, но всё сказано в его имени. С припиской в скобках справочник такой записи не знает, без неё — знает."""
        d = self.far({"Песни": {"01 - Порт 47 - Медный_спутник (2009 Remaster).wav": song(20)}})
        self.known("Порт 47 Медный спутник (2009 Remaster)")
        self.known("Порт 47 Медный спутник", ("порт 47", "https://img.example/red.jpg"))
        self.far_net.answers["/red.jpg"] = 200, {"Content-Type": "image/jpeg"}, cover((200, 40, 40))
        d.show("/evo/Песни/01 - Порт 47 - Медный_спутник (2009 Remaster).wav")
        d.see("ИГРАЕТ")
        self.cover_is(200, 40, 40)

    def test_station_from_the_clipboard(self) -> None:
        """Адрес станции можно скопировать где угодно и вставить в очередь."""
        station = Station(bytes(4000), 128)
        self.addCleanup(station.stop)
        d = self.start(own={"net": Net()})
        self.addCleanup(d.net.stop)
        board = d.program.open("clipboard")
        d.program.call(board, ABI["CLIPBOARD_PUT"], ABI["CLIPBOARD_TEXT"], data=f"послушай: {station.url('/page')}\n".encode())
        station.answers["/page"] = 200, {"Content-Type": "text/html"}, b"<html>"
        d.keyboard.press("v", CTRL)
        d.see("Очередь · 1", f"127.0.0.1:{station.port}/page", "Эфир")
        d.keyboard.press(" ")
        d.see("Такой формат ОС не знает")

    def test_songs_follow_each_other(self) -> None:
        d = self.start({"Коротко": SHORT["Коротко"] | {"1.wav": song(4, 300, title="Первая")}})  # первая длиннее: пока она звучит, находятся остальные
        d.show("/evo/Коротко/1.wav")
        d.see("Первая", "1 из 3")
        d.see("2 из 3")
        d.see("3 из 3")
        d.see("ПЕСНЯ ЗАКОНЧИЛАСЬ")
        self.assertEqual([len(sound) for _, sound in d.audio.heard()], [6 * 8000 * 2])   # всё до последнего отсчёта, одним потоком — без пауз
        d.keyboard.press(" ")                                                       # очередь кончилась — снова с начала
        d.see("ИГРАЕТ", "1 из 3")

    def test_repeat(self) -> None:
        d = self.start({"Коротко": {f"{n}.wav": song(3, 300, title=f"Песня {n}") for n in (1, 2, 3)}})
        d.show("/evo/Коротко/3.wav")
        d.see("3 из 3")
        d.keyboard.press("r")                                                           # повторять весь список
        d.see("1 из 3")
        d.keyboard.press("r")                                                           # повторять одну песню
        time.sleep(4)                                                                   # она длиннее одного круга
        d.see("ИГРАЕТ", "1 из 3")
        self.wait(lambda: d.settings.text("music.repeat") == "one")
        d.keyboard.press("r")
        d.see("2 из 3")
        self.wait(lambda: d.settings.text("music.repeat") == "no")

    def test_shuffle(self) -> None:
        d = self.play()
        d.keyboard.press("s")
        self.wait(lambda: d.settings.text("music.shuffle") == "yes")
        seen = {2}
        for _ in range(3):                                                              # вперемешку — но каждая по разу
            d.keyboard.press("pgdn")
            self.wait(lambda: any(f"{n} из 4" in line for line in d.tang.lines() for n in {1, 2, 3, 4} - seen))
            seen |= {n for n in range(1, 5) if any(f"{n} из 4" in line for line in d.tang.lines())}
        self.assertEqual(seen, {1, 2, 3, 4})
        self.ordered(1, 2, 3, 4)                                                        # сам список на месте

    def test_rows_by_the_mouse(self) -> None:
        d = self.play()
        x, y = self.row("Улица маяков")
        d.hand.click(x, y)                                                              # щелчок только выбирает
        d.see("2 из 4")
        d.hand.click(x, y)
        d.hand.click(x, y)                                                              # а двойной — играет
        d.see("3 из 4", "Обратный ветер")
        self.wait(lambda: abs(self.tone() - 550) <= 20)
        d.hand.drag(*self.row("Берег на двоих"), *[a + b for a, b in zip(self.row("10 station.wav"), (0, 30))])
        self.ordered(2, 3, 4, 1)
        d.see("2 из 4", "ИГРАЕТ")                                                       # играющую не тронули: сменился только её номер
        d.keyboard.press("delete")                                                      # выбрана та, которую тащили
        self.ordered(2, 3, 4)
        d.see("Очередь · 3", "2 из 3")
        d.click("Очистить")
        d.see("Очередь · 0", "В очереди пока нет песен", "Улица маяков", "ИГРАЕТ")       # музыка от этого не замолкает

    def test_rows_by_the_keyboard(self) -> None:
        d = self.play()
        d.keyboard.press("\t")                                                          # библиотека…
        d.see("Название, исполнитель, альбом")
        d.keyboard.press("\t")                                                          # …и снова очередь: выбрана играющая
        d.see("Перемешать")
        d.keyboard.press("down")
        d.keyboard.press("down", CTRL)
        self.ordered(1, 2, 4, 3)
        d.keyboard.press("up", CTRL)
        d.keyboard.press("up", CTRL)
        self.ordered(1, 3, 2, 4)
        d.keyboard.press("\r")
        d.see("2 из 4", "Обратный ветер")
        d.keyboard.press("delete")                                                      # убрали играющую: она доиграет
        d.see("Очередь · 3", "ИГРАЕТ")
        d.keyboard.press("pgdn")
        d.see("Море после шести", "ИГРАЕТ")

    def test_mix(self) -> None:
        d = self.play()
        self.ordered(1, 2, 3, 4)
        for _ in range(12):
            d.click("Перемешать")
            time.sleep(0.05)
            if self.order() != [1, 2, 3, 4]:
                break
        self.assertNotEqual(self.order(), [1, 2, 3, 4])
        self.assertEqual(sorted(self.order()), [1, 2, 3, 4])
        d.see("ИГРАЕТ", "Тихая орбита")

    def test_second_file_in_the_same_window(self) -> None:
        d = self.play()
        d.show("/evo/Порт/Медный спутник.wav")
        d.see("Медный спутник", "Сигналы", "1998", "Очередь · 2", "2 из 2", hidden=["Море после шести"])
        self.assertEqual(d.programs.started, [])                                        # второй раз программу не запускали

    # ---- Звук ----

    def test_keys(self) -> None:
        d = self.play()
        d.keyboard.press(" ")
        d.see("ПАУЗА")
        self.assertTrue(all(stream["paused"] for stream in d.audio.streams.values()))
        for _ in range(3):
            d.keyboard.press("right")
        d.see("0:3")                                                                    # три раза по десять секунд
        d.keyboard.press(" ")
        d.see("ИГРАЕТ")
        for _ in range(3):
            d.keyboard.press("down")
        d.see("85 %")
        self.wait(lambda: d.audio.level == 85)
        d.keyboard.press("m")
        self.wait(lambda: d.audio.level == 0)
        d.see("85 %")                                                                   # громкость помним
        d.keyboard.press("m")
        self.wait(lambda: d.audio.level == 85)
        self.wait(lambda: d.settings.text("music.volume") == "85")
        d.keyboard.press("pgup")
        d.see("1 из 4", "Нора Лето")
        d.keyboard.press("l")
        d.see("ИГРАЕТ", "Tab Очередь", hidden=["Перемешать", "Очередь ·"])                # список скрыт, и Tab откроет очередь
        self.wait(lambda: d.settings.text("music.list") == "no")

    def test_music_keys_from_anywhere(self) -> None:
        d = self.play()
        client = d.program
        client.call(client.open("screen"), ABI["SCREEN_OPEN"], 300, 200, data="Письмо".encode())
        d.see("Письмо")                                                                 # впереди чужое окно
        far = lambda key: d.keyboard.tell(ABI["INPUT_EV_KEY"], 1, ABI[key] | ABI["INPUT_PRESSED"], 0, 0)  # noqa: E731
        far("INPUT_KEY_PLAY")
        d.see("ПАУЗА")
        far("INPUT_KEY_PLAY")
        d.see("ИГРАЕТ")
        far("INPUT_KEY_NEXT")
        d.see("3 из 4")
        far("INPUT_KEY_PREVIOUS")
        d.see("2 из 4")
        far("INPUT_KEY_STOP")
        d.see("ПАУЗА", "0:00")

    def test_rails_by_the_mouse(self) -> None:
        d = self.play()
        y = next(y for x, y in d.places("3:45") if x < 820)                             # длина песни под обложкой, а не в списке
        d.hand.click(440, y + 22)                                                       # полоса времени: щелчок в середину
        d.see("1:5")
        d.hand.press()
        d.hand.to(300, y + 22)
        d.see("1:0")                                                                    # пока тащим, показывает, куда попадём
        d.hand.release()
        d.see("ИГРАЕТ", "1:0")
        volume = d.tang.where("100 %")
        d.hand.click(volume[0] - 90, volume[1] - 5)
        self.wait(lambda: 20 < d.audio.level < 80)

    def steady(self, theme: str) -> None:
        """Полоска времени стоит на экране всё время, пока едет ручка, и ручка идёт только вперёд — даже если служба звука
        отвечает неровно, как наушники. Раньше фон под полоской уходил на экран отдельно, и на каждом шаге она гасла на кадр."""
        d = self.start(settings={"screen_theme": theme})
        d.audio.shake = 0.03
        d.show("/evo/Волны/10 station.wav")
        d.see("ИГРАЕТ", "0:12")
        log, old = [], d.tang.execute

        def execute(q: list) -> int:
            first, size = q[:6], old(q)
            if size > 0 and first[0] >> 24 in (0x12, 0x20, 0x43):
                kind, shape = first[0] >> 24, d.tang.target
                if kind == 0x43:                                                # фигура: углы — в 1/256 точки
                    place = [struct.unpack("<i", struct.pack("<I", word))[0] / 256 for word in first[1:5]]
                elif kind == 0x12:                                              # точки фона
                    (x, y), (w, h) = struct.unpack("<hh", struct.pack("<I", first[1])), (first[2] & 0xFFFF, first[2] >> 16)
                    place = [x, y, x + w, y + h]
                else:
                    place = []
                if kind == 0x20 or (shape.form, shape.width, shape.height) == (0, 1120, 600):
                    log.append((kind, place))
            return size

        with d.tang.lock:
            d.tang.execute = execute
        time.sleep(4)
        with d.tang.lock:
            d.tang.execute = old
        # Ручка — круг 18 или 20 точек, и у края ещё по полточки на сглаживание; у громкости такой же, но ниже.
        knobs = [place for kind, place in log if kind == 0x43 and any(abs(place[2] - place[0] - side) < 0.6 and abs(place[3] - place[1] - side) < 0.6 for side in (19, 21))]
        middle = min((place[1] + place[3]) / 2 for place in knobs)
        steps = [(place[0] + place[2]) / 2 for place in knobs if abs((place[1] + place[3]) / 2 - middle) < 1]
        self.assertGreater(len(steps), 8)
        self.assertEqual(steps, sorted(steps))
        bare, blinks = False, 0
        for kind, place in log:
            if kind == 0x20:
                blinks += bare
            elif place[0] < 200 < place[2] and place[1] <= middle < place[3]:
                bare = kind == 0x12
        self.assertEqual(blinks, 0)

    def test_time_rail_in_the_light(self) -> None:
        self.steady("light")

    def test_time_rail_in_the_dark(self) -> None:
        self.steady("dark")

    def painted(self, action) -> list:
        """Что закрашено в окне, пока идёт action: места (x0, y0, x1, y1) заливок и готовых точек от угла окна, по порядку. None — новый кадр."""
        d, log = self.d, []
        old = d.tang.execute

        def execute(q: list) -> int:
            first, size = q[:4], old(q)
            if size > 0:
                kind, shape = first[0] >> 24, d.tang.target
                if kind == 0x20:
                    log.append(None)
                elif kind in (0x10, 0x12) and (shape.form, shape.width, shape.height) == (0, 1120, 600):
                    corner, sides = first[2:4] if kind == 0x10 else first[1:3]          # у заливки сначала цвет
                    (x, y), (w, h) = struct.unpack("<hh", struct.pack("<I", corner)), (sides & 0xFFFF, sides >> 16)
                    log.append((x, y, x + w, y + h))
            return size

        with d.tang.lock:
            d.tang.execute = execute
        action()
        with d.tang.lock:
            d.tang.execute = old
        return log

    def test_bars_fall_at_the_end(self) -> None:
        """Песня кончилась посреди громкого места — столбики опадают до самого низа, а не застывают."""
        d = self.start(tree={"Шум": {"Прибой.wav": song(3, wild=True)}})
        d.show("/evo/Шум/Прибой.wav")
        d.see("ИГРАЕТ", timeout=20)
        d.see("ПЕСНЯ ЗАКОНЧИЛАСЬ", timeout=20)
        log = [place for place in self.painted(lambda: time.sleep(3)) if place]
        bars = {place for place in log if 332 <= place[0] and place[2] <= 700 and 250 <= place[1] and place[3] <= 316}
        self.assertGreater(len({place[0] for place in bars}), 12, "столбики не опадают")
        self.assertEqual([place for place in self.painted(lambda: time.sleep(1)) if place and place[1] < 316], [])   # опали — и больше не рисуются

    def moving(self, theme: str) -> None:
        """Открыли список выходов — столбики и полоска времени рядом с ним идут, как шли, а сам список никто не трогает."""
        d = self.start(tree={"Шум": {"Прибой.wav": song(60, wild=True)}}, settings={"screen_theme": theme})
        d.show("/evo/Шум/Прибой.wav")
        d.see("ИГРАЕТ", "1:00", timeout=20)
        d.keyboard.press("o")
        d.see("Куда играть", "Как во всей ОС")
        time.sleep(0.3)
        log = [place for place in self.painted(lambda: time.sleep(2)) if place]
        bars = {place for place in log if 332 <= place[0] and place[2] <= 700 and 250 <= place[1] and place[3] <= 316}
        self.assertGreater(len({place[0] for place in bars}), 12, "столбики")            # ходят почти все, и первый, на который легла тень
        self.assertIn(332, {place[0] for place in bars})
        rail = [place for place in log if place[0] == 320 and 355 <= place[1] < 380]     # песня в начале, ручка ещё под списком
        inside = [place for place in log if place[0] < 320 and place[2] > 8 and place[1] < 488 and place[3] > 400]
        self.assertEqual((rail, inside), ([], []))
        self.assertLess(log.count((0, 488, 720, 556)), 2)                               # нижняя панель: разве что кнопка, которую только что нажали

    def test_menu_in_the_light(self) -> None:
        self.moving("light")

    def test_menu_in_the_dark(self) -> None:
        self.moving("dark")

    def test_cover_stays(self) -> None:
        """Перематывают мышью и клавишами — обложка та же, и рисовать её заново незачем: край, который задел ярлык времени, — и всё."""
        d = self.start(settings={"screen_theme": "light"})
        d.show("/evo/Волны/02 Море.wav")
        d.see("ИГРАЕТ", "Тихая орбита", *WAVES, timeout=20)
        y = next(y for x, y in d.places("3:45") if x < 820) + 22
        self.cover_is(*SEA)
        time.sleep(0.5)

        def seek() -> None:
            for x in (150, 260, 200, 330):
                d.hand.click(x, y)
                time.sleep(0.15)
            for key in ("right", "right", "left", "right"):
                d.keyboard.press(key)
                time.sleep(0.15)

        log = [place for place in self.painted(seek) if place]
        cover = [place for place in log if place[0] < 300 and place[2] > 36 and place[1] < 310 and place[3] > 44]
        self.assertEqual([place for place in cover if place[1] < 290 or place[2] - place[0] > 200], [])

    def margins(self, theme: str, **how) -> list:
        """Поля в окне: строки списка, вкладки и кнопки под списком — на одном расстоянии от краёв панели, слева и справа поровну."""
        d = self.start(settings={"screen_theme": theme} | how)
        d.show("/evo/Волны/02 Море.wav")
        d.see("ИГРАЕТ", "Тихая орбита", *WAVES, timeout=20)
        d.keyboard.press("\t")
        d.see("Название, исполнитель, альбом")
        d.keyboard.press("down")
        time.sleep(1)
        wide, high = (992, 528) if how else (1120, 600)
        side = 120 + wide // 4
        boxes = d.tang.boxes(wide, high)
        panel = [box for box in boxes if box[0] > wide - side and box[2] - box[0] > 300]
        rows = {box for box in panel if box[3] - box[1] == 48}
        self.assertEqual({(box[0] - wide + side, wide - box[2]) for box in rows}, {(16, 16)})
        self.assertEqual({(box[0] - wide + side, wide - box[2]) for box in panel if box[3] - box[1] in (40, 44)}, {(16, 16)})   # вкладки, поле поиска
        self.assertEqual({box[0] + side + box[2] - 2 * wide for box in panel if box[2] < wide}, {0})                          # и всё прочее во всю ширину
        return boxes

    def test_margins(self) -> None:
        """В тёмной теме рамка обложки слева и подписи справа стоят в 32 точках от краёв."""
        boxes = self.margins("dark")
        self.assertEqual(min(box[0] for box in boxes if box[2] < 330 and box[3] - box[1] > 250), 32)

    def test_margins_light(self) -> None:
        self.sleeve(self.margins("light"), 720)

    def test_margins_small(self) -> None:
        """То же при картинке 90 %: окно меньше, и обложка тоже."""
        self.sleeve(self.margins("light", screen_size="90"), 624)

    def sleeve(self, boxes: list, wide: int) -> None:
        """В светлой теме у обложки рамка, а у столбиков — углубление: до краёв от них поровну, верх у обложки общий с плашкой, низ — с углублением."""
        sleeve = [box for box in boxes if box[2] < 330 and box[3] - box[1] > 220]           # рамка с торцом снизу — несколько слоёв
        well = min(box for box in boxes if 250 < box[0] < 400 and box[2] - box[0] > 300 and box[3] - box[1] in (48, 60))   # второй — свет под ним
        badge = next(box for box in boxes if box[0] == well[0] and box[3] - box[1] == 28)
        self.assertEqual((min(box[0] for box in sleeve), min(box[1] for box in sleeve), max(box[3] for box in sleeve)), (wide - well[2], badge[1], well[3]))

    def test_outputs(self) -> None:
        d = self.play()
        d.see("ЦАП VDAC4 · как в ОС")
        d.audio.plug(2, "HEADPHONES", "Волна BT-07")
        d.see("Волна BT-07 · как в ОС")                                                 # звук ОС ушёл в наушники — и музыка с ним
        d.keyboard.press("o")
        d.see("Куда играть", "Как во всей ОС (Волна BT-07)", "Волна BT-07 · Bluetooth", "Выбрать", hidden=["Звуковые карты Evo"])
        d.keyboard.press("down")
        d.keyboard.press("\r")
        self.wait(lambda: d.audio.direct == 1)                                          # музыка — в ЦАП, а остальной звук — как был
        d.see("ЦАП VDAC4", hidden=["Как во всей ОС", "как в ОС"])
        d.click("ЦАП VDAC4")
        d.click("Волна BT-07 · Bluetooth")
        self.wait(lambda: d.audio.direct == 2)
        self.wait(lambda: d.settings.text("music.output") == "Волна BT-07")
        d.audio.plug(2)
        self.wait(lambda: d.audio.direct == 0)                                          # наушники выключили — играем, как вся ОС
        d.see("ЦАП VDAC4 · как в ОС")
        d.audio.plug(5, "HEADPHONES", "Волна BT-07")                                    # включили: номер другой, имя то же
        self.wait(lambda: d.audio.direct == 5)
        d.see("Волна BT-07", hidden=["как в ОС"])

    def cards_on(self, kinds: int, wanted: str = "ЦАП VDAC4 · как в ОС", looking: bool = False, more: dict | None = None, **how) -> MusicDesk:
        songs = {"Рельсы.psg": aytunes.psg(7, 6000), "Маяк.tfd": aytunes.tfd(7, 6000), "Море.wav": song(30, title="Море после шести", artist="Тихая орбита")} | (more or {})
        d = self.start(tree={"Чипы": songs}, cards=kinds, begin=False, **how)
        if looking:
            d.cards.found.clear()
        d.begin()
        d.see("Выберите песню")
        d.show("/evo/Чипы/Рельсы.psg")
        d.see("ИГРАЕТ", "PSG", wanted)
        return d

    def test_cards(self) -> None:
        """Карты в меню — одна строка, под ней написано, какая играет. Чужую для карт песню играет ЦАП; выбор помнится."""
        d = self.cards_on(AY | TURBO, looking=True)
        d.keyboard.press("o")
        d.see("Куда играть", "Звуковые карты Evo", "Ищу карты в Evo…")
        d.cards.found.set()
        d.see("Звуковые карты Evo", "TurboSound", hidden=["Ищу карты в Evo…"])
        d.keyboard.press("down")
        d.keyboard.press("down")
        d.keyboard.press("\r")
        d.see("TurboSound · Evo", hidden=["Как во всей ОС"])
        self.wait(lambda: d.cards.state == "PLAYING" and not d.audio.streams)
        self.wait(lambda: d.settings.text("music.cards") == "on")

        d.show("/evo/Чипы/Море.wav")
        d.see("Море после шести", "ЦАП VDAC4", hidden=["TurboSound · Evo", "как в ОС"])
        self.assertEqual(d.cards.owner, 0)
        d.keyboard.press("o")
        d.see("Звуковые карты Evo", "Эту песню играет ЦАП VDAC4")
        d.keyboard.press("esc")
        d.show("/evo/Чипы/Маяк.tfd")                                                    # музыка FM: AY её не сыграет
        d.see("TFD", "ЦАП VDAC4")
        d.keyboard.press("o")
        d.see("Звуковые карты Evo", "Песне нужен TurboSound FM")
        d.keyboard.press("esc")
        d.show("/evo/Чипы/Рельсы.psg")                                                  # а эта снова на карте: выбор помнится
        d.see("TurboSound · Evo")
        d.keyboard.press("o")
        d.see("Куда играть", "Как во всей ОС")
        d.keyboard.press("up")                                                          # с карт — на ЦАП
        d.keyboard.press("\r")
        self.wait(lambda: d.cards.owner == 0 and d.audio.streams and d.audio.direct == 1)
        self.wait(lambda: d.settings.text("music.cards") == "" and d.settings.text("music.output") == "VDAC4 DAC")

    def test_cards_or_headphones(self) -> None:
        """Карт Evo в наушниках не слышно. Выбраны наушники — картам не достаётся ничего; выбраны карты — чужие им песни играет ЦАП."""
        d = self.cards_on(AY | TURBO)
        d.audio.plug(2, "HEADPHONES", "Волна BT-07")                                    # звук всей ОС ушёл в наушники, и музыка с ним
        d.see("Волна BT-07 · как в ОС")
        self.assertEqual(d.cards.owner, 0)
        d.keyboard.press("o")
        d.see("Звуковые карты Evo", "TurboSound")
        d.click("Звуковые карты Evo")
        d.see("TurboSound · Evo")
        self.wait(lambda: d.cards.state == "PLAYING" and not d.audio.streams)
        d.show("/evo/Чипы/Море.wav")
        d.see("Море после шести", "ЦАП VDAC4", hidden=["как в ОС"])
        self.wait(lambda: d.audio.streams and d.audio.direct == 1)
        d.show("/evo/Чипы/Рельсы.psg")
        d.see("TurboSound · Evo")
        d.click("TurboSound · Evo")
        d.click("Волна BT-07 · Bluetooth")
        self.wait(lambda: d.cards.owner == 0 and d.audio.streams and d.audio.direct == 2)
        d.see("Волна BT-07", hidden=["TurboSound · Evo"])
        self.wait(lambda: d.settings.text("music.cards") == "")

    def test_card_the_os_cannot_see(self) -> None:
        """SAA1099 только слушает: стоит ли она, знает лишь человек. Спрашиваем, когда играет её музыка; ответил — запомнили."""
        d = self.cards_on(AY | TURBO, more={"Краб.cop": saatunes.etracker(40)}, settings={"music_cards": "on"}, wanted="TurboSound · Evo")
        d.show("/evo/Чипы/Краб.cop")
        d.see("Краб.cop", "SAA", "ЦАП VDAC4")                                           # карты выбраны, но наугад музыку в тишину не шлём
        d.keyboard.press("o")
        d.see("Звуковые карты Evo", "SAA1099 есть? Нажмите")
        d.keyboard.press("\r")
        d.see("SAA1099 · Evo", hidden=["Нажмите"])
        self.wait(lambda: d.cards.state == "PLAYING" and d.cards.songs[-1][0] == SAA and not d.audio.streams)
        self.wait(lambda: d.settings.text("music.cards") == "on saa")
        d.show("/evo/Чипы/Рельсы.psg")
        d.see("TurboSound · Evo")
        d.show("/evo/Чипы/Краб.cop")
        d.see("SAA1099 · Evo")
        d.click("SAA1099 · Evo")                                                        # тишина: карты нет. Ушли с неё — в другой раз спросим снова
        d.click("ЦАП VDAC4")
        self.wait(lambda: d.settings.text("music.cards") == "" and d.audio.streams, 20)

    def test_normalizer(self) -> None:
        """Кнопка между выбором выхода и громкостью: щелчок или N переключают нормализатор посреди песни, и это помнится. Есть она с любым звуком ОС
        и без песни вовсе, а играет карта Evo — нет ни кнопки, ни клавиши."""
        d = self.start(tree={"Чипы": {"Рельсы.psg": aytunes.psg(7, 6000), "Море.wav": song(30, title="Море после шести")}}, cards=AY | TURBO)
        x, y = d.tang.where("100 %")
        button = x - 265, y - 6                                                         # от процентов — полоса громкости, динамик и она

        def hint(*words, **how) -> None:
            d.hand.to(button[0], button[1] - 60)
            d.hand.to(*button)
            d.see(*words, **how)

        hint("Нормализатор включён")
        d.hand.click(*button)                                                           # песни ещё нет, а выбрать можно
        self.wait(lambda: d.settings.text("music.even") == "no")
        for name, title in (("Рельсы.psg", "PSG"), ("Море.wav", "Море после шести")):
            with self.subTest(name):
                d.show(f"/evo/Чипы/{name}")
                d.see("ИГРАЕТ", title)
                hint("Нормализатор выключен")
                d.hand.click(*button)
                d.see("Нормализатор включён", "ИГРАЕТ")
                self.wait(lambda: d.settings.text("music.even") == "yes")
                self.wait(lambda: d.audio.even[-1][1] == 1)
                d.keyboard.press("n")
                d.see("Нормализатор выключен", "ИГРАЕТ")
                self.wait(lambda: d.settings.text("music.even") == "no")
                self.wait(lambda: d.audio.even[-1][1] == 0)
        d.show("/evo/Чипы/Рельсы.psg")
        d.see("ИГРАЕТ", "PSG · AY-3-8910")                                              # строка о самой песне: «PSG» есть и в очереди
        d.keyboard.press("o")                                                           # играть будет карта Evo
        d.see("Звуковые карты Evo")
        d.click("Звуковые карты Evo")
        self.wait(lambda: d.cards.state == "PLAYING")
        d.see(hidden=["Как во всей ОС"])
        d.hand.to(button[0], button[1] - 60)
        d.hand.to(*button)
        time.sleep(1.2)                                                                 # подсказка успела бы показаться
        d.see(hidden=["Нормализатор"])
        d.hand.click(*button)
        d.keyboard.press("n")
        time.sleep(0.8)
        self.assertEqual(d.settings.text("music.even"), "no")
        d.keyboard.press("f1")
        d.see("На 10 секунд", hidden=["Нормализатор"])
        d.keyboard.press("esc")
        d.show("/evo/Чипы/Море.wav")                                                    # эту карта не умеет: играет ОС — кнопка снова тут
        d.see("ИГРАЕТ", "Море после шести")
        hint("Нормализатор выключен")

    def test_midi_on_the_card(self) -> None:
        """MIDI играет синтезатор карты: банк ему не нужен. Плату MultiSound ОС узнала — и вопросов не задаёт."""
        track = miditunes.Track()
        track.note(0, 480 * 60, 60)
        d = self.cards_on(AY | TURBO | FM | GS | SAA | MIDI, more={"Утро.mid": miditunes.song(track)})
        d.show("/evo/Чипы/Утро.mid")
        d.see("Нет папки SYSTEM31/SOUNDFONTS", "Создать")
        d.keyboard.press("esc")
        d.see("Нет .sf2 в SYSTEM31/SOUNDFONTS")
        d.keyboard.press("o")
        d.see("Звуковые карты Evo", "MIDI SAM2695", hidden=["Нажмите"])
        d.click("Звуковые карты Evo")
        d.see("ИГРАЕТ", "Утро.mid", "MIDI SAM2695 · Evo", hidden=["Нет банка"])
        self.wait(lambda: d.cards.state == "PLAYING" and d.cards.songs[-1][0] == MIDI and not d.audio.streams)
        self.wait(lambda: (ABI["SOUND_MIDI"] + 3, 0x90, 60, 100) in d.cards.items)
        self.wait(lambda: d.settings.text("music.cards") == "on")

    def test_moonblaster(self) -> None:
        """Песне MoonBlaster нужны звуки ПЗУ OPL4 или набор .MWK рядом. Нет их — сказано, чего именно; карта OPL4 играет и без файла ПЗУ."""
        rom = moontunes.song(moontunes.MWM, [{(0, 0): 40}] * 4, order=(0, 1, 2, 3) * 8, begin=[1] * 24, numbers=[0])
        kit = moontunes.song(moontunes.MWM, [{(0, 0): 40}], begin=[1] * 24, numbers=[176], kit="SOME")
        d = self.cards_on(AY | OPL4, more={"ПЗУ.mwm": rom, "Набор.mwm": kit}, formats=("opl",))
        d.show("/evo/Чипы/Набор.mwm")
        d.see("Рядом с песней нет её .MWK")
        d.show("/evo/Чипы/ПЗУ.mwm")
        d.see("Нет файла YRW801.ROM", "Скачать", "Отмена")
        d.keyboard.press("esc")
        d.see("Нет SOUNDFONTS/YRW801.ROM")
        d.keyboard.press("o")
        d.see("Куда играть", "Как во всей ОС")
        d.click("Звуковые карты Evo")
        d.see("ИГРАЕТ", "MoonSound · Evo", hidden=["Нет SOUNDFONTS/YRW801.ROM"])
        self.wait(lambda: d.cards.state == "PLAYING" and d.cards.songs[-1][0] == OPL4)

    def test_missing_rom(self) -> None:
        """ПЗУ OPL4 с ОС не раздают: она спрашивает, скачивает его, сверяет сумму, и песня играет сама. Чужой файл на своё место не встаёт."""
        path = "/pub/msx/games/roms/system/Extensions/Moonsound/yrw801.rom.zip"
        site = Station(bytes(4000))
        self.addCleanup(site.stop)
        nets = {"net": Net(), "tls": Tls()}
        for net in nets.values():
            net.names = {"www.msxarchive.nl": site.port}
        sine = b"".join(struct.pack(">h", round(20000 * math.sin(2 * math.pi * i / 100))) for i in range(100))
        head = struct.pack(">I", 0x4000 | 2 << 22)[1:] + moontunes.loop(100)            # у всех звуков — один и тот же синус
        rom = forged((head * 384).ljust(0x4000, b"\0") + sine + bytes(0x200000 - 0x4000 - len(sine)), 0x2A9D8D43)
        tune = moontunes.song(moontunes.MWM, [{(0, 0): 40}] * 4, order=(0, 1, 2, 3) * 8, begin=[1] * 24, numbers=[0])
        d = self.start(tree={"ПЗУ.mwm": tune}, formats=("opl", "zip"), modules=("archives",), own=nets)
        self.addCleanup(lambda: [net.stop() for net in nets.values()])
        folder = "/evo/SYSTEM31/SOUNDFONTS"
        d.show("/evo/ПЗУ.mwm")
        shown, end = "", time.monotonic() + 20
        while "YRW801.ROM" not in shown and time.monotonic() < end:                     # сразу названа настоящая причина, а не догадка
            shown = "\n".join(d.tang.lines())
            self.assertNotIn("Диск не отвечает", shown)
        d.see("Нет файла YRW801.ROM", "звуки OPL4", "MSX Archive?", "Скачать", "Отмена", timeout=20)
        d.keyboard.press("esc")
        d.see("Нет SOUNDFONTS/YRW801.ROM", hidden=["MSX Archive?"])
        time.sleep(3)
        self.assertNotIn("SYSTEM31", d.disks.app.list("/evo"))                          # отказались: на диске ничего нового, и второй раз не спрашивают
        d.see("Нет SOUNDFONTS/YRW801.ROM", hidden=["MSX Archive?"])
        site.file(path, zipped({"yrw801.rom": rom[:-1] + b"?"}), mime="application/zip")
        d.keyboard.press(" ")                                                           # «Ещё раз» — и вопрос снова
        d.see("MSX Archive?", timeout=20)
        d.keyboard.press("\r")
        d.see("Пришёл не тот файл", timeout=30)
        self.assertEqual(d.disks.app.list(folder), {})
        d.keyboard.press("esc")
        d.see("Нет SOUNDFONTS/YRW801.ROM", hidden=["Пришёл не тот файл"])
        site.file(path, zipped({"yrw801.rom": rom}), mime="application/zip")
        d.keyboard.press(" ")
        d.see("MSX Archive?", timeout=20)
        d.keyboard.press("\r")
        d.see("ИГРАЕТ", hidden=["Нет SOUNDFONTS/YRW801.ROM"], timeout=40)
        end = time.monotonic() + 15                                                     # песня начинается сразу, а архив убирают следом
        while list(d.disks.app.list(folder)) != ["YRW801.ROM"]:                         # рядом его не остаётся
            self.assertLess(time.monotonic(), end, d.disks.app.list(folder))
            time.sleep(0.1)
        self.assertEqual(d.disks.app.get(f"{folder}/YRW801.ROM"), rom)

    def test_midi_needs_a_newer_agent(self) -> None:
        """Плата стоит, но Evo не сбрасывали, и в ней работает прежняя OS.SPG: меню говорит, что сделать, а песню играет ЦАП."""
        track = miditunes.Track()
        track.note(0, 480 * 60, 60)
        d = self.start(tree={"Чипы": {"Утро.mid": miditunes.song(track)}}, cards=AY | TURBO | FM | GS | SAA, begin=False)
        d.cards.old = MIDI
        d.begin()
        d.see("Выберите песню")
        d.show("/evo/Чипы/Утро.mid")
        d.see("Нет папки SYSTEM31/SOUNDFONTS", "Создать")
        d.keyboard.press("esc")
        d.see("Нет .sf2 в SYSTEM31/SOUNDFONTS", hidden=["Создать"])
        d.keyboard.press("o")
        d.see("Звуковые карты Evo", "Нужны OS.SPG 0.7 и сброс Evo")
        d.click("Звуковые карты Evo")
        self.wait(lambda: d.settings.text("music.cards") == "on")
        d.see("Нет .sf2 в SYSTEM31/SOUNDFONTS")
        self.assertFalse(d.cards.songs)
        d.cards.old, d.cards.kinds, d.cards.broken = 0, d.cards.kinds | MIDI, True          # Evo сбросили: на карте лежала новая
        d.evo.reset(0)
        time.sleep(0.3)
        d.cards.broken = False
        d.evo.reset(2)                                                                  # песню просили только что: она начинается сама
        self.wait(lambda: d.cards.state == "PLAYING" and d.cards.songs[-1][0] == MIDI)
        d.see("ИГРАЕТ", "Утро.mid", "MIDI SAM2695 · Evo", timeout=25)

    def test_card_ahead(self) -> None:
        """Карты выбирают и заранее, когда играет не их песня: меню остаётся, и вторая строка говорит, где она звучит. MOD на шесть каналов
        General Sound не играет."""
        songs = {"1 Море.wav": song(30, title="Море после шести"), "2 Утро.mod": tunes.even_mod(2), "3 Хор.mod": tunes.mod(2, 6)}
        d = self.start(tree={"Чипы": songs}, cards=AY | TURBO | FM | GS)
        d.show("/evo/Чипы/1 Море.wav")
        d.see("ИГРАЕТ", "Море после шести", "ЦАП VDAC4 · как в ОС")
        d.keyboard.press("o")
        d.see("Звуковые карты Evo", "General Sound", hidden=["TurboSound FM"])          # музыки для второй карты в очереди нет
        d.click("Звуковые карты Evo")
        self.wait(lambda: d.settings.text("music.cards") == "on")
        d.see("Куда играть", "Эту песню играет ЦАП VDAC4", hidden=["General Sound"])
        self.assertTrue(d.audio.streams and not d.cards.owner)
        d.keyboard.press("esc")
        d.see("ЦАП VDAC4", hidden=["Как во всей ОС"])
        d.keyboard.press("pgdn")
        d.see("2 из 3", "General Sound · Evo")
        self.wait(lambda: d.cards.state == "PLAYING" and d.cards.songs[-1][0] == GS and not d.audio.streams)
        d.keyboard.press("pgdn")
        d.see("3 из 3", "Уровни каналов                      6", "ЦАП VDAC4")
        self.wait(lambda: d.audio.streams and not d.cards.owner)

    def test_evo_comes_and_goes(self) -> None:
        d = self.cards_on(AY | TURBO | FM, settings={"music_cards": "ay turbo fm"}, wanted="TurboSound FM · Evo")
        d.cards.broken = True                                                           # Evo сбросили: песня продолжается обычным звуком
        d.evo.reset(0)
        self.wait(lambda: d.audio.streams)
        d.cards.broken, d.cards.owner = False, 0
        d.evo.reset(2)
        self.wait(lambda: d.cards.state == "PLAYING" and not d.audio.streams)
        d.see("ИГРАЕТ", "TurboSound FM · Evo", timeout=25)                              # экран поднимается не сразу, и окно открывается само

    def evo_reset(self, *disks: str) -> None:
        """Evo сбросили: пропадает и карта, и эти диски. Возвращаются они позже неё."""
        d, trees = self.d, {name: self.trees[name] for name in disks}
        d.cards.broken = True
        for name in disks:
            d.disks.detach(name)
        d.evo.reset(0)
        self.wait(lambda: d.cards.state != "PLAYING" or d.cards.broken)
        time.sleep(1.5)
        d.cards.broken, d.cards.owner, d.cards.state = False, 0, "CLOSED"
        d.evo.reset(2)
        time.sleep(0.3)
        for name, tree in trees.items():
            d.disks.attach(name, tree)

    def test_evo_reset_under_midi(self) -> None:
        """Evo сбросили посреди песни MIDI: пропал синтезатор, а с ним и карта Tang, где лежит банк. Сыграть песню нечем, но беды в ней нет — всё
        вернулось, и она продолжается на синтезаторе с того же места."""
        track = miditunes.Track()
        for at in range(300):
            track.note(at * 480, 400, 60)
        self.trees = {"evo": {"Чипы": {"Утро.mid": miditunes.song(track)}}, "tang": {"SYSTEM31": {"SOUNDFONTS": {"GM.sf2": b"RIFF"}}}}
        d = self.start(tree=self.trees["evo"], cards=AY | MIDI, settings={"music_cards": "on"})
        d.disks.attach("tang", self.trees["tang"])
        d.show("/evo/Чипы/Утро.mid")
        d.see("ИГРАЕТ", "MIDI SAM2695 · Evo")
        time.sleep(3)
        songs = len(d.cards.songs)
        self.evo_reset("evo", "tang")
        self.wait(lambda: d.cards.state == "PLAYING" and len(d.cards.songs) > songs)
        d.see("ИГРАЕТ", "Утро.mid", "MIDI SAM2695 · Evo", hidden=["ОШИБКА", "Создать"], timeout=25)
        self.assertRegex(" ".join(d.tang.lines()), r"\b0:(0[3-9]|[1-5]\d)\b")               # не с начала

    def test_disk_comes_back(self) -> None:
        """Диск пропал посреди песни: то, что прочитано наперёд, она доигрывает. Вернулся — продолжается с того же места, а нескоро — ждёт на паузе."""
        self.trees = {"usb": {"Море.wav": song(60, 440, 96000, title="Море после шести"), "Ночь.wav": song(10, 330, title="Ночь")}}
        d = self.start()
        d.disks.attach("usb", self.trees["usb"])
        d.show("/usb/Море.wav")
        d.see("ИГРАЕТ", "1 из 2")
        time.sleep(1)
        d.disks.detach("usb")
        d.see("ОШИБКА", "Диск вынули", timeout=25)
        d.disks.attach("usb", self.trees["usb"])
        d.see("ИГРАЕТ", "Море после шести", hidden=["ОШИБКА", "Диск вынули"])
        time.sleep(1)
        before = self.passed(d)                                                         # вынули и сразу вернули, а запас ещё не кончился
        d.disks.detach("usb")
        time.sleep(0.5)
        d.disks.attach("usb", self.trees["usb"])
        self.wait(lambda: self.passed(d) >= before + 9, 30)
        d.see("ИГРАЕТ", "Море после шести", hidden=["ОШИБКА", "Диск вынули"])
        d.disks.detach("usb")
        d.see("ОШИБКА", "Диск вынули", timeout=25)
        host.advance(30_000)
        d.disks.attach("usb", self.trees["usb"])
        d.see("ПАУЗА", "Море после шести", hidden=["ОШИБКА", "Диск вынули"])
        d.tang.settle()
        self.assertGreater(self.passed(d), before + 8)
        d.keyboard.press(" ")
        d.see("ИГРАЕТ")

    @staticmethod
    def passed(d) -> int:
        """Сколько секунд песни прошло: число слева под обложкой."""
        found = re.search(r"\b(\d):(\d\d) +1:00\b", " ".join(d.tang.lines()))
        return int(found[1]) * 60 + int(found[2]) if found else -1

    def test_queue_waits_for_the_disk(self) -> None:
        """Очередь идёт сама, и диск нынешней песни пропал: немного ждём, а потом — к песням с другого диска."""
        self.trees = {"usb": {"1.wav": song(2, 330, title="Первая"), "2.wav": song(40, 440, 96000, title="Вторая"), "3.wav": song(9, 440, title="Третья")}}
        d = self.start()
        d.disks.attach("usb", self.trees["usb"])
        d.show("/usb/1.wav")
        d.see("ИГРАЕТ", "Вторая", "2 из 3", timeout=20)
        d.program.call(d.program.open("clipboard"), ABI["CLIPBOARD_PUT"], ABI["CLIPBOARD_FILES"], data="/evo/Порт/Медный спутник.wav".encode())
        d.keyboard.press("v", CTRL)
        d.see("Очередь · 4", "Медный спутник")
        d.disks.detach("usb")
        d.see("ОШИБКА", "Диск вынули", "2 из 4", timeout=25)
        host.advance(11_000)
        d.see("ИГРАЕТ", "Медный спутник", "4 из 4")

    # ---- Библиотека ----

    def library(self) -> MusicDesk:
        d = self.start()
        d.keyboard.press("\t")
        d.see("Название, исполнитель, альбом", "Песни", *WAVES, "Медный спутник", "Играть всё", "Всё в очередь")
        return d

    def test_library_search(self) -> None:
        d = self.library()
        d.keyboard.press("f", CTRL)
        d.keyboard.type("мор")
        d.see("Море после шести", hidden=["Берег на двоих", "Медный спутник"])
        d.keyboard.press("\r")                                                          # из поля — в найденное
        d.keyboard.press("\r")                                                          # и играть
        d.see("ИГРАЕТ", "1 из 1", "Тихая орбита")
        d.keyboard.press("esc")                                                         # Esc сначала очищает поиск
        d.see("Название, исполнитель, альбом", "Медный спутник")
        d.click("Всё в очередь")
        d.see("Очередь · 7", "ИГРАЕТ", "Тихая орбита")                                  # добавить — не значит оборвать
        d.keyboard.press("esc")
        d.see("ИГРАЕТ", hidden=["Библиотека"])                                          # потом закрывает список
        d.keyboard.press("esc")
        d.see(hidden=["ИГРАЕТ"])                                                        # и только потом окно

    def test_library_sections(self) -> None:
        d = self.library()
        d.click("Песни")
        d.see("Исполнители", "Альбомы", "Папки", "Расширения")
        d.click("Расширения")
        d.see("WAV", "песен", hidden=["Исполнители"])
        d.click("Расширения")
        d.click("Альбомы")
        d.see("На краю волны", "Сигналы", "Порт 47 · 1998", hidden=["Исполнители"])
        d.click("Альбомы")
        d.click("Папки")
        d.see("Волны", "Порт", "4 песни", "2 песни")
        x, y = d.at("4 песни")
        d.hand.click(x, y)
        d.hand.click(x, y)                                                              # папка — все её песни
        d.see("ИГРАЕТ", "1 из 4", "Берег на двоих")
        d.keyboard.press("\t")
        self.ordered(1, 2, 3, 4)

    def test_search_finds_songs_in_any_section(self) -> None:
        """В «Расширениях» строки — WAV и MP3, но ищут всё равно песню. Стёр слово — снова расширения."""
        d = self.library()
        d.click("Песни")
        d.see("Расширения")
        d.click("Расширения")
        d.see("WAV", "песен", hidden=["Исполнители"])
        d.keyboard.press("f", CTRL)
        d.keyboard.type("мор")
        d.see("Море после шести", hidden=["Берег на двоих", "песен"])
        d.keyboard.press("esc")
        d.see("WAV", "песен", hidden=["Море после шести"])
        d.keyboard.press("esc")

    def test_section_button_after_esc(self) -> None:
        """Список разделов закрыли клавишей Esc: следующий щелчок открывает его снова, а не пропадает."""
        d = self.library()
        for _ in range(2):
            d.click("Песни")
            d.see("Исполнители", "Папки", "Расширения")
            d.keyboard.press("esc")
            d.see(hidden=["Исполнители"])

    def test_library_playlists(self) -> None:
        """Списки песен со всех дисков — раздел библиотеки: щелчок играет песни списка, «Всё в очередь» берёт песни всех списков."""
        d = self.start(TREE | {"Списки": {"вечер.m3u": "../Волны/02 Море.wav\n../Порт/Медный спутник.wav\n".encode(), "утро.m3u8": "../Волны/03 Маяк.wav\n".encode()}})
        d.keyboard.press("\t")
        d.see("Название, исполнитель, альбом", "Песни", *WAVES, hidden=["вечер"])                    # среди песен списков нет
        d.click("Песни")
        d.click("Списки песен")
        d.see("вечер", "утро", "Списки", hidden=["Берег на двоих", "Исполнители"])
        x, y = d.at("вечер")
        d.hand.click(x, y)
        d.hand.click(x, y)
        d.see("ИГРАЕТ", "1 из 2", "Тихая орбита")
        d.click("Всё в очередь")
        d.see("Очередь · 5", "ИГРАЕТ", "Тихая орбита")
        d.keyboard.press("f", CTRL)
        d.keyboard.type("нет такого")
        d.see("Списков песен не нашлось", hidden=["вечер"])

    def test_library_playlists_among_types(self) -> None:
        """M3U стоит и среди расширений: щелчок играет, что записано в списках, а «Всё в очередь» песню из списка второй раз не добавляет."""
        d = self.start(TREE | {"Списки": {"вечер.m3u": "../Волны/02 Море.wav\n../Порт/Медный спутник.wav\n".encode()}})
        d.keyboard.press("\t")
        d.see("Название, исполнитель, альбом", "Песни", *WAVES)
        d.click("Песни")
        d.click("Расширения")
        d.see("M3U", "1 список", "WAV", hidden=["Исполнители"])
        x, y = d.at("M3U")
        d.hand.click(x, y)
        d.hand.click(x, y)
        d.see("ИГРАЕТ", "1 из 2", "Тихая орбита")
        d.click("Всё в очередь")
        d.see("ИГРАЕТ")
        songs = d.disks.app.list("/media/Music/Songs")
        d.see(f"Очередь · {2 + len(songs)}")

    def test_library_songs_go_to_the_end(self) -> None:
        """Песни из библиотеки встают в конец очереди в том порядке, в каком их просили, — и те, что сразу играют, и те, что просто добавлены."""
        d = self.library()
        for count, song in enumerate((3, 1), 1):
            x, y = self.row(WAVES[song - 1])
            d.hand.click(x, y)
            d.hand.click(x, y)
            d.see("ИГРАЕТ", f"{count} из {count}")
        d.hand.click(*self.row(WAVES[1]), button=2)
        d.click("Добавить в очередь")
        d.see("Очередь · 3", "2 из 3")
        d.keyboard.press("\t")
        self.ordered(3, 1, 2)

    def test_play_all_keeps_the_queue(self) -> None:
        """«Играть всё» не стирает очередь: найденное встаёт в её конец и играет с первой своей песни. Второй раз то же самое не добавляется."""
        d = self.library()
        d.hand.click(*self.row(WAVES[1]), button=2)
        d.click("Добавить в очередь")
        d.see("Очередь · 1")
        d.keyboard.press("f", CTRL)
        d.see("К найденному", "Отмена")
        d.keyboard.type("порт")
        d.see("Медный спутник", "Очистить", hidden=["Море после шести"])
        for _ in range(2):
            d.click("Играть всё")
            d.see("ИГРАЕТ", "Очередь · 2", "2 из 2", "Enter Строка", timeout=20)
        d.keyboard.press("\r")                                                          # строка не выбрана: Enter встаёт на первую, а песню не трогает
        d.see("Очередь · 2", "2 из 2", "Enter Играть", hidden=["Enter Строка"])

    def test_song_from_the_library_disk(self) -> None:
        """Песню открыли с диска «Медиатека»: очередь — вся та папка в её порядке."""
        d = self.start()
        folder, names = "/media/Music/Albums", lambda path: list(d.disks.app.list(path))    # noqa: E731
        self.wait(lambda: "Порт 47 - Сигналы" in names(folder), 20)
        d.show("/media/Music/Songs/Тихая орбита - Море после шести.wav")
        d.see("ИГРАЕТ", "6 из 6", "Тихая орбита", timeout=20)
        d.show("/media/Music/Folders/Порт/Медный спутник.wav")
        d.see("ИГРАЕТ", "2 из 2", "Медный спутник", timeout=20)

    def test_library_right_button(self) -> None:
        d = self.library()
        d.hand.click(*self.row("Медный спутник"), button=2)
        d.see("Играть", "Добавить в очередь")
        d.click("Добавить в очередь")
        d.see("Очередь · 1", "Выберите песню")                                          # ничего не играло — и не заиграло само
        d.keyboard.press(" ")
        d.see("ИГРАЕТ", "1 из 1", "Сигналы")

    # ---- Ошибки ----

    def test_broken_file(self) -> None:
        d = self.start()
        d.show("/evo/Порт/Битая.wav")
        d.see("ОШИБКА", "Файл испорчен", "1 из 2", "Медный спутник")                     # открыли её саму — об этом и говорим
        d.show("/evo/Порт/Медный спутник.wav")
        d.see("ИГРАЕТ", "2 из 2")
        d.keyboard.press("r")                                                           # по кругу: испорченную пропустит
        d.keyboard.press("right")
        time.sleep(0.3)
        d.keyboard.press("right")
        d.see("0:0", "ИГРАЕТ", "2 из 2", timeout=20)
        d.see("Файл испорчен")                                                          # а в списке видно, что с ней

    def test_record_in_the_light(self) -> None:
        """Светлая тема, песня без обложки: в конверте тёмная пластинка, вокруг неё конверт светлый. У песни с обложкой — обложка."""
        d = self.start(settings={"screen_theme": "light"})

        def color(x: int, y: int) -> tuple:
            """Цвет точки окна программы: её поверхность — единственная такого размера."""
            with d.tang.lock:
                c = next((s.points.get((x, y), 0) for s in d.tang.surfaces.values() if (s.form, s.width, s.height) == (0, 1120, 600)), 0)
            return (c >> 11) * 8, (c >> 5 & 63) * 4, (c & 31) * 8

        def bright(x: int, y: int) -> int:
            return sum(color(x, y)) // 3

        d.show("/evo/Порт/Медный спутник.wav")
        d.see("ИГРАЕТ", "Медный спутник", "WAV")
        self.wait(lambda: 0 < bright(100, 140) < 130 and 0 < bright(180, 260) < 130)     # диск: слева от середины и ниже неё
        self.assertGreater(bright(60, 60), 170)                                         # угол конверта
        d.show("/evo/Волны/02 Море.wav")
        d.see("Море после шести")
        self.wait(lambda: abs(color(100, 140)[2] - SEA[2]) < 12 and abs(color(60, 60)[2] - SEA[2]) < 12)

    def test_no_file(self) -> None:
        d = self.play()
        d.disks.app.remove("/evo/Волны/03 Маяк.wav")
        d.hand.click(*self.row("Улица маяков"))
        d.keyboard.press("\r")
        d.see("ОШИБКА", "Файла больше нет", "3 из 4")
        d.keyboard.press("pgdn")
        d.see("ИГРАЕТ", "4 из 4")

    # ---- Закрыли и открыли снова ----

    def test_closed_and_opened(self) -> None:
        """Закрыли посреди песни — в другой раз всё на месте: очередь, песня и секунда, выключенный звук, вкладка. Сама музыка не заиграет."""
        d = self.play()
        y = next(y for x, y in d.places("3:45") if x < 820) + 22
        d.hand.click(440, y)
        d.see("1:5")
        d.keyboard.press("m")
        self.wait(lambda: d.audio.level == 0)
        d.click("Библиотека")
        d.see("Песни")
        d.leave()
        self.assertEqual((d.settings.text("music.mute"), d.settings.text("music.tab")), ("yes", "library"))
        self.assertEqual(sorted(d.disks.app.list("/sys/data/Music")), ["place.txt", "queue.txt"])
        d.begin()
        d.see("ПАУЗА", "Море после шести", "2 из 4", "1:5", "Песни", hidden=["ИГРАЕТ", "Выберите песню"])
        self.assertEqual(d.audio.level, 0)
        self.assertTrue(all(stream["paused"] for stream in d.audio.streams.values()))
        d.keyboard.press("m")
        d.keyboard.press(" ")
        d.see("ИГРАЕТ", "1:5")
        d.keyboard.press("\t")
        d.see("Очередь · 4", *WAVES)                                                    # подписи — из записи, а не из файлов
        d.keyboard.press("pgdn")
        d.see("Улица маяков", "3 из 4")

    def test_turned_off_without_closing(self) -> None:
        """Питание выключили: программу никто не закрывал. Очередь и песня записаны раньше, а песня начнётся сначала."""
        d = self.play()
        d.keyboard.press("pgdn")
        d.see("3 из 4")
        self.wait(lambda: d.disks.find("/sys/data/Music") is not None and "place.txt" in d.disks.app.list("/sys/data/Music") and d.disks.app.get("/sys/data/Music/place.txt")[:1] == b"2")
        d.music.stop()
        d.begin()
        d.see("ПАУЗА", "Улица маяков", "3 из 4", "Очередь · 4")

    def test_place_is_being_read(self) -> None:
        """Файл места кто-то читает как раз тогда, когда его пора подменить новым: плеер дождётся и запишет."""
        d = self.play()
        self.wait(lambda: d.disks.find("/sys/data/Music") is not None and "place.txt" in d.disks.app.list("/sys/data/Music"))
        self.wait(lambda: d.disks.app.get("/sys/data/Music/place.txt")[:1] == b"1")
        number, _ = d.disks.app.open_file("/sys/data/Music/place.txt")
        d.keyboard.press("pgdn")
        d.see("3 из 4")
        time.sleep(2.2)                                                                 # через полторы секунды плеер уже пишет
        self.assertEqual(d.disks.app.read(number, 0, 1), b"1")
        d.disks.app.close_file(number)
        self.wait(lambda: d.disks.app.get("/sys/data/Music/place.txt")[:1] == b"2")
        number, _ = d.disks.app.open_file("/sys/data/Music/place.txt")                  # держат дольше, чем плеер готов ждать, — запишет со следующей переменой
        d.keyboard.press("pgdn")
        d.see("4 из 4")
        time.sleep(5)
        d.disks.app.close_file(number)
        d.keyboard.press(" ")
        self.wait(lambda: d.disks.app.get("/sys/data/Music/place.txt")[:1] == b"3")

    def test_file_instead_of_the_old_queue(self) -> None:
        """Открыли файл — очередь новая, и она же вспомнится потом. Пустую очередь тоже помним."""
        d = self.play()
        d.leave()
        d.begin()
        d.see("ПАУЗА", "2 из 4")
        d.show("/evo/Порт/Медный спутник.wav")
        d.see("ИГРАЕТ", "2 из 2", hidden=["Берег на двоих"])
        d.leave()
        d.begin()
        d.see("ПАУЗА", "Медный спутник", "2 из 2")

    def test_closed_with_the_disk_away(self) -> None:
        """Диск песни вынули, программу закрыли и открыли: место не потерялось и ждёт диска."""
        self.trees = {"usb": {"Море.wav": song(225, 440, title="Море после шести", artist="Тихая орбита")}}
        d = self.start()
        d.disks.attach("usb", self.trees["usb"])
        d.show("/usb/Море.wav")
        d.see("ИГРАЕТ", "Тихая орбита", "3:45")
        y = next(y for x, y in d.places("3:45") if x < 820) + 22
        d.hand.click(440, y)
        d.see("1:5")
        d.leave()
        d.disks.detach("usb")
        d.begin()
        d.see("ОШИБКА", timeout=25)
        d.leave()
        d.disks.attach("usb", self.trees["usb"])
        d.begin()
        d.see("ПАУЗА", "Море после шести", "1:5", hidden=["ОШИБКА"])

    def test_card_after_opening(self) -> None:
        """Песню играла карта Evo: открыли программу — на кнопке та же карта, и песня стоит на ней."""
        d = self.cards_on(AY | TURBO, settings={"music_cards": "on"}, wanted="TurboSound · Evo")
        self.wait(lambda: d.cards.state == "PLAYING")
        d.leave()
        self.assertEqual(d.cards.owner, 0)
        d.begin()
        d.see("ПАУЗА", "Рельсы.psg", "TurboSound · Evo", hidden=["ИГРАЕТ"])
        self.assertNotEqual(d.cards.state, "PLAYING")
        d.keyboard.press(" ")
        self.wait(lambda: d.cards.state == "PLAYING")

    def test_cards_with_the_empty_queue(self) -> None:
        """Играть нечего, а выбор карт виден: он помнится, и его можно сменить."""
        d = self.start(cards=AY | TURBO, settings={"music_cards": "on"})
        d.see("Выберите песню", "Звуковые карты Evo", hidden=["как в ОС"])
        d.keyboard.press("o")
        d.see("Куда играть", "Звуковые карты Evo", "TurboSound")
        d.keyboard.press("up")
        d.keyboard.press("\r")
        self.wait(lambda: d.settings.text("music.cards") == "")
        d.see("ЦАП VDAC4", hidden=["Звуковые карты Evo"])

    # ---- Окно ----

    def test_menu(self) -> None:
        d = self.play()
        d.hand.click(500, 300, button=2)
        d.see("Остановить", "Следующая песня", "Предыдущая песня", "Скрыть список", "Все клавиши")
        self.assertLess(abs(d.at("Скрыть список")[0] - 500), 150)                       # меню — у указателя, а не где-то ещё
        d.click("Следующая песня")
        d.see("3 из 4")
        for _ in range(4):                                                              # ПК занят другими проверками — окно не успевает назвать
            d.hand.click(*self.row("Берег на двоих"), button=2)                         # свои пункты за полсекунды, и меню открывается обычное
            try:
                d.see("Ниже", "Убрать из очереди", hidden=["Выше"], timeout=4)
                break
            except AssertionError:
                d.keyboard.press("esc")
        d.see("Ниже", "Убрать из очереди", hidden=["Выше"])
        d.click("Убрать из очереди")
        self.ordered(2, 3, 4)
        d.see("2 из 3")

    def test_keys_help(self) -> None:
        d = self.play()
        d.keyboard.press("f1")
        d.see("На 10 секунд", "Переставить", "Меню действий", "Нормализатор")
        d.keyboard.press("esc")                                                         # закрылась только подсказка
        d.see("ИГРАЕТ", "Очередь · 4", hidden=["На 10 секунд"])
        d.click("Все клавиши")
        d.see("На 10 секунд")

    def test_hidden_window_is_quiet(self) -> None:
        """Окно убрали с экрана — музыка идёт, а рисовать нечего: клетка «Играет» на панели от секунды к секунде не меняется."""
        d = self.play()
        d.click("Музыка", button=2)                                                     # кнопка на панели задач или заголовок
        d.click("Свернуть")
        d.see("Играет", hidden=["ИГРАЕТ"])
        d.tang.settle()
        time.sleep(1)                                                                   # обложка для клетки приходит чуть позже самой клетки, один раз
        before = len(d.tang.words)
        time.sleep(1.5)
        self.assertLess(len(d.tang.words) - before, 200)
        self.assertGreater(len(d.audio.heard()[-1][1]), 0)
        self.assertFalse(any(stream["paused"] for stream in d.audio.streams.values()))

    # ---- Сейчас играет: виджет свёрнутой программы ----

    def away(self, d: MusicDesk) -> None:
        """Свернуть окно «Музыки»: Win + стрелка вниз."""
        d.see("ИГРАЕТ")
        d.keyboard.press("down", ABI["INPUT_GUI"])
        d.see(hidden=["ИГРАЕТ"])

    def spent(self) -> int:
        """Время на плитке, секунды; -1 — её строки времени сейчас нет."""
        found = [re.match(r"(\d+):(\d\d) +3:45", line) for line in self.d.tang.lines()]
        return next((int(m[1]) * 60 + int(m[2]) for m in found if m), -1)

    def tile(self, d: MusicDesk) -> tuple[int, int]:
        """Левый верхний угол плитки: исполнитель стоит на 120 точек правее, а его строка — на 97 ниже."""
        x, y = d.at("Тихая орбита")
        return x - 4 - 120, y + 4 - 97

    def covered(self) -> bool:
        """Есть ли на экране обложка песни: лист 88 × 88, залитый цветом cover.jpg."""
        with self.d.tang.lock:
            seen = [s.points.get((60, 60)) for s in self.d.tang.surfaces.values() if (s.form, s.width, s.height) == (0, 88, 88)]
        return any(c is not None and abs((c >> 11) * 8 - SEA[0]) < 12 and abs((c >> 5 & 63) * 4 - SEA[1]) < 12 and abs((c & 31) * 8 - SEA[2]) < 12 for c in seen)

    def heard_level(self, level: int) -> None:
        self.wait(lambda: self.d.audio.level == level)

    def test_playing_on_the_bar(self) -> None:
        """Окно свернули — на панели клетка «Играет»; из неё раскрывается плитка со всеми кнопками."""
        d = self.play()
        self.away(d)
        d.see("Играет")
        d.click("Играет")
        d.see(SEA_SONG, "Тихая орбита", "ЦАП VDAC4", "3:45", "0:0")
        x, y = self.tile(d)
        self.wait(self.covered)                                                         # обложка из папки песни
        d.hand.click(x + 184, y + 168)                                                  # главная кнопка
        d.see("Пауза", hidden=["Играет"])
        self.wait(lambda: all(stream["paused"] for stream in d.audio.streams.values()))
        d.keyboard.press(" ")
        d.see("Играет", hidden=["Пауза"])
        self.wait(lambda: not any(stream["paused"] for stream in d.audio.streams.values()))
        d.hand.to(x + 34 + 10, y + 126)                                                 # ручку времени тащат: пока держат — показывает, куда попадём
        d.hand.press()
        d.hand.to(x + 25 + 159, y + 100)
        d.see("1:52")
        d.keyboard.press("esc")                                                         # передумали: плитка на месте, время прежнее
        d.see(SEA_SONG, "0:0", hidden=["1:52"])
        d.hand.release()
        d.see("0:")
        d.hand.to(x + 34 + 10, y + 126)
        d.hand.press()
        d.hand.to(x + 25 + 159, y + 126)
        d.hand.release()
        d.see("1:5")
        d.hand.to(x + 60, y + 60)
        d.keyboard.move(wheel=-1)                                                       # колесо — громкость самой программы
        self.heard_level(95)
        d.keyboard.move(wheel=-1)
        self.heard_level(90)
        d.hand.click(x + 248, y + 168)                                                  # следующая песня: у неё свои подписи и длина
        d.see("Улица маяков", "Обратный ветер", "0:30", hidden=[SEA_SONG])
        d.hand.click(x + 60, y + 60)                                                    # обложка и подписи возвращают окно
        d.see("ИГРАЕТ", "Улица маяков", "3 из 4")
        d.see(hidden=["Играет"])

    def test_playing_by_the_keyboard(self) -> None:
        """Плитка из меню свёрнутого окна: дальше всё — клавишами."""
        d = self.play()
        self.away(d)
        d.click("Музыка", button=2)                                                     # кнопка окна на панели задач
        d.see("Показать", "Сейчас играет", "Закрыть")
        d.click("Сейчас играет")
        d.see(SEA_SONG, "3:45")
        d.keyboard.press("\r")                                                          # рамка уже на главной кнопке
        d.see("Пауза")
        d.tang.settle()
        start = self.spent()                                                            # сколько успело сыграть: на занятом ПК — и десять секунд
        for key, wanted in (("right", start + 10), ("right", start + 20), ("left", start + 10)):
            d.keyboard.press(key)
            self.wait(lambda wanted=wanted: self.spent() == wanted)
        d.keyboard.press("down")
        self.heard_level(95)
        d.keyboard.press("up")
        self.heard_level(100)
        d.keyboard.press("\t")                                                         # вперёд — к «следующей», дальше по кругу — к окну
        d.keyboard.press("\r")
        d.see("Улица маяков", "Играет")
        d.keyboard.press("pgup")
        d.see(SEA_SONG)
        d.keyboard.press("\t")
        d.keyboard.press("\r")
        d.see("ИГРАЕТ", "2 из 4")
        self.away(d)
        d.click("Играет")
        d.see("3:45")
        d.keyboard.press("esc")
        d.see("Играет", hidden=["3:45"])

    def test_playing_on_the_wall(self) -> None:
        """Сад без панелей: вся плитка сразу стоит на обоях. Песни сменяют друг друга, очередь доиграла; программы не стало — нет и плитки."""
        d = self.play(settings={"shell_garden": "free"})
        self.away(d)
        d.see("Играет", SEA_SONG, "Тихая орбита", "3:45")
        x, y = self.tile(d)
        self.wait(self.covered)
        d.tang.settle()
        before, painted = len(d.tang.words), d.tang.painted
        time.sleep(2)                                                                   # каждую секунду — только время и полоса, а не вся плитка
        self.assertLess(len(d.tang.words) - before, 1000)
        self.assertLess(d.tang.painted - painted, 20_000)
        d.hand.to(x + 60, y + 60)
        d.see("Вернуться к окну")
        d.hand.to(x + 184, y + 168)
        d.see("Пробел", hidden=["Вернуться к окну"])
        d.hand.click(x + 184, y + 168)
        d.see("Пауза", hidden=["Играет"])
        d.hand.click(x + 184, y + 168)
        d.see("Играет")
        d.hand.click(x + 248, y + 168)
        d.see("Улица маяков")
        d.hand.click(x + 248, y + 168)                                                  # последняя: ни подписей, ни песни после неё
        d.see("10 station.wav", "0:12")
        d.hand.click(x + 25 + 300, y + 126)
        d.see("Очередь доиграла", timeout=20)
        d.hand.click(x + 184, y + 168)                                                  # с начала очереди
        d.see("Берег на двоих", "Играет")
        d.hand.click(x + 184, y + 168, button=2)                                        # правая кнопка — меню окна
        d.click("Закрыть")
        d.see(hidden=["Берег на двоих"])

    def test_playing_on_the_small_bar(self) -> None:
        """Верхняя полоса узкая: клетка — два знака, песню называет подсказка."""
        d = self.play(settings={"shell_garden": "macos"})
        self.away(d)
        d.tang.settle()

        def told(x: int) -> bool:
            d.hand.to(x, 14)
            time.sleep(0.9)
            return any("Море после шести — Тихая орбита" in line for line in d.tang.lines())

        x = next(x for x in range(1180, 600, -40) if told(x))
        d.hand.click(x, 14)
        d.see(SEA_SONG, "3:45")
        self.assertLess(self.tile(d)[1], 60)                                            # плитка — под полосой
        d.keyboard.press("esc")
        d.see(hidden=["3:45"])

    def test_playing_after_the_shell(self) -> None:
        """Оболочка упала и запустилась снова: свёрнутый плеер рассказывает ей о песне заново, и обложка тоже вернулась."""
        d = self.play(settings={"shell_garden": "free"})
        self.away(d)
        d.see("Играет", SEA_SONG)
        next(part for part in d.parts if getattr(part, "name", "") == "shell").stop(restart=True)
        d.tang.settle()
        d.parts.append(Module("shell"))
        d.see("Играет", SEA_SONG, "Тихая орбита", timeout=15)
        self.wait(self.covered)
        x, y = self.tile(d)
        d.hand.click(x + 184, y + 168)                                                  # и кнопки снова слушаются
        d.see("Пауза")

    def test_from_start(self) -> None:
        d = self.play()
        client = d.program
        client.call(client.open("screen"), ABI["SCREEN_OPEN"], 1240, 640, data="Письмо".encode())
        d.see("Письмо", hidden=["ИГРАЕТ"])
        d.keyboard.press("win")
        d.see("Начните печатать")
        d.keyboard.type("музы")
        d.see("приложение")
        d.keyboard.press("\r")
        d.see("ИГРАЕТ", "2 из 4")                                                       # окно вышло вперёд, песня та же
        self.assertEqual(d.programs.started, [])

    def test_settings_are_kept(self) -> None:
        d = self.start(settings={"music_volume": "40", "music_repeat": "all", "music_shuffle": "yes", "music_list": "no", "music_output": "Волна BT-07"}, begin=False)
        d.audio.plug(2, "HEADPHONES", "Волна BT-07")
        d.audio.plug(3, "HEADPHONES", "Лира")
        d.begin()
        d.see("Выберите песню", "40 %", "Волна BT-07", hidden=["Очередь ·"])
        d.show("/evo/Волны/02 Море.wav")
        d.see("ИГРАЕТ")
        self.wait(lambda: d.audio.level == 40 and d.audio.direct == 2)


if __name__ == "__main__":
    unittest.main()
