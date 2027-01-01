"""Полки — тома из папок и ссылок, которые держит модуль: как их видят программы, что служба делает, когда модуль ошибся или пропал."""
import struct
import threading
import time
import unittest

from bench import ABI, CREATE, E, F, READ, WRITE, Client, FilesTest, OsError, host, images
from images import File

S = {name[6:]: value for name, value in ABI.items() if name.startswith("SHELF_")}
ITSELF, LINK, FILE, FOLDER = F["ITSELF"], F["IS_LINK"], F["IS_FILE"], F["IS_FOLDER"]


class Librarian:
    """Модуль с полкой: tree — папки (словари) и ссылки (пути)."""

    def __init__(self, names: list, tree: dict, rights: str = "disk.source") -> None:
        self.tree, self.names, self.asked, self.spoil = tree, names, [], None
        self.client = Client("library", host.SERVICE, rights)
        self.files = self.client.open("files")
        self.port, self.running = self.client.port(), True
        self.thread = threading.Thread(target=self.loop, daemon=True)
        self.number = self.client.call(self.files, F["SHELF"], data="\0".join(names).encode(), give=self.port)[0][0]
        self.thread.start()

    def loop(self) -> None:
        while self.running:
            if (got := self.client.receive(self.port, 20)) and got[0].token:
                self.client.reply(got[0], *self.answer(*got))

    def answer(self, request, data: bytes) -> tuple:
        path = data.decode()
        self.asked.append((request.code, path))
        if self.spoil:
            return self.spoil(request)
        place = self.tree[self.names[request.arg[0]]]
        for name in path.split("/"):
            if name:
                place = place.get(name) if isinstance(place, dict) else None
        if request.code == S["LOOK"] and place is not None:
            return (0, [FOLDER]) if isinstance(place, dict) else (0, [LINK], place.encode())
        if request.code != S["LIST"] or not isinstance(place, dict):
            return (E["NOT_FOUND"],)
        out, entries = b"", list(place.items())
        for number, (name, what) in enumerate(entries[request.arg[1]:], request.arg[1]):
            size = (16 + len(name.encode()) + 4) // 4 * 4
            if len(out) + size > request.out_size:
                return 0, [number], out
            out += struct.pack("<HHIII", size, FOLDER if isinstance(what, dict) else FILE, 7, 0, 1000 + number) + name.encode().ljust(size - 16, b"\0")
        return 0, [0], out

    def stop(self, restart: bool = False) -> None:
        self.running = False
        self.thread.join()
        self.client.stop(restart)


