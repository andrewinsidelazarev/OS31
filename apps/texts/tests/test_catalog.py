"""Шрифты из сети: читает ли их ядро и верно ли распаковываются пакеты Microsoft.

Сами файлы в проект не входят: их кладёт сюда tools/catalog.py (target/catalog). Нет их — проверки пропускаются.
"""
import hashlib
import subprocess
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from bench import ROOT, WORK, probe

STORE = WORK / "catalog"


def entries() -> dict:
    """Гарнитура → её строки file и pack из каталога."""
    fonts, now = {}, None
    for line in (ROOT / "fonts.txt").read_text(encoding="utf-8").splitlines():
        word, _, rest = line.partition(" ")
        if word == "font":
            now = fonts.setdefault(rest, [])
        elif word in ("file", "pack"):
            now.append((word, *rest.split()))
    return fonts


@unittest.skipUnless((STORE / "free").is_dir(), "шрифты каталога не скачаны")
class CatalogTest(unittest.TestCase):
    def test_free_fonts(self) -> None:
        """Каждый файл — тот самый, ядро его читает, и гарнитура в нём называется так, как в каталоге."""
        jobs = [(family, STORE / "free" / "/".join(address.split("/")[1:]), int(size), sums)
                for family, rows in entries().items() for word, address, size, sums in rows if word == "file"]
        self.assertGreater(len(jobs), 60)

        def one(job):
            family, path, size, sums = job
            data = path.read_bytes()
            return family, path.name, (len(data), hashlib.sha256(data).hexdigest()) == (size, sums), probe("face", str(path))
        with ThreadPoolExecutor(6) as pool:
            for family, name, same, said in pool.map(one, jobs):
                self.assertTrue(same, name)
                self.assertIn(f"family {family}\n", said.replace("\r", ""), name)

    def test_packages(self) -> None:
        """Наш распаковщик и распаковщик Windows дают одно и то же, байт в байт."""
        packs = [(family, address.rsplit("/", 1)[1], int(size), sums) for family, rows in entries().items() for word, address, size, sums in rows if word == "pack"]
        self.assertEqual(len(packs), 8)
        for family, name, size, sums in packs:
            with self.subTest(family), tempfile.TemporaryDirectory(dir=WORK) as folder:
                ours, theirs = Path(folder) / "ours", Path(folder) / "theirs"
                ours.mkdir(), theirs.mkdir()
                data = (STORE / "microsoft" / name).read_bytes()
                self.assertEqual((len(data), hashlib.sha256(data).hexdigest()), (size, sums))
                probe("unpack", str(STORE / "microsoft" / name), str(ours))
                # Архив начинается там, где у «MSCF» верный размер; его и отдаём распаковщику Windows.
                at = next(i for i in range(len(data)) if data[i:i + 4] == b"MSCF" and 1000 < int.from_bytes(data[i + 8:i + 12], "little") <= len(data) - i)
                cab = Path(folder) / "one.cab"
                cab.write_bytes(data[at:at + int.from_bytes(data[at + 8:at + 12], "little")])
                subprocess.run([r"C:\Windows\System32\expand.exe", "-F:*", str(cab), str(theirs)], check=True, capture_output=True)
                read = lambda place: {f.name.lower(): hashlib.sha256(f.read_bytes()).hexdigest() for f in place.iterdir()}   # noqa: E731
                self.assertEqual(read(ours), read(theirs))
                for font in [f for f in ours.iterdir() if f.suffix.lower() == ".ttf"]:
                    self.assertIn(f"family {family}\n", probe("face", str(font)).replace("\r", ""), font.name)


if __name__ == "__main__":
    unittest.main()
