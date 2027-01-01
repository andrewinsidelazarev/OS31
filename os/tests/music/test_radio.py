"""Интернет-радио: проигрыватель SDK слушает станцию, которая работает на этом же ПК (tests/host/stations.py)."""
import base64
import struct
import threading
import time
import unittest

import aytunes
import numpy as np
from aactunes import raised
from bench import host, media, reference
from fakes import Cards
from stations import Station
from test_player import AY, CARD, CARDS, NEXT, OPEN, PAUSE, SEEK, STOP, Bench, ladder, steps, wave
from winnet import Net, Tls

ABOUT, COMING = 13, 16                                                                  # tests/modules/songs
SPEED = 4


class OnAir(Bench):
    MODULES = ("wav", "mp3", "aac", "ogg")
    speed = SPEED
    NAME, MIME = "loop.mp3", "audio/mpeg"

    def media(self) -> bytes:
        # Без заголовков LAME и ID3: в эфире их не бывает.
        return media("radio.mp3", "-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0", "-id3v2_version", "0", seconds=20)

    def setUp(self) -> None:
        self.data = self.media()
        super().setUp()
        self.nets = [Net(), Tls()]
        self.station = Station(self.data, 128, SPEED, self.MIME)
        self.addCleanup(self.station.stop)

    def audio_stop(self) -> None:
        super().audio_stop()
        for net in self.nets:
            net.stop()

    def about(self) -> dict:
        ret, text = self.app.call(self.link, ABOUT, room=1000)
        title, artist, album, kind, bitrate, art, cover = text.decode().split("\n")
        return dict(live=ret[0], seek=ret[1], length=ret[2], rate=ret[3], title=title, artist=artist, album=album, format=kind, bitrate=int(bitrate), art=art, cover=int(cover))

    def tune(self, path: str = "/live", number: int = 1, seconds: float = 8, **want) -> None:
        self.tell(OPEN, number, path=path if "://" in path else self.station.url(path))
        self.until(seconds, id=number, **(want or dict(phase="playing")))

    def sound(self) -> np.ndarray:
        return np.concatenate([np.frombuffer(piece, "<f4").reshape(-1, 2) for _, piece in self.audio.heard()])

    def unbroken(self, sound: np.ndarray) -> None:
        """Всё, что прозвучало, — один кусок эфира без единой щели: он целиком находится в записи, которую станция передаёт по кругу."""
        loop = reference(self.data * 3, self.NAME, 2)
        # Узнаём место по громкому кусочку: в записи есть и целая секунда тишины, а тишина везде одинакова.
        first = 4000 + 2048 * int(np.argmax([sound[at:at + 2048, 0].std() for at in range(4000, min(len(sound), 60000) - 2048, 2048)]))
        mark = sound[first:first + 2048, 0]
        size = 1 << int(np.ceil(np.log2(len(loop) + len(mark))))
        found = np.fft.irfft(np.fft.rfft(loop[:, 0], size) * np.conj(np.fft.rfft(mark, size)), size)[:len(loop)]
        # Делим на громкость каждого места записи: иначе для тихого куска нашлось бы не его место, а самое громкое.
        power = np.concatenate([[0], np.cumsum(loop[:, 0].astype(float) ** 2)])
        loud = np.sqrt(np.maximum(power[len(mark):] - power[:-len(mark)], 1e-6))[:len(loop) // 2]
        at = int(np.argmax(found[:len(loop) // 2] / loud)) - first
        size = min(len(sound), len(loop) - max(at, 0))
        # Первые кадры опираются на байты, которых мы не слышали: с них начинается тишина.
        self.assertGreater(size, 40000)
        self.assertLess(np.abs(sound[4000:size] - loop[at + 4000:at + size]).max(), 1e-4)


class AacRadioTest(OnAir):
    """Половина станций передаёт не MP3, а AAC."""
    NAME, MIME = "loop.aac", "audio/aacp"

    def media(self) -> bytes:
        # Без шума-заменителя: он случаен, и сверить эфир с записью было бы не с чем.
        return media("radio.aac", "-c:a", "aac", "-b:a", "128k", "-aac_pns", "0", seconds=20)

    def test_plays_without_a_gap(self) -> None:
        self.tune()
        about = self.about()
        self.assertEqual({key: about[key] for key in ("live", "seek", "length", "rate", "format")}, dict(live=1, seek=0, length=0, rate=44100, format="aac"))
        self.assertEqual((about["title"], about["artist"]), ("Море после шести", "Тихая орбита"))
        self.until(at=lambda at: at > 9000)
        self.unbroken(self.sound())

    def test_unnamed(self) -> None:
        self.station.mime = ""                                                          # сервер не сказал, что передаёт: узнаём по самим байтам
        self.tune()
        self.assertEqual(self.about()["format"], "aac")

    def test_titles_and_the_cover(self) -> None:
        self.tune()
        self.station.title, self.station.art = "Порт 47 - Медный спутник", "https://img.example/2.jpg"
        self.soon(lambda: (self.about()["title"], self.about()["artist"], self.about()["art"]) == ("Медный спутник", "Порт 47", self.station.art))


class AacUpperRadioTest(OnAir):
    """HE-AAC: в эфире лежит половина частот и вдвое меньше отсчётов, остальное дорисовывает разборщик."""
    MIME = "audio/aac"

    def media(self) -> bytes:
        return raised(media("q24000.aac", "-c:a", "aac", "-b:a", "40k", seconds=4, rate=24000, channels=1), 3, True)

    def test_plays(self) -> None:
        self.tune()
        self.assertEqual((self.about()["rate"], self.about()["format"]), (48000, "aac"))
        self.until(at=lambda at: at > 5000)
        self.assertGreater(np.abs(self.sound()[48000:]).std(), 0.02)


class OggRadioTest(OnAir):
    """Станции OGG: песни идут одна за другой, и подписи каждой едут внутри самого звука."""
    NAME, MIME = "loop.ogg", "application/ogg"
    ART = bytes(range(256)) * 20

    def media(self) -> bytes:
        block = struct.pack(">II", 3, 10) + b"image/jpeg" + struct.pack(">I", 0) + struct.pack(">4I", 300, 300, 24, 0) + struct.pack(">I", len(self.ART)) + self.ART
        make = lambda name, serial, seconds, *tags: media(name, "-c:a", "libvorbis", "-b:a", "128k", "-serial_offset", serial,
                                                          *(part for tag in tags for part in ("-metadata", tag)), seconds=seconds)
        self.pair = [make("one.ogg", "5", 9, "title=Медный спутник", "artist=Порт 47", "METADATA_BLOCK_PICTURE=" + base64.b64encode(block).decode()),
                      make("two.ogg", "6", 9, "title=Тихая орбита - Море после шести")]
        return b"".join(self.pair)

    def test_songs_follow_each_other(self) -> None:
        self.station.step = 0                                                           # настоящие станции OGG названий между кусками звука не вставляют
        self.station.begun = time.monotonic()                                           # с начала первой песни
        self.tune()
        about = self.about()
        self.assertEqual({key: about[key] for key in ("live", "seek", "length", "rate", "format")}, dict(live=1, seek=0, length=0, rate=44100, format="ogg"))
        self.soon(lambda: self.about()["cover"] == len(self.ART))
        self.assertEqual([self.about()[key] for key in ("title", "artist", "album")], ["Медный спутник", "Порт 47", "Радио «Берег»"])
        self.soon(lambda: (self.about()["title"], self.about()["artist"], self.about()["cover"]) == ("Море после шести", "Тихая орбита", 0))
        self.until(at=lambda at: at > 14000)
        self.assertEqual(len(self.audio.heard()), 1)                                    # звук при этом не прерывался
        sound = self.sound()
        wanted = np.concatenate([reference(song, "x.ogg", 2) for song in self.pair])
        # Начало песни до первой страницы, которая говорит, где мы, пропускаем: это доли секунды.
        mark = sound[2000:4000, 0]
        at = next(at for at in range(0, 200000) if np.abs(wanted[at + 2000:at + 2064, 0] - mark[:64]).max() < 1e-4 and np.abs(wanted[at + 2000:at + 4000, 0] - mark).max() < 1e-4)
        self.assertLess(at, 60000)
        size = min(len(sound), len(wanted) - at)
        self.assertGreater(size, 500000)
        self.assertLess(np.abs(sound[:size] - wanted[at:at + size]).max(), 1e-4)

    def test_unnamed_and_broken(self) -> None:
        self.station.mime = ""                                                          # сервер не сказал, что передаёт
        self.station.begun = time.monotonic()
        self.tune()
        self.assertEqual(self.about()["format"], "ogg")
        self.station.cut()                                                              # оборвалась и вернулась: песня начинается со своих первых пакетов
        self.station.begun = time.monotonic()
        self.until(20, at=lambda at: at > 20000)
        self.assertEqual(len(self.audio.heard()), 1)


class RadioTest(OnAir):
    def test_plays_without_a_gap(self) -> None:
        self.tune()
        about = self.about()
        self.assertEqual({key: about[key] for key in ("live", "seek", "length", "rate", "format", "bitrate")}, dict(live=1, seek=0, length=0, rate=44100, format="mp3", bitrate=128))
        self.assertEqual((about["title"], about["artist"], about["album"]), ("Море после шести", "Тихая орбита", "Радио «Берег»"))
        self.until(at=lambda at: at > 9000)
        self.unbroken(self.sound())
        self.assertEqual(self.station.lines[0]["Icy-MetaData"], "1")
        self.assertEqual(self.station.lines[0]["User-Agent"], "OS31")
        self.assertEqual(self.station.asked, ["/live"])
        self.tell(SEEK, 1000)                                                           # перемотки нет: ничего не случится
        self.assertEqual(self.state()["phase"], "playing")

    def test_titles_follow_the_song(self) -> None:
        self.tune()
        self.station.title = "Порт 47 - Медный спутник - живьём, '97"
        self.soon(lambda: self.about()["title"] == "Медный спутник - живьём, '97" and self.about()["artist"] == "Порт 47")
        self.station.title = "Кино - Звезда по имени Солнце".encode("cp1251")
        self.soon(lambda: self.about()["title"] == "Звезда по имени Солнце")
        self.station.title = "Новости"
        self.soon(lambda: (self.about()["title"], self.about()["artist"]) == ("Новости", ""))
        self.station.title = " - "
        self.soon(lambda: (self.about()["title"], self.about()["artist"]) == ("", ""))
        self.assertEqual(len(self.audio.heard()), 1)                                    # звук при этом не прерывался

    def test_address_of_the_cover(self) -> None:
        self.station.art = "http://img.example/covers/l/24609.JPG?big=1"
        self.tune()
        self.soon(lambda: self.about()["art"] == self.station.art)
        for other in ("https://radio.example/", "", "/covers/1.jpg"):                   # чаще там адрес сайта: это не картинка
            self.station.art = other
            self.soon(lambda: self.about()["art"] == "")
            self.station.art = "https://img.example/2.webp"
            self.soon(lambda: self.about()["art"] == self.station.art)

    def test_kinds_of_servers(self) -> None:
        link = self.station.url()
        self.station.answers = {
            "/moved": (302, {"Location": "/live"}, b""),
            "/list.m3u": (200, {"Content-Type": "audio/x-mpegurl; charset=utf-8"}, f"#EXTM3U\n#EXTINF:-1,Берег\n{link}\n".encode()),
            "/list.pls": (200, {"Content-Type": "audio/x-scpls"}, f"[playlist]\nFile1={link}\nTitle1=Берег\n".encode()),
        }
        for number, path in enumerate(("/chunked", "/old", "/moved", "/list.m3u", "/list.pls"), 1):
            self.tune(path, number)
            self.until(at=lambda at: at > 2000)
        self.unbroken(self.sound()[-60000:])
        self.station.mime = ""                                                          # старые серверы вид данных не называют
        self.tune("/live", 9)

    def test_secure_station(self) -> None:
        self.nets[1].names = {"radio.test": self.station.port}
        self.tune("https://radio.test:8443/live")
        self.assertEqual((len(self.nets[1].sockets), len(self.nets[0].sockets)), (1, 0))
        self.assertEqual(self.station.lines[0]["Host"], "radio.test:8443")

    def test_faults(self) -> None:
        self.station.answers = {
            "/gone": (404, {}, b"no"),
            "/closed": (403, {}, b"no"),
            "/page": (200, {"Content-Type": "text/html"}, b"<html>"),
            "/hls": (200, {"Content-Type": "application/vnd.apple.mpegurl"}, b"#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\nhttp://x/1.ts\n"),
            "/round": (302, {"Location": "/round"}, b""),
        }
        for number, (path, why) in enumerate({"/gone": "NOT_FOUND", "/closed": "DENIED", "/page": "BAD_VALUE", "/hls": "NO_OPERATION", "/round": "NOT_FOUND", "http://nobody.test/": "IO"}.items(), 1):
            self.tune(path, number, phase="failed")
            self.assertEqual(self.state()["why"], "OS_E_" + why, path)
        self.tune(number=20)                                                            # и после всего этого станция играет

    def test_connection_breaks(self) -> None:
        """Соединение оборвалось: пока хватает запаса, этого не слышно; байты с новой связи идут в ту же песню."""
        self.tune()
        self.until(at=lambda at: at > 1500)
        self.station.cut()
        self.soon(lambda: len(self.station.asked) == 2)
        at = self.state()["at"]
        self.until(12, at=lambda now: now > at + 8000, phase="playing")
        self.assertEqual(self.state()["id"], 1)
        self.assertEqual(self.formats.faults(), 0)

    def test_silence_on_the_line(self) -> None:
        """Станция замолчала — звук стоит, а не идёт клочками. Заговорила — играет дальше сама."""
        self.tune()
        self.until(at=lambda at: at > 1500)
        self.station.silent = True
        self.until(phase="opening")
        at = self.state()["at"]
        time.sleep(0.5)
        self.assertEqual((self.state()["phase"], self.state()["at"]), ("opening", at))
        self.station.begun += 1.0                                                       # за это время станция ничего не передала
        self.station.silent = False
        self.until(phase="playing", at=lambda now: now > at + 2000)

    def test_pause_leaves_the_air(self) -> None:
        self.tune()
        self.until(at=lambda at: at > 1500)
        self.tell(PAUSE, 1)
        self.until(phase="paused")
        self.soon(lambda: not self.nets[0].sockets)                                     # станцию мы больше не слушаем
        at = self.state()["at"]
        time.sleep(0.3)
        self.assertEqual(self.state()["at"], at)
        self.tell(PAUSE, 0)
        self.until(phase="playing")
        self.assertEqual(self.station.asked, ["/live", "/live"])
        self.tell(PAUSE, 1)
        self.until(phase="paused")
        self.tell(STOP)
        self.until(phase="nothing")

    def test_does_not_wait_for_a_silent_server(self) -> None:
        """Станция не отвечает — это не мешает включить другую музыку сразу же."""
        self.station.silent = True
        self.tell(OPEN, 1, path=self.station.url())
        self.soon(lambda: self.station.asked)
        self.assertEqual(self.state()["phase"], "opening")
        song = self.put("a.mp3", media("a.mp3", "-c:a", "libmp3lame", "-b:a", "128k", seconds=3))
        begun = time.time()
        self.tell(OPEN, 2, path=song)
        self.until(phase="playing", id=2)
        self.assertLess(time.time() - begun, 5.0)                                       # станцию ждали бы вдвое дольше; на занятом ПК и песня начинается не сразу
        self.tell(PAUSE, 0)
        self.soon(lambda: not self.nets[0].sockets)

    def test_station_after_a_song(self) -> None:
        song = self.put("a.mp3", media("a.mp3", "-c:a", "libmp3lame", "-b:a", "128k", seconds=3))
        self.tell(OPEN, 1, path=song)
        self.tell(NEXT, 2, path=self.station.url())
        self.until(id=2, phase="playing")
        self.tell(NEXT, 3, path=song)                                                   # у станции конца нет: следующей не дождаться
        time.sleep(0.3)
        self.assertEqual(self.state()["id"], 2)
        rate, first = self.audio.heard()[0]
        self.assertAlmostEqual(len(first) / 8 / rate, 3, delta=0.1)                     # песня дозвучала до конца

    def again(self) -> bool:
        try:
            self.link = self.app.open("test.songs")
        except host.OsError:                                                            # модуль ещё запускается
            return False
        return True

    def test_service_forgets_listeners(self) -> None:
        """Программа исчезла посреди эфира — служба форматов отпускает и песню, и модуль."""
        self.tune()
        self.songs.stop()
        self.songs = host.Module("songs", folder=host.HERE.parent / "modules" / "songs")
        self.soon(self.again)
        self.tune()                                                                     # тот же модуль свободен и берёт следующую работу
        self.assertEqual(self.runner.started, ["mp3"])


class LinkTest(Bench):
    """По ссылке лежит не станция, а файл: он скачивается в память и играет, как песня с диска. На диски при этом ничего не пишется."""
    MODULES = ("wav", "mp3", "ogg", "ay")
    speed = SPEED
    about, tune = OnAir.about, OnAir.tune

    def setUp(self) -> None:
        super().setUp()
        self.nets = [Net(), Tls()]
        self.station = Station(bytes(4000), 128, SPEED)
        self.addCleanup(self.station.stop)

    def audio_stop(self) -> None:
        super().audio_stop()
        for net in self.nets:
            net.stop()

    def same(self, link: str, name: str, data: bytes) -> dict:
        """Песня по ссылке звучит отсчёт в отсчёт так же, как с диска. Ответ — что о ней известно."""
        found = []
        for number, path in enumerate((self.put(name, data), link), 1):
            self.audio.opened.clear()
            self.tell(OPEN, number, path=path)
            self.until(phase="playing", id=number, at=lambda at: at > 700)
            found.append((self.about(), self.audio.heard()[-1][1][:40000]))
            self.tell(STOP)
            self.until(phase="nothing")
        self.assertEqual(found[0][0] | {"title": "", "artist": ""}, found[1][0] | {"title": "", "artist": ""})
        self.assertGreaterEqual(len(found[0][1]), 40000)
        self.assertEqual(found[0][1], found[1][1])
        return found[1][0]

    def test_chip_song(self) -> None:
        """Так отвечает zxart.ee: вид данных не назван, имя файла — в отдельной строке."""
        song = aytunes.pt3(3)
        link = self.station.file("/file/id:60891/filename:x_%282015%29.pt3", song, "nq - synchronization (2015).pt3")
        before = set(self.files.files)
        about = self.same(link, "a.pt3", song)
        self.assertEqual((about["live"], about["seek"], about["format"]), (0, 1, "pt3"))
        self.assertGreater(about["length"], 1000)
        self.assertEqual(self.station.asked, ["/file/id:60891/filename:x_%282015%29.pt3"])
        self.assertEqual(set(self.files.files) - before, {"/evo/a.pt3"})                # её положила сама проверка
        self.tell(OPEN, 9, 0, 1000, path=link)                                          # сразу с нужного места
        self.until(phase="playing", id=9, at=lambda at: at > 1100)
        self.tell(SEEK, 200)
        self.until(at=lambda at: 200 < at < 900, phase="playing")

    def test_known_only_by_the_name(self) -> None:
        """У старых форматов в начале файла нет приметы: узнать их можно только по имени — из ответа сервера или из самой ссылки."""
        song = aytunes.stc(3)
        self.station.file("/get?id=5", song, "a; b.STC", "text/plain")
        self.station.answers["/coded"] = (200, {"Content-Length": len(song), "Content-Disposition": "attachment; filename=x; filename*=UTF-8''%D0%9F%D0%B5%D1%81%D0%BD%D1%8F.stc"}, song)
        self.station.file("/music/My%20Song.stc?x=1", song)
        self.station.answers["/moved/Song.stc"] = (302, {"Location": "/store/77"}, b"")  # там, куда послали, имени уже нет
        self.station.file("/store/77", song)
        for path in ("/get?id=5", "/coded", "/music/My%20Song.stc?x=1", "/moved/Song.stc"):
            self.assertEqual(self.same(self.station.url(path), "a.stc", song)["format"], "stc", path)

    def test_recorded(self) -> None:
        """Записанный звук раньше играл как станция — по кругу. Теперь у него есть конец."""
        for number, (name, mime, *codec) in enumerate((("a.mp3", "audio/mpeg", "-c:a", "libmp3lame", "-b:a", "128k"), ("a.ogg", "audio/ogg", "-c:a", "libvorbis", "-b:a", "128k")), 1):
            data = media(name, *codec, seconds=3)
            link = self.station.file(f"/{name}", data, mime=mime)
            self.tell(OPEN, number, path=link)
            self.until(phase="playing", id=number)
            about = self.about()
            self.assertEqual((about["live"], about["seek"], about["format"]), (0, 1, name[2:]))
            self.assertAlmostEqual(about["length"], 3000, delta=60)
            self.assertEqual(self.until(phase="ended")["id"], number)
            time.sleep(0.3)
            self.assertEqual((self.state()["phase"], self.station.asked), ("ended", ["/a.mp3", "/a.ogg"][:number]))
            self.assertAlmostEqual(len(self.audio.heard()[-1][1]) / 8 / 44100, 3, delta=0.06)
        self.tell(PAUSE, 0)                                                             # «играть» после конца — с начала, и второй раз не качаем
        self.until(phase="playing", at=lambda at: 0 < at < 2000)
        self.assertEqual(len(self.station.asked), 2)

    def test_next_without_silence(self) -> None:
        """Следующая песня качается, пока звучит эта: между ними ни одного лишнего отсчёта."""
        first, second = ladder(3), ladder(3, 500_000)
        links = [self.station.file(f"/{name}.wav", wave(song), mime="audio/x-wav") for name, song in (("a", first), ("b", second))]
        self.tell(OPEN, 1, path=links[0])
        self.tell(NEXT, 2, path=links[1])
        self.until(phase="ended", id=2)
        (_, sound), = self.heard()
        self.assertTrue(np.array_equal(sound, np.concatenate([first, second])))
        self.assertEqual((self.station.asked, len(self.audio.opened)), (["/a.wav", "/b.wav"], 1))

    def test_next_changes_its_mind(self) -> None:
        """Наперёд скачана одна песня, а дальше велели играть другую; а потом следующей оказалась станция."""
        songs = [self.station.file(f"/{name}.wav", wave(ladder(2, first)), mime="audio/x-wav") for name, first in (("a", 0), ("b", 100_000), ("c", 200_000))]
        self.tell(OPEN, 1, path=songs[0])
        self.tell(NEXT, 2, path=songs[1])
        self.soon(lambda: "/b.wav" in self.station.asked)
        self.tell(NEXT, 3, path=songs[2])
        self.until(id=3, phase="playing")
        self.station.data = media("radio.mp3", "-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0", "-id3v2_version", "0", seconds=20)
        self.tell(NEXT, 4, path=self.station.url("/live.mp3"))                          # адрес похож на файл, а это станция
        self.station.answers["/live.mp3"] = lambda who: self.station.air(who)
        self.until(12, id=4, phase="playing")
        self.assertEqual(self.about()["live"], 1)

    def test_breaks_and_goes_on(self) -> None:
        """Связь оборвалась посреди файла: просим остаток. Сервер так не умеет — берём всё сначала, а лишнее пропускаем."""
        song = wave(ladder(3))
        half = len(song) // 2
        ranges = []

        def answer(able: bool):
            def give(who) -> tuple:
                ranges.append(who.headers.get("Range"))
                lines = {"Content-Type": "audio/wav", "Content-Length": len(song)}
                if not ranges[-1]:
                    return 200, lines, song[:half]                                      # обещал всё, а прислал половину
                if not able:
                    return 200, lines, song
                begin = int(ranges[-1].removeprefix("bytes=").rstrip("-"))
                return 206, lines | {"Content-Length": len(song) - begin}, song[begin:]
            return give

        for number, able in enumerate((True, False), 1):
            ranges.clear()
            self.station.answers["/a.wav"] = answer(able)
            self.tell(OPEN, number, path=self.station.url("/a.wav"))
            self.until(12, phase="ended", id=number)
            self.assertEqual(ranges, [None, f"bytes={half}-"])
            self.assertTrue(np.array_equal(self.heard()[-1][1], ladder(3)))

    def test_late_answer(self) -> None:
        """Ссылку спросили наперёд, а сервер ответил, когда песня уже кончилась, и там оказался эфир: он играет, а не вечно «загружается»."""
        self.station.data = media("radio.mp3", "-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0", "-id3v2_version", "0", seconds=20)

        def slowly(who) -> None:
            if self.station.asked.count("/late.mp3") == 1:
                time.sleep(4)
            self.station.air(who)
        self.station.answers["/late.mp3"] = slowly
        self.tell(OPEN, 1, path=self.station.file("/a.wav", wave(ladder(2)), mime="audio/x-wav"))
        self.tell(NEXT, 2, path=self.station.url("/late.mp3"))
        self.until(phase="opening", id=2)
        self.until(15, id=2, phase="playing")
        self.assertEqual((self.about()["live"], self.station.asked.count("/late.mp3")), (1, 2))

    def test_does_not_fit(self) -> None:
        """Файл больше, чем можно взять в память: играет на ходу, но станцией его не считают, и конец у него есть."""
        data = media("a.mp3", "-c:a", "libmp3lame", "-b:a", "128k", seconds=6) + bytes(33 << 20)
        self.tell(OPEN, 1, path=self.station.file("/mix.mp3", data, mime="audio/mpeg"))
        self.until(20, phase="playing", at=lambda at: at > 500)
        about = self.about()
        self.assertEqual((about["live"], about["seek"], about["format"]), (0, 0, "mp3"))
        self.tell(PAUSE, 1)
        at = self.until(phase="paused")["at"]
        time.sleep(0.3)
        self.assertEqual(self.state()["at"], at)
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda now: now > at + 300)                      # с того же места, а не с начала
        self.until(40, phase="ended")
        self.assertEqual(self.station.asked, ["/mix.mp3"])
        self.assertEqual(len(self.audio.heard()), 1)

    def test_pause_while_it_comes(self) -> None:
        go = threading.Event()
        song = wave(ladder(2))

        def slow(who) -> tuple:
            who.wfile.write(f"HTTP/1.1 200 OK\r\nContent-Length: {len(song)}\r\n\r\n".encode() + song[:-(-len(song) // 4)])
            go.wait(20)
            who.wfile.write(song[-(-len(song) // 4):])
            raise OSError                                                               # всё уже сказано

        self.addCleanup(go.set)
        self.station.answers["/a.wav"] = slow
        self.tell(OPEN, 1, path=self.station.url("/a.wav"))
        self.soon(lambda: list(self.app.call(self.link, COMING)[0][:2]) == [2, 250])    # файл, и четверть его уже здесь
        self.assertEqual(self.state()["phase"], "opening")
        self.tell(PAUSE, 1)
        self.until(phase="paused")
        self.soon(lambda: not self.nets[0].sockets)
        go.set()
        self.tell(PAUSE, 0)
        self.until(phase="ended")
        self.assertTrue(np.array_equal(self.heard()[-1][1], ladder(2)))

    def test_faults(self) -> None:
        links = {
            self.station.url("/gone.pt3"): "NOT_FOUND",
            self.station.file("/a.zip", b"PK\3\4" + bytes(5000)): "BAD_VALUE",
            self.station.file("/empty.pt3", b""): "BAD_VALUE",
            self.station.file("/broken.wav", b"RIFF" + bytes(4) + b"WAVEfmt " + bytes(3000)): "BAD_VALUE",
            self.station.file("/page.pt3", b"<html>" + b"x" * 5000, mime="text/html"): "BAD_VALUE",
        }
        self.station.answers["/gone.pt3"] = (404, {}, b"no")
        for number, (link, why) in enumerate(links.items(), 1):
            self.tell(OPEN, number, path=link)
            self.until(12, phase="failed", id=number)
            self.assertEqual(self.state()["why"], "OS_E_" + why, link)
        song = self.station.file("/a.wav", wave(ladder(1)))
        self.tell(OPEN, 20, path=song)
        self.tell(NEXT, 21, path=self.station.url("/gone.pt3"))                         # отказ следующей слышен, когда доиграет нынешняя
        self.until(phase="failed", id=21)
        self.assertEqual(len(self.heard()[-1][1]), 44100)

    def test_card(self) -> None:
        """Музыку микросхем по ссылке играет карта Evo. Карту запретили — песня продолжается звуком, и второй раз её не качают."""
        cards = Cards(AY, self.speed)
        self.addCleanup(cards.stop)
        self.tell(CARDS, AY)
        self.tell(OPEN, 1, path=self.station.file("/a.psg", steps(12)))
        self.until(phase="playing", at=lambda at: at > 1000)
        self.assertEqual(self.app.call(self.link, CARD)[0][0], AY)
        at = self.state()["at"]
        self.tell(CARDS, 0)
        self.until(phase="playing", at=lambda now: now > at + 500)
        self.assertEqual((self.app.call(self.link, CARD)[0][0], len(self.audio.opened), self.station.asked), (0, 1, ["/a.psg"]))
        self.assertLess(self.state()["at"], at + 6000)


if __name__ == "__main__":
    unittest.main()