class ShelfTest(FilesTest):
    TREE = {"MUSIC": {"01.mp3": File(b"la-la"), "Album": {"song.ogg": File(b"tra")}}, "Tetris.app": {"app.elf": File(b"elf")}}
    SHELVES = {"media": {"Artists": {"Кино": {"Группа крови.mp3": "/evo/MUSIC/01.mp3"}}, "Empty": {}, "lost.mp3": "/evo/nowhere", "album": "/evo/MUSIC/Album"},
               "programs": {"Tetris.app": "/evo/Tetris.app"}}

    def begin(self, **more) -> Librarian:
        self.insert(images.make("fat32", self.TREE))
        return self.shelf(**more)

    def shelf(self, names: list | None = None, tree: dict | None = None) -> Librarian:
        one = Librarian(names or list(self.SHELVES), tree or self.SHELVES)
        self.processes.append(one)
        return one

    def test_reading(self) -> None:
        self.begin()
        about = self.app.volumes()["media"]
        self.assertEqual((about["state"], about["system"], about["flags"]), (F["VOLUME_READY"], F["SHELVES"], F["VOLUME_READ_ONLY"] | F["VOLUME_SHELF"]))
        self.assertEqual(list(self.app.volumes()), ["sys", "evo", "media", "programs"])
        self.assertEqual({name: kind for name, (kind, _, _) in self.app.list("/media").items()}, {"Artists": FOLDER, "Empty": FOLDER, "lost.mp3": FILE, "album": FILE})
        self.assertEqual(self.app.list("/media/Artists/Кино"), {"Группа крови.mp3": (FILE, 7, 1000)})
        self.assertEqual(self.app.list("/media/Empty"), {})
        song = "/media/Artists/Кино/Группа крови.mp3"
        self.assertEqual(self.app.get(song), b"la-la")
        self.assertEqual(self.app.stat(song)[:2], (FILE, 5))                             # размер — настоящий, с диска
        self.assertEqual(self.app.stat(song, ITSELF)[0], LINK | F["READ_ONLY"])
        self.assertEqual(self.app.real(song), "/evo/MUSIC/01.mp3")
        self.assertEqual(self.app.real(song, ITSELF), "/evo/MUSIC/01.mp3")
        self.assertEqual(self.app.real("/media/Artists/Кино"), "/media/Artists/Кино")
        self.assertEqual(self.app.stat("/media")[0], FOLDER | F["READ_ONLY"])
        self.assertEqual(self.app.stat("/media/Artists")[0], FOLDER | F["READ_ONLY"])
        self.assertEqual(self.app.space("/media"), (0, 0))
        self.app.check("/media")
        self.app.flush("/media")

    def test_through_a_link_to_a_folder(self) -> None:
        """Приложение — папка: внутрь неё проходят по ссылке."""
        self.begin()
        self.assertEqual(self.app.get("/programs/Tetris.app/app.elf"), b"elf")
        self.assertEqual(sorted(self.app.list("/media/album")), ["song.ogg"])
        self.assertEqual(self.app.get("/media/album/song.ogg"), b"tra")

    def test_cannot_change(self) -> None:
        self.begin()
        for what in (lambda: self.app.put("/media/new.mp3", b"x"), lambda: self.app.folder("/media/New"), lambda: self.app.remove("/media/Empty"),
                     lambda: self.app.rename("/media/Empty", "/media/Full"), lambda: self.app.link("/media/link", "/evo/MUSIC"),
                     lambda: self.app.remove("/media/Artists/Кино/Группа крови.mp3")):
            self.refuse("READ_ONLY", what)
        self.assertEqual(self.app.get("/evo/MUSIC/01.mp3"), b"la-la")                    # настоящий файл цел

    def test_nothing_there(self) -> None:
        self.begin()
        for path in ("/media/nothing", "/media/lost.mp3", "/media/Artists/nobody/song.mp3"):
            self.refuse("NOT_FOUND", self.app.stat, path)
            self.refuse("NOT_FOUND", self.app.open_file, path)
        self.refuse("NOT_FOUND", self.app.list, "/media/nothing")

    def test_long_folder(self) -> None:
        names = {f"Песня номер {number}.mp3": "/evo/MUSIC/01.mp3" for number in range(3000)}
        self.begin(names=["media"], tree={"media": names})
        self.assertEqual(list(self.app.list("/media", 4096)), list(names))
        self.assertEqual(list(self.app.list("/media", 200000)), list(names))

    def test_circle(self) -> None:
        self.begin(names=["media"], tree={"media": {"a": "/media/b", "b": "/media/a"}})
        with self.assertRaises(OsError):
            self.app.open_file("/media/a")

    def test_bad_answers(self) -> None:
        one = self.begin()
        for answer in ((0, [LINK], b"not a path"), (0, [LINK], b""), (0, [LINK], b"/evo/\0MUSIC"), (E["TIMEOUT"],), (0, [99], b"")):
            one.spoil = lambda _, answer=answer: answer
            with self.assertRaises(OsError):
                self.app.get("/media/Artists/song.mp3")
        one.spoil = None
        self.assertEqual(self.app.get("/media/album/song.ogg"), b"tra")

    def test_librarian_leaves_and_comes_back(self) -> None:
        one = self.begin()
        one.stop()
        end = time.monotonic() + 10
        while "media" in self.app.volumes():
            self.assertLess(time.monotonic(), end)
            time.sleep(0.01)
        self.assertEqual(self.app.get("/evo/MUSIC/01.mp3"), b"la-la")
        self.shelf()
        self.assertEqual(self.app.get("/programs/Tetris.app/app.elf"), b"elf")

    def test_who_may(self) -> None:
        with self.assertRaises(OsError) as error:
            Librarian(["media"], {"media": {}}, rights="files")
        self.assertEqual(error.exception.status, E["DENIED"])
        self.begin()
        for names, why in ((["media"], "EXISTS"), (["evo"], "EXISTS"), (["new", "programs"], "EXISTS"), (["a/b"], "BAD_VALUE"), ([""], "BAD_VALUE"),
                           ([f"shelf{number}" for number in range(9)], "BAD_VALUE")):
            with self.subTest(names), self.assertRaises(OsError) as error:
                Librarian(names, {})
            self.assertEqual(error.exception.status, E[why], names)


if __name__ == "__main__":
    unittest.main()
