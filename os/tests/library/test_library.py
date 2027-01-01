"""Служба library: настоящие диски FAT, настоящие files и formats, а песни — маленькие WAV с подписями."""
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "files"), str(HERE.parent / "host")]

import formatbench                                                                      # noqa: E402
import host                                                                             # noqa: E402
import images                                                                           # noqa: E402
from bench import ALL_RIGHTS, E, FilesTest                                              # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import ABI, Client, Module, OsError                                           # noqa: E402

L = {name[8:]: value for name, value in ABI.items() if name.startswith("LIBRARY_")}


def song(seconds: float = 1, **tags) -> bytes:
    """WAV: 8000 Гц, один канал; подписи — в LIST INFO."""
    pairs = {"title": b"INAM", "artist": b"IART", "album": b"IPRD", "year": b"ICRD"}
    words = b"".join(pairs[name] + struct.pack("<I", len(text.encode()) + 1) + text.encode() + bytes(1 + (len(text.encode()) + 1) % 2) for name, text in tags.items())
    sound = bytes(int(seconds * 8000) * 2)
    body = b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, 8000, 16000, 2, 16) + (b"LIST" + struct.pack("<I", 4 + len(words)) + b"INFO" + words if words else b"") + b"data" + struct.pack("<I", len(sound)) + sound
    return b"RIFF" + struct.pack("<I", len(body)) + body


class Listener(Client):
    """Программа, которой нужен список."""

    def __init__(self, rights: str = "files", name: str = "music") -> None:
        super().__init__(name, host.PROGRAM, rights)
        self.link = self.open("library")

    def do(self, name: str, *args, **more):
        return self.call(self.link, L[name], *args, **more)

    def state(self, kind: str = "") -> dict:
        ret, _ = self.do("STATE", L[kind] if kind else 0)
        return dict(count=ret[0], doing=ret[1], change=ret[2], unread=ret[3])

    def find(self, kind: str = "MUSIC", what: str = "ITEMS", words: str = "", inside: tuple | None = None, order: str = "BY_NAME", room: int = 4096) -> list[dict]:
        where, key = (L[inside[0]], inside[1]) if inside else (0, "")
        ret, _ = self.do("FIND", L[kind], L[what], L[order], where, data=words.encode() + b"\0" + key.encode())
        number, count, rows, at = ret[0], ret[1], [], 0
        while len(rows) < count:
            back, data = self.do("ROWS", number, at, room=room)
            place = 0
            while place < len(data):
                size, sort, flags, many, length, modified, low, high = struct.unpack_from("<HBBIIIII", data, place)
                texts = [text.decode() for text in data[place + 24:place + size].split(b"\0")]
                rows.append(dict(zip(("path", "key", "title", "artist", "album", "year"), texts), kind=sort, unread=bool(flags & L["UNREAD"]), count=many, length=length, modified=modified,
                                 size=low | high << 32))
                place += size
            at = back[0]
            assert at or len(rows) == count, (len(rows), count)
        self.do("CLOSE", number)
        return rows


