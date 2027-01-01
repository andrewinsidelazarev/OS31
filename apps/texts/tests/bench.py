"""Инструменты для проверок ядра на ПК."""
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / "target"
FONTS = Path(r"C:\Windows\Fonts")              # Liberation, Noto и DejaVu ставит сюда LibreOffice
PROBE = WORK / "release" / "probe.exe"
_built = False


def probe(*args: str) -> str:
    """Запустить щуп. В первый раз за запуск проверок он собирается заново: Cargo сам видит, менялись ли исходники."""
    global _built
    if not _built:
        env = dict(os.environ, CARGO_TARGET_DIR=str(WORK), CARGO_NET_OFFLINE="true")
        done = subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path", str(ROOT / "tools/probe/Cargo.toml")],
                              capture_output=True, text=True, encoding="utf-8", errors="replace", env=env)
        if done.returncode:
            raise RuntimeError(done.stderr[-4000:])
        _built = True
    done = subprocess.run([str(PROBE), *args], capture_output=True, text=True, encoding="utf-8", errors="replace")
    if done.returncode:
        raise RuntimeError(f"probe {' '.join(args)}\n{done.stderr[-3000:]}")
    return done.stdout
