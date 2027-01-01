"""Слова программ: ни одного знака вопроса вместо названия. Слово, которого нет ни в одном языке, программа рисует как «?»."""
import re
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402

PROGRAMS = [folder for home in ("modules", "apps") for folder in sorted((host.OS_ROOT / home).iterdir())
            if (folder / "src/lib.rs").exists() and "Language {" in (folder / "src/lib.rs").read_text(encoding="utf-8")]


def every(file: Path) -> list:
    return [line.split(" ", 1)[0] for line in file.read_text(encoding="utf-8").splitlines() if line and line[0] != "#"]


def keys(file: Path) -> set:
    return set(every(file))


def said_in(text: str) -> set:
    """Все слова, которые просит say(…): и say("a"), и say(if x { "a" } else { "b" }), и words.with(…, "a", …)."""
    found = set()
    for start in re.finditer(r"\b(?:say|with)\(", text):
        at, depth = start.end(), 1
        while depth and at < len(text):
            if text[at] == '"':                                                          # скобка внутри строки — не скобка
                at = text.index('"', at + 1)
            depth += {"(": 1, ")": -1}.get(text[at], 0)
            at += 1
        inside = text[start.end():at - 1]
        found |= {key for key in re.findall(r'(?<!has\()(?<!get\()"([a-z0-9]+(?:\.[a-z0-9]+)*[?]?)"(?!\s*=>)', inside) if start[0].startswith("say") or "." in key}
    return found


class WordsTest(unittest.TestCase):
    def sources(self, program: Path) -> dict:
        """Всё, из чего собрана программа: её файлы и общие, которые она подключает словом path."""
        todo, texts = list((program / "src").rglob("*.rs")), {}
        while todo:
            file = todo.pop().resolve()
            if file not in texts:
                texts[file] = file.read_text(encoding="utf-8")
                todo += [file.parent / path for path in re.findall(r'#\[path = "([^"]+)"\]', texts[file])]
        return texts

    def test_every_word_is_there(self) -> None:
        self.assertGreaterEqual(len(PROGRAMS), 5)
        for program in PROGRAMS:
            texts = self.sources(program)
            said = {key: file.name for file, text in texts.items() for key in said_in(text)}
            # Имена папок медиатеки places.rs выбирает раньше, чем произносит.
            said |= {key: file.name for file, text in texts.items() if file.name == "places.rs" for key in re.findall(r'"((?:disk|shelf)\.[a-z0-9.]+)"', text)}
            for language in ("en", "ru", "it"):
                known = set()
                for line in re.findall(rf'Language \{{\s*mark: "{language}"[^}}]*', texts[(program / "src/lib.rs").resolve()]):  # наборов слов бывает и два
                    files = [(program / "src" / path).resolve() for path in re.findall(r'include_str!\("([^"]+)"\)', line)]
                    all_keys = [key for file in files for key in every(file)]
                    known |= set(all_keys)
                    with self.subTest(program=program.name, language=language, files=len(files)):
                        self.assertEqual(sorted(key for key in set(all_keys) if all_keys.count(key) > 1), [], "слово написано дважды: видно будет только первое")
                with self.subTest(program=program.name, language=language):
                    self.assertEqual({key: where for key, where in said.items() if key not in known}, {})

    def test_languages_are_equal(self) -> None:
        for file in sorted({file for home in ("modules", "apps") for file in (host.OS_ROOT / home).rglob("en.txt") if file.parent.name != "layouts"}):  # раскладки клавиатуры — не слова
            for other in ("ru", "it"):
                with self.subTest(file=str(file.relative_to(host.OS_ROOT)), language=other):
                    self.assertEqual(keys(file) ^ keys(file.with_name(f"{other}.txt")), set())


if __name__ == "__main__":
    unittest.main()