class LibraryTest(FilesTest):
    MODULES = ("wav", "png")

    def setUp(self) -> None:
        super().setUp()
        self.formats = self.library = None
        self.runner = formatbench.Runner(*self.MODULES)
        self.people = []

    def tearDown(self) -> None:
        for one in self.people:
            one.stop()
        for one in (self.library, self.formats):
            if one:
                self.assertEqual(one.faults(), 0, host.journal())
                one.stop()
        self.assertEqual(self.runner.stop(), 0, host.journal())
        super().tearDown()

    def card(self, tree: dict, name: str = "usb", label: str = "", modules: bool = True):
        tree = {**tree, "SYSTEM31": {**(formatbench.tree(*self.MODULES)["SYSTEM31"] if modules else {}), **tree.get("SYSTEM31", {})}}
        return self.insert(images.make("fat32", tree, label=label), name)

    def begin(self, **more) -> Listener:
        self.formats = self.formats or Module("formats")
        self.library = Module("library")
        return self.person(**more)

    def person(self, **more) -> Listener:
        self.people.append(Listener(**more))
        return self.people[-1]

    def until(self, look, what: str, seconds: float = 20):
        end = time.time() + seconds
        while time.time() < end:
            if got := look():
                return got
            time.sleep(0.01)
        self.fail(f"не дождались: {what}; {host.journal()[-6:]}")

    def quiet(self, app: Listener) -> None:
        """Диски обойдены, подписи прочитаны."""
        self.until(lambda: app.state()["change"] > 0 and app.state()["doing"] == 0 and app.state()["unread"] == 0, "конец обхода")

    def titles(self, rows: list) -> list:
        return [row["title"] for row in rows]

    TREE = {
        "Music": {
            "Rain": {"10 last.wav": song(2, title="Последняя", artist="Лужа", album="Дождь", year="1991"), "2 first.wav": song(1, title="Первая", artist="Лужа", album="Дождь", year="1991")},
            "Mix": {"a.wav": song(1.2, title="Same", artist="One", album="Hits"), "b.wav": song(1, title="other", artist="Two", album="Hits")},
            "Best": {"z.wav": song(3, title="Zero", artist="One", album="Hits")},
            "noise.wav": song(1), "broken.wav": b"RIFF, but not really",
        },
        "Photo": {"Trip": {"2.png": b"x" * 10, "10.png": b"x" * 20}, "cover.png": b"x"},
        "Books": {"read me.TXT": b"hi", "style.css": b"no"},
        "Films": {"film.avi": b"x"},
        "Games": {"Tetris.app": {"program.elf": b"x", "picture.png": b"x"}, "Rtype.spg": b"x", "boot.$C": b"x"},
        "SYSTEM31": {"WALLPAPERS": {"wall.png": b"x"}},
        "SYSTEM": {"CACHE": {"MUSIC": {"copy.mp3": b"x"}}},
        ".hidden": {"h.wav": song()},
        "other.bin": b"x",
    }

    def test_cache_moves(self) -> None:
        """Человек выбрал для системного кэша другой диск: список переезжает туда."""
        settings = Settings()
        self.addCleanup(settings.stop)
        for name in ("card", "usb"):
            self.card({"M": {f"{name}.wav": song()}, "SYSTEM31": {"CACHE": {}}}, name, modules=name == "card")
        app = self.begin()
        app.find()
        there = lambda name: "library.txt" in self.app.list(f"/{name}/SYSTEM31/CACHE")  # noqa: E731
        self.until(lambda: there("card"), "кэш записан")
        settings.put("programs.cache", "usb")
        self.card({"new.wav": song(title="Новая")}, "sd", modules=False)
        self.until(lambda: len(app.find()) == 3 and there("usb") and not there("card"), "кэш переехал", 30)

    def test_everything(self) -> None:
        self.card(self.TREE)
        app = self.begin()
        app.find()                                                                      # с этого и начинается обход
        self.quiet(app)
        songs = app.find()
        self.assertEqual(self.titles(songs), ["broken.wav", "noise.wav", "other", "Same", "Zero", "Первая", "Последняя"])
        self.assertEqual(songs[5], dict(path="/usb/Music/Rain/2 first.wav", key="", title="Первая", artist="Лужа", album="Дождь", year="1991", kind=L["MUSIC"], unread=False, count=1, length=1,
                                        modified=songs[5]["modified"], size=len(self.TREE["Music"]["Rain"]["2 first.wav"])))
        self.assertGreater(songs[5]["modified"], 0)

        artists = app.find(what="ARTISTS")
        self.assertEqual([(row["title"], row["count"]) for row in artists], [("One", 2), ("Two", 1), ("Лужа", 2), ("", 2)])
        self.assertEqual(self.titles(app.find(inside=("ARTISTS", artists[0]["key"]))), ["Zero", "Same"])   # по альбомам: папка Best раньше Mix

        albums = app.find(what="ALBUMS")                                                # одинаковые имена в разных папках — разные альбомы
        self.assertEqual([(row["title"], row["artist"], row["count"], row["length"]) for row in albums], [("Hits", "One", 1, 3), ("Hits", "", 2, 2), ("Дождь", "Лужа", 2, 3), ("", "", 2, 1)])
        rain = app.find(inside=("ALBUMS", albums[2]["key"]))
        self.assertEqual([row["path"].rsplit("/", 1)[1] for row in rain], ["2 first.wav", "10 last.wav"])  # как задумано, а не по алфавиту
        self.assertEqual(albums[2]["path"], "/usb/Music/Rain/2 first.wav")

        folders = app.find(what="FOLDERS")
        self.assertEqual([(row["title"], row["key"], row["count"]) for row in folders], [("Best", "/usb/Music/Best", 1), ("Mix", "/usb/Music/Mix", 2), ("Music", "/usb/Music", 2), ("Rain", "/usb/Music/Rain", 2)])

        self.assertEqual(self.titles(app.find("PICTURES")), ["2.png", "10.png", "cover.png"])
        self.assertEqual(self.titles(app.find("PICTURES", "FOLDERS")), ["Photo", "Trip"])
        self.assertEqual(self.titles(app.find("DOCUMENTS")), ["read me.TXT"])
        self.assertEqual(self.titles(app.find("VIDEO")), ["film.avi"])
        self.assertEqual(self.titles(app.find("PROGRAMS")), ["boot.$C", "Rtype.spg", "Tetris.app"])
        self.assertEqual((app.state()["count"], app.state("MUSIC")["count"]), (7 + 3 + 1 + 1 + 3, 7))
        self.assertEqual([(row["title"], row["key"], row["count"]) for row in app.find("PROGRAMS", "SYSTEMS")], [("evo", "evo", 2), ("os31", "os31", 1)])
        for what in ("THEMES", "GENRES", "SYSTEMS"):                                     # у песен категорий программ не бывает
            self.refuse("BAD_VALUE", app.find, "MUSIC", what)

        self.assertEqual(self.titles(app.find(words="ЛУЖА")), ["Первая", "Последняя"])   # ищут и по исполнителю, и без разницы, большие ли буквы
        self.assertEqual(self.titles(app.find(words="hits one")), ["Same", "Zero"])
        self.assertEqual(self.titles(app.find(what="ALBUMS", words="дож")), ["Дождь"])
        self.assertEqual(app.find(words="nothing"), [])
        self.assertEqual(app.find(room=300), songs)                                      # по строке за раз — то же самое

    def test_cards_come_and_go(self) -> None:
        self.card({"a.wav": song(title="A")}, "usb")
        app = self.begin()
        port = app.port()
        app.do("WATCH", give=port)
        self.quiet(app)
        self.assertEqual(self.titles(app.find()), ["A"])
        while app.receive(port, 50):
            pass
        self.card({"b.wav": song(title="B")}, "sd", modules=False)
        self.until(lambda: self.titles(app.find()) == ["A", "B"], "вторая карта", 30)
        event, _ = app.receive(port, 5000)
        self.assertEqual(event.code, L["EV_CHANGED"])
        self.detach("sd")
        self.until(lambda: self.titles(app.find()) == ["A"], "карту вынули")
        disk = self.card({"c.wav": song(title="C")}, "sd", label="OTHER", modules=False)     # другая карта в том же гнезде
        self.until(lambda: self.titles(app.find()) == ["A", "C"], "другая карта", 30)
        self.assertTrue(disk)

    def test_cache(self) -> None:
        """Папка SYSTEM31/CACHE есть: после перезапуска список готов сразу, а подписи не читаются второй раз."""
        self.card({"M": {f"{n}.wav": song(title=f"Песня {n}", artist="Я") for n in range(12)}, "SYSTEM31": {"CACHE": {"keep.txt": b"mine"}}})
        app = self.begin()
        app.find()
        self.quiet(app)
        self.until(lambda: "library.txt" in self.app.list("/usb/SYSTEM31/CACHE"), "кэш записан")
        self.assertIn("Песня 11", self.app.get("/usb/SYSTEM31/CACHE/library.txt").decode())
        self.library.stop(restart=True)
        self.app.put("/usb/M/new.wav", song(title="Новая"))
        self.app.remove("/usb/M/3.wav")
        started = len(self.runner.started)
        app = self.begin()
        app.find()
        self.until(lambda: app.state("MUSIC")["count"] >= 11, "список из кэша", 3)
        self.until(lambda: "Новая" in self.titles(app.find()) and "Песня 3" not in self.titles(app.find()), "что изменилось")
        self.quiet(app)
        self.assertEqual(len(app.find()), 12)
        self.assertLessEqual(len(self.runner.started) - started, 1)
        self.assertEqual(self.app.get("/usb/SYSTEM31/CACHE/keep.txt"), b"mine")
        self.library.stop(restart=True)
        self.app.put("/usb/SYSTEM31/CACHE/library.txt", b"library 2\nv\tusb\n")             # испорчен — обойдём заново
        app = self.begin()
        app.find()
        self.quiet(app)
        self.assertEqual(len(app.find()), 12)

    def test_no_cache_folder(self) -> None:
        """Папку сама служба не создаёт: молча на диски ОС ничего не пишет."""
        self.card({"a.wav": song(title="A")})
        before = self.app.walk("/usb")
        app = self.begin()
        app.find()
        self.quiet(app)
        self.assertEqual(self.app.walk("/usb"), before)

    def test_refusals(self) -> None:
        self.card({"a.wav": song()})
        app = self.begin()
        for args in ((0, 0), (7, 0), (L["PLAYLISTS"], L["ARTISTS"]), (L["MUSIC"], L["TYPES"] + 1), (L["MUSIC"], 0, 2), (L["PICTURES"], L["ARTISTS"]), (L["PICTURES"], 0, 0, L["ALBUMS"])):
            self.assertEqual(self.why(app.do, "FIND", *args), "OS_E_BAD_VALUE", args)
        self.assertEqual(self.why(app.do, "ROWS", 77, 0, room=100), "OS_E_NOT_FOUND")
        self.assertEqual(self.why(app.do, "CLOSE", 77), "OS_E_NOT_FOUND")
        self.assertEqual(self.why(app.do, "WATCH"), "OS_E_BAD_VALUE")
        self.assertEqual(self.why(app.do, "FIND", 1, data=b"x" * 5000), "OS_E_TOO_BIG")
        self.assertEqual(self.why(self.person(rights="", name="spy").do, "STATE"), "OS_E_DENIED")
        for _ in range(8):
            app.do("FIND", L["MUSIC"])
        self.assertEqual(self.why(app.do, "FIND", L["MUSIC"]), "OS_E_FULL")
        app.stop()
        self.people.remove(app)
        self.quiet(self.person())

    def why(self, function, *args, **more) -> str:
        with self.assertRaises(OsError) as caught:
            function(*args, **more)
        return host.ERRORS[caught.exception.status]

    def test_many(self) -> None:
        """Пять тысяч картинок: спросить и получить — доли секунды, и память не растёт от вопроса к вопросу."""
        self.card({f"d{d}": {f"p{n}.png": b"" for n in range(250)} for d in range(20)})
        app = self.begin()
        app.find()
        self.quiet(app)
        started = time.time()
        rows = app.find("PICTURES", room=65536)
        self.assertEqual((len(rows), rows[0]["title"], rows[-1]["path"]), (5000, "p0.png", "/usb/d19/p249.png"))
        self.assertLess(time.time() - started, 3)
        before = self.library.memory()
        for _ in range(5):
            app.find("PICTURES", words="p24", room=65536)
        self.assertEqual(self.library.memory(), before)

    # ---- Диски библиотеки ----

    def test_disks(self) -> None:
        """/media, /pictures, /documents, /programs: разделы, группы и ссылки на настоящие файлы."""
        self.card(self.TREE)
        app = self.begin()
        app.find()
        self.quiet(app)
        names = lambda path: list(self.app.list(path))                                  # noqa: E731
        time.sleep(1.1)                                                                 # готовый список живёт секунду, а подписи прочитаны только что
        self.assertEqual([name for name, about in self.app.volumes().items() if about["flags"] & 8], ["media", "pictures", "documents", "programs"])
        self.assertEqual(names("/media"), ["Music", "Video"])
        self.assertEqual(names("/media/Music"), ["Artists", "Albums", "Songs", "Playlists", "Recent", "Folders", "Types"])
        self.assertEqual(names("/media/Music/Songs"), ["broken.wav", "noise.wav", "One - Same.wav", "One - Zero.wav", "Two - other.wav", "Лужа - Первая.wav", "Лужа - Последняя.wav"])
        self.assertEqual(names("/media/Music/Artists"), ["One", "Two", "Лужа", "Unknown"])
        self.assertEqual(names("/media/Music/Artists/One"), ["Same.wav", "Zero.wav"])
        self.assertEqual(names("/media/Music/Albums"), ["Hits", "One - Hits", "Лужа - Дождь", "Unknown"])
        self.assertEqual(names("/media/Music/Albums/Лужа - Дождь"), ["2 first.wav", "10 last.wav"])
        self.assertEqual(names("/media/Music/Albums/Unknown"), ["broken.wav", "noise.wav"])
        self.assertEqual(names("/media/Music/Folders"), ["Best", "Mix", "Music", "Rain"])
        self.assertEqual(names("/media/Music/Folders/Mix"), ["a.wav", "b.wav"])
        self.assertEqual(sorted(names("/media/Music/Recent")), sorted(names("/media/Music/Songs")))
        self.assertEqual(names("/media/Video/All"), ["film.avi"])
        self.assertEqual(names("/pictures"), ["All", "Recent", "Folders", "Types"])
        self.assertEqual((names("/media/Music/Types"), names("/pictures/Types"), names("/documents/Types")), (["WAV"], ["PNG"], ["TXT"]))
        self.assertEqual(names("/media/Music/Types/WAV"), names("/media/Music/Songs"))   # одни имена, хотя файлы из разных папок
        self.assertEqual(names("/programs/Types"), ["$C", "APP", "SPG"])
        self.assertEqual(names("/programs/Types/APP"), ["Tetris.app"])
        self.assertEqual(names("/pictures/All"), ["2.png", "10.png", "cover.png"])
        self.assertEqual(names("/documents/All"), ["read me.TXT"])
        self.assertEqual((names("/programs/OS31"), names("/programs/Evo")), (["Tetris.app"], ["boot.$C", "Rtype.spg"]))
        first = "/media/Music/Songs/Лужа - Первая.wav"
        self.assertEqual(self.app.real(first), "/usb/Music/Rain/2 first.wav")
        self.assertEqual(self.app.get(first), self.TREE["Music"]["Rain"]["2 first.wav"])
        self.assertEqual(self.app.list("/media/Music/Songs")["Лужа - Первая.wav"][1], len(self.TREE["Music"]["Rain"]["2 first.wav"]))
        self.assertEqual(self.app.get("/programs/OS31/Tetris.app/program.elf"), b"x")
        for path in ("/media/Books", "/media/Music/Songs/nothing.wav", "/media/Music/Artists/Nobody", "/media/Music/Songs/deep/er", "/pictures/Albums"):
            self.refuse("NOT_FOUND", self.app.stat, path)
        self.assertEqual(app.state("MUSIC")["count"], 7)                                 # свои же диски библиотека не обходит

    def test_playlists(self) -> None:
        """Файлы, где записано, что играть, — свой вид: на диске «Медиатека» у них папка рядом с песнями, а среди самих песен их нет."""
        self.card({"Music": {"a.wav": song(title="Берег"), "Вечер.m3u": b"#EXTM3U\na.wav\n", "Radio.PLS": b"[playlist]\n"}, "вечер.m3u": b"Music/a.wav\n", "Утро.m3u8": b"a.wav\n"})
        app = self.begin()
        app.find()
        self.quiet(app)
        lists = {"/usb/Music/Radio.PLS", "/usb/Music/Вечер.m3u", "/usb/вечер.m3u", "/usb/Утро.m3u8"}
        self.assertEqual({row["path"] for row in app.find("PLAYLISTS")}, lists)
        self.assertEqual([row["path"] for row in app.find("PLAYLISTS", words="radio")], ["/usb/Music/Radio.PLS"])
        self.assertEqual((app.state("PLAYLISTS")["count"], app.state("MUSIC")["count"]), (4, 1))
        self.assertEqual(self.names("/media/Music")["Playlists"], 4)
        self.assertEqual(list(self.names("/media/Music/Playlists")), ["Radio.PLS", "вечер.m3u", "Вечер (2).m3u", "Утро.m3u8"])
        self.assertEqual({self.app.real(f"/media/Music/Playlists/{name}") for name in self.names("/media/Music/Playlists")}, lists)
        self.assertEqual((list(self.names("/media/Music/Songs")), list(self.names("/media/Music/Types"))), (["Берег.wav"], ["M3U", "M3U8", "PLS", "WAV"]))
        self.assertEqual(self.names("/media/Music/Types"), {"M3U": 2, "M3U8": 1, "PLS": 1, "WAV": 1})   # M3U ищут рядом с MP3
        self.assertEqual(list(self.names("/media/Music/Types/M3U")), ["вечер.m3u", "Вечер (2).m3u"])
        kinds = {row["key"]: (row["kind"], row["count"]) for row in app.find(what="TYPES")}
        self.assertEqual(kinds, {"m3u": (L["PLAYLISTS"], 2), "m3u8": (L["PLAYLISTS"], 1), "pls": (L["PLAYLISTS"], 1), "wav": (L["MUSIC"], 1)})

    def categories(self, tree: dict, language: str = "ru") -> Listener:
        """Настоящая служба programs читает паспорта приложений, настройки знают язык человека."""
        self.settings = Settings(shell_language=language)
        self.programs = Module("programs")
        self.addCleanup(self.settings.stop)
        self.addCleanup(self.programs.stop)
        self.card(tree)
        app = self.begin(rights="files files.write")
        app.find()
        self.quiet(app)
        return app

    def names(self, path: str) -> dict:
        """Папка полки: имя → число рядом с ним."""
        time.sleep(1.1)                                                                 # готовый список живёт секунду
        return {name: about[1] for name, about in self.app.list(path).items()}

    def game(self, name: str, passport: str | None = None, theme: str = "games") -> dict:
        return {"program.elf": host.program_file(name, version="2.0.1", more=f"theme {theme}\n" if theme else "", passport=passport)}

    GAMES = {
        "Evo": {"Elite.spg": b"e" * 100, "Dizzy.trd": b"d" * 200, "Old": {"Chaos.scl": b"c" * 300}},
        "Pong.spg": b"p",
    }

    def test_passports(self) -> None:
        """Приложение зовётся так, как назвало себя на языке человека; ищут его по любому имени и по тегам; категория и жанр — из паспорта."""
        fort = "title Крепость\ntitle.en Fortress\ntitle.it Fortezza\ntags башня, осада\ntags.en castle, siege\ngenre strategy\n"
        app = self.categories({"Apps": {"Fort.app": self.game("fort", fort), "Snake.app": self.game("snake", "title Snake\ngenre arcade\n"), "Plain.app": self.game("plain", None, ""),
                                        "Draw.app": self.game("draw", "title Рисунок\ntitle.en Draw\n", "pictures"), "Broken.app": {"program.elf": b"x"}}, "Rtype.spg": b"x"})
        rows = {row["path"].rsplit("/", 1)[1]: (row["title"], row["artist"], row["album"], row["year"]) for row in app.find("PROGRAMS")}
        self.assertEqual(rows, {"Fort.app": ("Крепость", "games/strategy", "", "2.0.1"), "Snake.app": ("Snake", "games/arcade", "", "2.0.1"), "Plain.app": ("Plain.app", "other/", "", "2.0.1"),
                                "Draw.app": ("Рисунок", "pictures/", "", "2.0.1"), "Broken.app": ("Broken.app", "other/", "", ""), "Rtype.spg": ("Rtype.spg", "other/", "", "")})
        for words in ("крепость", "FORTR", "fortezza", "осада", "castle", "strategy games"):
            self.assertEqual([row["path"] for row in app.find("PROGRAMS", words=words)], ["/usb/Apps/Fort.app"], words)
        self.assertEqual(app.find("PROGRAMS", words="title"), [])                        # слова самого паспорта — не имя
        self.assertEqual([(row["key"], row["count"]) for row in app.find("PROGRAMS", "THEMES")], [("games", 2), ("other", 3), ("pictures", 1)])
        self.assertEqual([(row["key"], row["count"]) for row in app.find("PROGRAMS", "GENRES", inside=("THEMES", "games"))], [("games/arcade", 1), ("games/strategy", 1)])
        self.assertEqual(self.names("/programs/Categories"), {"Games": 2, "Pictures": 1, "Other": 3})
        self.assertEqual(self.names("/programs/Categories/Games"), {"All": 2, "Arcade": 1, "Strategy": 1})
        self.assertEqual(list(self.names("/programs/Categories/Games/Strategy")), ["Крепость.app"])
        self.assertEqual(list(self.names("/programs/Categories/Pictures")), ["Рисунок.app"])    # жанр никто не назвал — папок жанров нет
        self.assertEqual(self.app.real("/programs/Categories/Games/All/Крепость.app"), "/usb/Apps/Fort.app")
        self.assertEqual(self.names("/programs"), {"Categories": 6, "OS31": 5, "Evo": 1, "Recent": 6, "Folders": 0, "Types": 0})
        self.settings.put("shell.language", "en")
        self.until(lambda: "Fortress" in self.titles(app.find("PROGRAMS")), "имена на другом языке")
        self.assertIn("Fortress.app", self.names("/programs/OS31"))
        self.app.put("/usb/Apps/Snake.app/program.elf", host.program_file("snake", version="3.0.0", more="theme games\n", passport="title Python\ngenre arcade\n"))
        app.do("REFRESH")                                                               # программу заменили новой: у папки ни размер, ни время не изменились
        self.until(lambda: "Python" in self.titles(app.find("PROGRAMS")), "новый паспорт")

    def test_what_the_person_said(self) -> None:
        """Игры Evo раскладывает человек: слово о файле, о папке, о папке со всем, что в ней. Помнится оно и без кэша."""
        app = self.categories(self.GAMES | {"Evo": self.GAMES["Evo"] | {"Fort.app": self.game("fort", "title Fort\ngenre strategy\n")}})
        say = lambda path, theme, all=0: app.do("THEME", all, data=path.encode() + b"\0" + theme.encode())  # noqa: E731
        themes = lambda: {row["title"]: row["artist"] for row in app.find("PROGRAMS")}   # noqa: E731
        self.assertEqual(themes(), {"Chaos.scl": "other/", "Dizzy.trd": "other/", "Elite.spg": "other/", "Pong.spg": "other/", "Fort": "games/strategy"})
        self.assertEqual(list(self.names("/programs/Evo")), ["Chaos.scl", "Dizzy.trd", "Elite.spg", "Pong.spg"])   # раскладывать ещё нечего
        say("/usb/Evo/Elite.spg", "games/simulator")
        say("/usb/Evo", "demo")                                                         # папка: только тем, о ком ничего не известно
        self.assertEqual(themes(), {"Chaos.scl": "demo/", "Dizzy.trd": "demo/", "Elite.spg": "games/simulator", "Pong.spg": "other/", "Fort": "games/strategy"})
        self.assertEqual(self.names("/programs/Evo"), {"All": 4, "Games": 1, "Demo": 2, "Other": 1})
        self.assertEqual(self.names("/programs/Categories/Games"), {"All": 2, "Simulator": 1, "Strategy": 1})
        say("/usb/Evo/Old", "tools")                                                    # ближняя папка важнее
        self.assertEqual(themes()["Chaos.scl"], "tools/")
        say("/usb/Evo", "games/arcade", 1)                                              # всем, что внутри, — и сказанное раньше больше не действует
        self.assertEqual(themes(), {"Chaos.scl": "games/arcade", "Dizzy.trd": "games/arcade", "Elite.spg": "games/arcade", "Pong.spg": "other/", "Fort": "games/arcade"})
        self.assertEqual(self.names("/programs/Categories/Games")["Arcade"] if "Arcade" in self.names("/programs/Categories/Games") else len(self.names("/programs/Categories/Games")), 4)
        say("/usb/Evo/Dizzy.trd", "games/puzzle")
        say("/usb/Evo", "")                                                             # забыть о папке; о файле помним
        self.assertEqual(themes(), {"Chaos.scl": "other/", "Dizzy.trd": "games/puzzle", "Elite.spg": "other/", "Pong.spg": "other/", "Fort": "games/strategy"})
        for path, theme in (("/usb/Evo", "cooking"), ("/usb/Evo", "games/Стратегия"), ("/usb/Evo/", "games"), ("Evo", "games"), ("/usb/a\tb", "games")):
            self.refuse("BAD_VALUE", say, path, theme)
        about = lambda path, own="": app.do("THEME_OF", data=f"{path}\0{own}".encode(), room=64)[1].decode()  # noqa: E731
        self.assertEqual((about("/usb/Evo/Dizzy.trd"), about("/usb/Evo/Fort.app", "games/strategy"), about("/usb/New.app", "tools"), about("/usb/New.spg")),
                         ("games/puzzle", "games/strategy", "tools/", "other/"))          # для значков: слово человека важнее паспорта
        self.refuse("NOT_FOUND", say, "/programs/Evo/Elite.spg", "games")               # о полке говорить нечего: там одни ссылки
        self.refuse("NOT_FOUND", say, "/usb7/Evo", "games")
        self.refuse("DENIED", self.person(name="reader").do, "THEME", data=b"/usb/Evo\0games")
        self.library.stop(restart=True)
        app = self.begin()                                                              # служба началась заново
        app.find()
        self.quiet(app)
        self.assertEqual({row["title"]: row["artist"] for row in app.find("PROGRAMS")}["Dizzy.trd"], "games/puzzle")

    def test_what_the_person_said_is_not_lost(self) -> None:
        """Файл с категориями не прочитался — он занят другой программой. Это не «человек ничего не говорил»: новое слово прежних не затирает."""
        app = self.categories(self.GAMES)
        say = lambda path, theme: app.do("THEME", 0, data=path.encode() + b"\0" + theme.encode())  # noqa: E731
        about = lambda path: app.do("THEME_OF", data=path.encode() + b"\0", room=64)[1].decode()  # noqa: E731
        say("/usb/Evo/Elite.spg", "games/simulator")
        self.library.stop(restart=True)
        busy, _ = self.app.open_file("/sys/categories.txt", ABI["FILES_FOR_READ"] | ABI["FILES_FOR_WRITE"])
        app = self.begin(rights="files files.write")
        app.find()
        self.quiet(app)
        self.refuse("BUSY", say, "/usb/Evo/Pong.spg", "games/arcade")
        self.app.close_file(busy)
        say("/usb/Evo/Pong.spg", "games/arcade")
        self.assertEqual((about("/usb/Evo/Elite.spg"), about("/usb/Evo/Pong.spg")), ("games/simulator", "games/arcade"))

    def test_programs_of_the_os(self) -> None:
        """Программы самой ОС лежат в SYSTEM31/APPS — на её диске и, бывает, на другом. В «Приложениях OS31» они есть, хотя всё остальное
        на диске ОС и в папках SYSTEM31 библиотека обходит стороной."""
        for folder in ("/sys/SYSTEM31", "/sys/SYSTEM31/APPS", "/sys/SYSTEM31/APPS/Music.app", "/sys/SYSTEM31/APPS/Texts.app", "/sys/SYSTEM31/APPS/notes", "/sys/Songs"):
            try:
                self.app.folder(folder)
            except OsError:
                pass                                                                    # папку SYSTEM31 завела служба
        for path in ("/sys/SYSTEM31/APPS/Music.app/program.elf", "/sys/SYSTEM31/APPS/Texts.app/program.elf", "/sys/SYSTEM31/APPS/notes/Deep.app", "/sys/SYSTEM31/APPS/tune.wav"):
            self.app.put(path, b"x")
        self.app.put("/sys/Songs/own.wav", song(1, title="Своя"))                        # файлы самой ОС — не библиотека человека
        self.card({"SYSTEM31": {"APPS": {"Extra.app": {"program.elf": b"x"}, "more": {"Lost.app": {"program.elf": b"x"}}}}, "Tetris.app": {"program.elf": b"x"}, "a.wav": song(1)})
        app = self.begin()
        app.find()
        self.quiet(app)
        time.sleep(1.1)
        self.assertEqual(list(self.app.list("/programs/OS31")), ["Extra.app", "Music.app", "Tetris.app", "Texts.app"])
        self.assertEqual(self.app.real("/programs/OS31/Texts.app"), "/sys/SYSTEM31/APPS/Texts.app")
        self.assertEqual(self.app.get("/programs/OS31/Music.app/program.elf"), b"x")
        self.assertEqual(self.titles(app.find()), ["a.wav"])                             # песня с диска ОС в медиатеку не попала
        self.assertEqual(app.state("PROGRAMS")["count"], 4)
        self.assertEqual(sum("cannot be read" in line for line in host.journal()), 0)   # папки программ на диске нет — это не новость

    def test_disks_same_names(self) -> None:
        """Одинаковые и трудные имена: каждое открывает свой файл."""
        same = {f"{number}.wav": song(number, title="Song", artist="Band") for number in (1, 2, 3)}
        hard = {"q.wav": song(1, title="What? <Yes>/\"No\": a*b|c.", artist="AC/DC"), "e.wav": song(1, title="???", artist=" . ")}
        self.card({"A": same, "B": hard, "root.wav": song(1, title="On the disk itself"),
                   "D": {"dots.wav": song(1, title="...And so on", artist="Band")}, "C": {"u.wav": song(1, title="Named so", artist="Unknown", album="unknown")}})
        app = self.begin()
        app.find()
        self.quiet(app)
        time.sleep(1.1)
        songs = {name: self.app.real(f"/media/Music/Songs/{name}") for name in self.app.list("/media/Music/Songs")}
        self.assertEqual({name: path for name, path in songs.items() if name.startswith("Band - Song")},
                         {"Band - Song.wav": "/usb/A/1.wav", "Band - Song (2).wav": "/usb/A/2.wav", "Band - Song (3).wav": "/usb/A/3.wav"})
        self.assertIn("AC-DC - What_ (Yes)-'No'- a_b-c.wav", songs)
        self.assertEqual(len(set(songs.values())), 8)
        self.assertEqual(list(self.app.list("/media/Music/Artists")), ["AC-DC", "Band", "Unknown (2)", "Unknown"])
        self.assertEqual(sorted(self.app.list("/media/Music/Artists/Unknown")), ["On the disk itself.wav", "___.wav"])
        self.assertEqual(self.app.real("/media/Music/Artists/Band/And so on.wav"), "/usb/D/dots.wav")
        self.assertEqual(list(self.app.list("/media/Music/Albums")), ["Unknown - unknown", "Unknown"])
        self.assertEqual(len(self.app.list("/media/Music/Albums/Unknown")), 7)           # из трёх папок, а папка «без альбома» одна
        for name in self.app.list("/media/Music/Artists"):
            for one in self.app.list(f"/media/Music/Artists/{name}"):
                self.app.stat(f"/media/Music/Artists/{name}/{one}")
        self.assertEqual(list(self.app.list("/media/Music/Folders/(usb)")), ["root.wav"])

    def test_disks_follow_files(self) -> None:
        self.card({"a.wav": song(title="A"), "M": {"b.wav": song(title="B"), "c.wav": song(title="C")}})
        app = self.begin()
        app.find()
        self.quiet(app)
        time.sleep(1.1)
        self.assertEqual(list(self.app.list("/media/Music/Songs")), ["A.wav", "B.wav", "C.wav"])
        self.app.remove("/usb/a.wav")
        with self.assertRaises(OsError) as error:
            app.do("GONE", data=b"/usb/a.wav")                                          # читать можно, а удалять нет: и говорить об этом не ему
        self.assertEqual(error.exception.status, E["DENIED"])
        owner = self.person(rights="files files.write", name="files")
        owner.do("GONE", data=b"/usb/a.wav")
        self.assertEqual(list(self.app.list("/media/Music/Songs")), ["B.wav", "C.wav"])   # сразу
        owner.do("GONE", data=b"/usb/M")                                                # папка — со всем, что в ней
        self.assertEqual(self.app.list("/media/Music/Songs"), {})

    def test_deleted_while_reading(self) -> None:
        """Пока служба читает подписи, файлы удаляют: чужих подписей ни у кого не появляется, и сама служба не падает."""
        names = [f"{number:02}.wav" for number in range(24)]
        disk = self.card({"M": {name: song(1, title="T" + name) for name in names}})
        disk.set(delay_ms=8)
        owner = self.begin(rights="files files.write")
        owner.do("REFRESH")
        self.until(lambda: 0 < owner.state()["unread"] < 22, "читает подписи")
        for name in names[:20]:
            owner.do("GONE", data=f"/usb/M/{name}".encode())
            time.sleep(0.02)
        disk.set(delay_ms=0)
        self.until(lambda: owner.state()["doing"] == 0 and owner.state()["unread"] == 0, "конец обхода")
        rows = owner.find()
        self.assertTrue({"T" + name for name in names[20:]} <= set(self.titles(rows)))
        self.assertTrue(all(row["title"] == "T" + row["path"].rsplit("/", 1)[1] for row in rows), rows)

    def test_disks_after_files_restart(self) -> None:
        """Служба files перезапустилась: библиотека приносит ей свои диски снова."""
        self.card({"a.wav": song(title="A")})
        app = self.begin()
        app.find()
        self.quiet(app)
        self.files.stop(restart=True)
        self.start()
        self.app = self.program()
        self.until(lambda: "media" in self.app.volumes(), "диски библиотеки")
        self.assertEqual(list(self.app.list("/media")), ["Music", "Video"])


del FilesTest
_ = ALL_RIGHTS, E


if __name__ == "__main__":
    unittest.main()
