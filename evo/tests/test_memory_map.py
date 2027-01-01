"""Проверка карты и её потребителей. Запуск из корня проекта через python -B evo/tests/test_memory_map.py."""

import re
import subprocess
import sys
import unittest
from dataclasses import replace
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import ram_map
sys.path.pop(0)


class MemoryMapTest(unittest.TestCase):
    def test_check_from_another_directory(self):
        run = subprocess.run(
            [sys.executable, "-B", "-X", "utf8", str(ram_map.ROOT / "evo/ram_map.py"), "--check"],
            cwd=Path(__file__).resolve().parent, capture_output=True, encoding="utf-8",
        )
        self.assertEqual(run.returncode, 0, run.stderr)

    def test_abi_and_pool(self):
        table = ram_map.roles(ram_map.AREAS)
        self.assertEqual(len(table), 256)
        self.assertLess(max(table), 64)
        self.assertEqual([at for at, role in enumerate(table) if role == 5], list(range(0x40, 0x80)))
        self.assertEqual(len(set(table)), len(ram_map.AREAS))
        self.assertEqual(table[0xC0:0xE8], bytes([13]) * 40)
        self.assertEqual(table[0xE8:0xF0], bytes([14, 15, 16, 17, 18, 19, 20, 20]))
        self.assertEqual(table[0xFC:], bytes([27, 28, 29, 30]))
        self.assertEqual(ram_map.roles(reversed(ram_map.AREAS)), table)

    def test_generated_tables_match_each_page(self):
        files = ram_map.outputs(ram_map.ROOT)
        self.assertIn("XMEM_MAP = 6", files["evo/MEMORY.md"])
        self.assertIn("arg[1] = XMEM_EVO", files["evo/MEMORY.md"])
        asm = files["evo/z80/ram_map.inc"]
        self.assertIn("RAM_POOL_FIRST equ #40", asm)
        self.assertIn("RAM_POOL_LAST equ #7F", asm)
        rust = files["os/modules/evo/src/ram_map.rs"]
        self.assertIn("pub const FIRST: usize = 0x40;", rust)
        self.assertIn("pub const COUNT: usize = 64;", rust)
        self.assertIn("pub const PAGE: usize = 16384;", rust)
        body = rust.split("pub const ROLES: [u8; 256] = [")[1].split("];")[0]
        fields = re.sub(r"//.*", "", body).split(",")
        rust_table = bytes(int(value) for value in fields if value.strip())
        self.assertEqual(rust_table, ram_map.roles(ram_map.AREAS))
        documented = []
        for line in files["evo/MEMORY.md"].splitlines():
            if line.startswith("| `#"):
                _, span, count, kib, code, *_ = line.split("|")
                pages = [int(n, 16) for n in re.findall(r"#([0-9A-F]{2})", span)]
                self.assertEqual(pages[0], len(documented))
                self.assertEqual(pages[-1] - pages[0] + 1, int(count))
                self.assertEqual(int(kib), 16 * int(count))
                documented.extend([int(code)] * int(count))
        self.assertEqual(bytes(documented), rust_table)

    def test_conflicts_and_gaps(self):
        for role, changes, error in (
            (13, {"last": 0xE8}, "Пересечение"),
            (18, {"last": 0xED}, "Пересечение"),
            (5, {"first": 0x3F}, "Пересечение"),
            (5, {"last": 0x7E}, "Пропущена"),
            (0, {"first": -1}, "границы"),
            (30, {"last": 256}, "границы"),
            (11, {"last": 0x7F}, "границы"),
            (13, {"code": 5}, "повторный"),
            (13, {"code": 64}, "код роли"),
        ):
            with self.subTest(role=role, changes=changes):
                areas = [replace(a, **changes) if a.code == role else a for a in ram_map.AREAS]
                with self.assertRaisesRegex(ValueError, error):
                    ram_map.roles(areas)

    def test_moving_pool_limit_without_a_gap_is_still_invalid(self):
        areas = [
            replace(a, first=0x41) if a.code == 5 else replace(a, last=0x40) if a.code == 10 else a
            for a in ram_map.AREAS
        ]
        with self.assertRaisesRegex(ValueError, "роль 5"):
            ram_map.roles(areas)

    def test_constants_in_each_consumer(self):
        read = Path.read_text
        for source, name, wrong in (
            ("os.asm", "BUF_PAGE", "BUF_PAGE equ #ED"),
            ("os.asm", "SND_PAGE", "SND_PAGE equ #40"),
            ("sysvars.asm", "SYS_PAGE", "SYS_PAGE equ #70"),
            ("plan.rs", "AGENT", "pub const AGENT: core::ops::RangeInclusive<u8> = 0xE8..=0xEE;"),
            ("plan.rs", "SHADOW2", "pub const SHADOW2: u8 = 0x40;"),
            ("disk.rs", "MEMORY_PAGE", "const MEMORY_PAGE: u8 = 0x60;"),
            ("disk.rs", "MEMORY", "const MEMORY: usize = 161 * TRACK;"),
            ("disk.rs", "TABLE_PAGE", "const TABLE_PAGE: u8 = 0xC0;"),
        ):
            def changed(path, *args, **kwargs):
                text = read(path, *args, **kwargs)
                if path.name != source:
                    return text
                return re.sub(rf"^(?:(?:pub )?const )?{name}\b.*$", wrong, text, flags=re.MULTILINE)

            with self.subTest(source=source, name=name), patch.object(Path, "read_text", changed):
                with self.assertRaisesRegex(ValueError, name):
                    ram_map.verify_sources(ram_map.ROOT, ram_map.AREAS)

    def test_public_map_contract(self):
        read = Path.read_text
        for name in ("XMEM_MAP", "XMEM_PAGE", "XMEM_EVO", "XMEM_ROLE", "XMEM_AVAILABLE", "XMEM_TAKEN"):
            def changed(path, *args, **kwargs):
                text = read(path, *args, **kwargs)
                if path.name != "xmem.h":
                    return text
                return re.sub(rf"\b{name}\s*=\s*\d+", f"{name} = 42", text)

            with self.subTest(name=name), patch.object(Path, "read_text", changed):
                with self.assertRaisesRegex(ValueError, name):
                    ram_map.generate(ram_map.ROOT, check=True)

    def test_check_reports_all_stale_files_without_writing(self):
        with patch.object(Path, "read_bytes", return_value=b"old"), patch.object(Path, "write_bytes") as write:
            with self.assertRaises(ValueError) as caught:
                ram_map.generate(ram_map.ROOT, check=True)
            for name in ("MEMORY.md", "ram_map.inc", "ram_map.rs"):
                self.assertIn(name, str(caught.exception))
            write.assert_not_called()

    def test_check_does_not_create_missing_files(self):
        with patch.object(Path, "is_file", return_value=False), patch.object(Path, "write_bytes") as write:
            with self.assertRaisesRegex(ValueError, "ram_map.inc"):
                ram_map.generate(ram_map.ROOT, check=True)
            write.assert_not_called()


if __name__ == "__main__":
    unittest.main()
