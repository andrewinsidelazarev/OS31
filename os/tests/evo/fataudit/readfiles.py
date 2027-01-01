"""Чтение файлов FAT, отчёт только на другом диске."""
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import stat
import sys
import time
import zlib
import validate


def scan(root, report, expected_size):
    root, report = Path(root).resolve(strict=True), Path(report).resolve()
    if not root.is_dir() or root.drive.lower() == report.drive.lower() or report.is_relative_to(root):
        raise ValueError("Отчёт и проверяемые файлы должны быть на разных дисках")
    if shutil.disk_usage(root).total != expected_size:
        raise ValueError("Размер тома изменился")
    device = root.stat().st_dev
    folder = Path("\\\\?\\" + str(root)) if os.name == "nt" else root
    report.mkdir(parents=True, exist_ok=True)
    total = {"dirs": 0, "files": 0, "bytes": 0, "read": 0, "read_bytes": 0, "zero": 0,
             "errors": 0, "skipped": 0, "changed": 0, "ok": 0, "bad": 0, "skip": 0}
    start = mark = time.monotonic()
    work = [folder]
    with (report / "files.jsonl").open("x", encoding="utf-8") as log:
        def record(path, state, **values):
            log.write(json.dumps(dict(path=path.relative_to(folder).as_posix(), state=state, **values)) + "\n")
            if state not in ("file", "dir"):
                total[state] += 1
                log.flush()

        def progress():
            nonlocal mark
            now = time.monotonic()
            if now - mark < 15:
                return
            mark = now
            log.flush()
            print(f"{now-start:.0f} с, {total['read']} файлов, {total['read_bytes'] / 2**20:.1f} МиБ, "
                  f"ошибок {total['errors']}, пропущено {total['skipped']}", flush=True)

        while work:
            current = work.pop()
            if root.stat().st_dev != device:
                raise RuntimeError("Носитель сменился")
            try:
                with os.scandir(current) as listing:
                    entries = sorted(listing, key=lambda x: x.name.casefold())
            except OSError as err:
                record(current, "errors", where="list", error=str(err))
                continue
            total["dirs"] += 1
            record(current, "dir")
            subdirs = []
            for entry in entries:
                path = Path(entry.path)
                try:
                    info = entry.stat(follow_symlinks=False)
                    if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
                        record(path, "skipped", reason="reparse point")
                        continue
                    if stat.S_ISDIR(info.st_mode):
                        subdirs.append(path)
                        continue
                    if not stat.S_ISREG(info.st_mode):
                        record(path, "skipped", reason="not a regular file")
                        continue
                    total["files"] += 1
                    total["bytes"] += info.st_size
                    total["zero"] += info.st_size == 0
                    sha = hashlib.sha256()
                    seen = crc = 0
                    keep = validate.wanted(entry.name)
                    buf = io.BytesIO() if keep and info.st_size <= 64 << 20 else None
                    with path.open("rb", buffering=0) as source:
                        while block := source.read(1 << 20):
                            sha.update(block)
                            crc = zlib.crc32(block, crc)
                            seen += len(block)
                            if buf is not None:
                                if seen <= 64 << 20:
                                    buf.write(block)
                                else:
                                    buf = None
                            total["read_bytes"] += len(block)
                            progress()
                        last = os.fstat(source.fileno())
                    if seen != info.st_size or last.st_size != info.st_size or last.st_mtime_ns != info.st_mtime_ns:
                        record(path, "changed", size=info.st_size, read=seen, final=last.st_size)
                        continue
                    total["read"] += 1
                    extra = {}
                    if keep:
                        check, detail = "skip", "Файл больше 64 МиБ"
                        if buf is not None:
                            buf.seek(0)
                            try:
                                check, detail = validate.check(entry.name, buf)
                            except Exception as exc:
                                check, detail = "skip", str(exc)
                        total[check] += 1
                        extra = dict(check=check, detail=detail)
                    record(path, "file", size=seen, mtime_ns=last.st_mtime_ns, sha256=sha.hexdigest(), crc32=f"{crc:08X}", **extra)
                except OSError as err:
                    record(path, "errors", where="read", error=str(err))
                progress()
            work.extend(reversed(subdirs))
    total["seconds"] = round(time.monotonic() - start, 3)
    print(total, flush=True)
    (report / "summary.json").write_text(json.dumps(total, indent=2), encoding="utf-8")
    return total


if __name__ == "__main__":
    result = scan(sys.argv[1], sys.argv[2], int(sys.argv[3]))
    raise SystemExit(int(any(result[k] for k in ("errors", "skipped", "changed", "bad"))))
