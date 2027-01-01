"""ffmpeg на этом ПК: он делает файлы для проверок и служит эталоном."""
import os
import shutil
import subprocess
from pathlib import Path

FFMPEG = shutil.which("ffmpeg") or next(Path(os.environ["LOCALAPPDATA"]).glob("Microsoft/WinGet/Packages/Gyan.FFmpeg*/**/bin/ffmpeg.exe"), "ffmpeg")


def ffmpeg(*args, data: bytes = b"") -> bytes:
    done = subprocess.run([str(FFMPEG), "-hide_banner", "-loglevel", "error", "-nostdin" if not data else "-y", *map(str, args)], input=data or None, capture_output=True, timeout=80)
    if done.returncode:
        raise RuntimeError(done.stderr.decode(errors="replace")[-600:])
    return done.stdout
