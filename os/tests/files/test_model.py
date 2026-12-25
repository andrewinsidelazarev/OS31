"""Случайная работа нескольких программ против простой модели на Python. Кто ошибся, видно по содержимому и по проверке тома."""
import os
import random
import unittest

from bench import CREATE, EMPTY, READ, WRITE, FilesTest, OsError, advance, host
from images import make
from test_read import noise

ROUNDS = int(os.environ.get("OS_MODEL_ROUNDS", "700"))


class ModelTest(FilesTest):
    def work(self, kind: str, seed: int, **more) -> None:
        rng = random.Random(seed)
        blocks = {"fat12": 2880, "fat16": 9000, "fat32": 70000, "exfat": 12000}[kind]
        volume = make(kind, {"начало": {"a": noise(3000)}}, blocks=blocks, cluster=1 if kind != "exfat" else 2, scatter=seed, **more)
        disk = self.insert(volume)
        files: dict[str, bytearray] = {"/начало/a": bytearray(noise(3000))}
        folders = {"", "/начало"}
        opened: list = []                                                               # [программа, номер, путь, для записи ли]
        apps = [self.app, self.program(), self.program()]
        names = ["a", "Длинное имя файла", "длинное имя", "B.TXT", "имя.с.точками", "x" * 60, "Ещё одно длинное имя файла", "C1", "C2"]
        by_case = lambda path, among: next((p for p in among if p.lower() == path.lower()), None)  # noqa: E731

        def path() -> str:
            return rng.choice(sorted(folders)) + "/" + rng.choice(names)

        def attempt(function, *args) -> str:
            try:
                function(*args)
                return ""
            except OsError as error:
                return host.ERRORS[error.status][5:]

        for turn in range(ROUNDS):
            app, action = rng.choice(apps), rng.randrange(20)
            target = path()
            mine = [o for o in opened if o[0] is app]
            known, folder = by_case(target, files), by_case(target, folders)
            busy = known is not None and any(o[2] == known for o in opened)
            writing = known is not None and any(o[2] == known and o[3] for o in opened)
            if action < 4 and len(opened) < 12:                                         # открыть
                write = rng.random() < 0.6
                how = READ | (WRITE | CREATE if write else 0) | (EMPTY if write and rng.random() < 0.2 else 0)
                try:
                    number, size = app.open_file("/evo" + target, how)
                except OsError as error:
                    wanted = "BAD_VALUE" if folder is not None else "NOT_FOUND" if known is None and not write else "BUSY" if (busy if write else writing) else "NO_SPACE"
                    self.assertEqual(host.ERRORS[error.status][5:], wanted, (turn, target))
                    continue
                self.assertIsNone(folder)
                self.assertFalse(busy if write else writing, (turn, target))
                if known is None:
                    known = target
                    files[known] = bytearray()
                if how & EMPTY:
                    files[known].clear()
                self.assertEqual(size, len(files[known]))
                opened.append([app, number, known, write])
            elif action < 9 and mine:                                                   # писать
                _, number, name, write = rng.choice(mine)
                data = files[name]
                at = rng.choice((len(data), rng.randrange(len(data) + 1), len(data) + rng.randrange(3000)))
                part = noise(rng.choice((1, 100, 512, 1024, 4000, 40000)), turn)
                try:
                    done = app.write(number, at, part)
                    self.assertTrue(write)
                    self.assertEqual(done, len(part))
                except OsError as error:
                    if not write:
                        self.assertEqual(host.ERRORS[error.status], "OS_E_BAD_HANDLE")
                        continue
                    self.assertEqual(host.ERRORS[error.status], "OS_E_NO_SPACE")
                    done = error.ret[0]
                    if not done:                                                        # не влезли и нули до начала — могли остаться
                        size = app.stat("/evo" + name)[1]
                        number_size = len(data)
                        real = len(self._read_all(app, number))
                        self.assertIn(real, (number_size, at), (turn, size))
                        data.extend(bytes(real - number_size))
                        continue
                if at > len(data):
                    data.extend(bytes(at - len(data)))
                data[at:at + done] = part[:done]
            elif action < 12 and mine:                                                  # читать
                _, number, name, _ = rng.choice(mine)
                data, at, size = files[name], rng.randrange(len(files[name]) + 100), rng.choice((1, 600, 5000, 100000))
                self.assertEqual(app.read(number, at, size), data[at:at + size], (turn, name))
            elif action == 12 and mine:                                                 # изменить размер
                _, number, name, write = rng.choice(mine)
                data, size = files[name], rng.randrange(20000)
                problem = attempt(app.resize, number, size)
                if not write:
                    self.assertEqual(problem, "BAD_HANDLE")
                elif problem:
                    self.assertEqual(problem, "NO_SPACE")
                elif size < len(data):
                    del data[size:]
                else:
                    data.extend(bytes(size - len(data)))
            elif action < 15 and mine:                                                  # закрыть
                item = rng.choice(mine)
                app.close_file(item[1])
                opened.remove(item)
            elif action == 15:                                                          # удалить
                problem = attempt(app.remove, "/evo" + target)
                if known is not None:
                    self.assertEqual(problem, "BUSY" if busy else "", (turn, target))
                    if not busy:
                        del files[known]
                elif folder is not None:
                    full = any(p.startswith(folder + "/") for p in [*files, *folders])
                    self.assertEqual(problem, "EXISTS" if full else "", (turn, target))
                    if not full:
                        folders.remove(folder)
                else:
                    self.assertEqual(problem, "NOT_FOUND")
            elif action == 16 and len(folders) < 6:                                     # новая папка
                problem = attempt(app.folder, "/evo" + target)
                if known is not None or folder is not None:
                    self.assertEqual(problem, "EXISTS")
                elif not problem:
                    folders.add(target)
                else:
                    self.assertEqual(problem, "NO_SPACE")
            elif action == 17:                                                          # переименовать
                new = path()
                new_known, new_folder = by_case(new, files), by_case(new, folders)
                problem = attempt(app.rename, "/evo" + target, "/evo" + new)
                if known is None and folder is None:
                    self.assertIn(problem, ("NOT_FOUND",), (turn, target, new))
                elif folder is not None and (new.lower() + "/").startswith(folder.lower() + "/") and new.lower() != folder.lower():
                    self.assertEqual(problem, "BAD_VALUE", (turn, target, new))
                elif busy or (new_known is not None and any(o[2] == new_known for o in opened)):
                    self.assertEqual(problem, "BUSY", (turn, target, new))
                elif new_folder is not None and new_folder != folder or folder is not None and new_known is not None:
                    self.assertEqual(problem, "EXISTS", (turn, target, new))
                elif problem:
                    self.assertIn(problem, ("NO_SPACE", "BUSY"), (turn, target, new))
                elif known is not None:
                    data = files.pop(known)
                    files.pop(new_known, None) if new_known != known else None
                    files[new] = data
                else:
                    inner = lambda p: new + p[len(folder):]                             # noqa: E731
                    files = {inner(p) if p.startswith(folder + "/") else p: d for p, d in files.items()}
                    folders = {inner(p) if p == folder or p.startswith(folder + "/") else p for p in folders}
                    for o in opened:                                                    # файлы внутри могли быть открыты
                        o[2] = inner(o[2]) if o[2].startswith(folder + "/") else o[2]
            elif action == 18:                                                          # время идёт, записанное сохраняется
                advance(rng.choice((500, 2500)))
            else:                                                                       # показать папку
                where = rng.choice(sorted(folders))
                got = {n: v[1] for n, v in app.list("/evo" + where, rng.choice((700, 4096))).items()}
                wanted = {p.rpartition("/")[2]: None if p in folders else len(files[p]) for p in [*files, *folders] if p and p.rpartition("/")[0] == where}
                self.assertEqual(sorted(got), sorted(wanted), (turn, where))
                still = {o[2] for o in opened if o[3]}                                  # размер файла, который пишут, в папке ещё старый
                self.assertEqual({n: s for n, s in got.items() if wanted[n] is not None and f"{where}/{n}" not in still},
                                 {n: s for n, s in wanted.items() if s is not None and f"{where}/{n}" not in still}, (turn, where))
            if turn % 100 == 99:
                self.app.flush("/evo")
                report = self.sound(disk.image())
                self.assertEqual(report.files(), {p: bytes(d) for p, d in files.items()}, turn)
                self.assertEqual({p for p, f in report.tree.items() if f.folder}, folders - {""}, turn)

    @staticmethod
    def _read_all(app, number: int) -> bytes:
        out = b""
        while part := app.read(number, len(out), 1 << 17):
            out += part
        return out

    def test_fat12(self):
        self.work("fat12", 1)

    def test_fat16(self):
        self.work("fat16", 2)

    def test_fat32(self):
        self.work("fat32", 3)

    def test_exfat(self):
        self.work("exfat", 4)

    def test_fat12_again(self):
        self.work("fat12", 11)

    def test_fat16_one_table(self):
        self.work("fat16", 12, fats=1)

    def test_fat32_again(self):
        self.work("fat32", 13)

    def test_exfat_again(self):
        self.work("exfat", 14)


if __name__ == "__main__":
    unittest.main()
