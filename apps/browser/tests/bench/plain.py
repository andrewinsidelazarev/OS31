"""Копия браузера для стенда на ПК — без профиля платы.

В Cargo.toml записаны подсказки компилятору, снятые с модели платы (board.prof). Для ПК они чужие: программа стала бы медленнее,
а проверки длились бы дольше. Поэтому стенд собирает копию, из которой строки про профиль убраны.
"""
import filecmp
import re
import shutil
from pathlib import Path

SOURCE = Path(__file__).resolve().parents[2]
COPY = SOURCE / "target/hostsrc/browser"


def plain():
    """Обновить копию и вернуть её папку. Трогаются только изменившиеся файлы: тогда Cargo не пересобирает остальное."""
    wanted = {Path(name): SOURCE / name for name in ("Cargo.toml", "module.txt")}
    for folder in ("art", "words", "src", "js", "web"):
        for path in (SOURCE / folder).rglob("*"):
            name = path.relative_to(SOURCE)
            if "target" not in name.parts and path.is_file() and path.name != "Cargo.lock":
                wanted[name] = path
    for name, source in wanted.items():
        target = COPY / name
        target.parent.mkdir(parents=True, exist_ok=True)
        if name == Path("Cargo.toml"):
            text = source.read_text(encoding="utf-8").replace('cargo-features = ["profile-rustflags"]\n', "")
            text = re.sub(r"rustflags = \[[^\]]*\]\n", "", text)
            if not target.exists() or target.read_text(encoding="utf-8") != text:
                target.write_text(text, encoding="utf-8", newline="\n")
        elif not target.exists() or not filecmp.cmp(source, target, shallow=False):
            shutil.copyfile(source, target)
    for old in [path for path in COPY.rglob("*") if path.is_file() and path.relative_to(COPY) not in wanted]:
        old.unlink()  # только в копии: файла больше нет в проекте
    return COPY
