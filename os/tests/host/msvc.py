"""Где на этом компьютере компилятор Microsoft C++."""
import pathlib
import subprocess

VSWHERE = pathlib.Path(r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe")


def find_vcvars() -> pathlib.Path | None:
    if not VSWHERE.exists():
        return None
    result = subprocess.run([str(VSWHERE), '-products', '*', '-latest', '-find',
                             r'VC\Auxiliary\Build\vcvars64.bat'],
                            capture_output=True, text=True)
    path = result.stdout.strip().splitlines()
    return pathlib.Path(path[0]) if path else None


def short(path: pathlib.Path) -> str:
    """Короткий 8.3-путь: cmd.exe читает .bat в OEM-кодировке, и кириллица
    профиля в пути до исходников ломает команду."""
    import ctypes
    buffer = ctypes.create_unicode_buffer(32768)
    if not ctypes.windll.kernel32.GetShortPathNameW(str(path), buffer, len(buffer)):
        return str(path)
    return buffer.value
