"""Модули форматов на стенде.

На плате модуль формата — программа на диске: служба formats читает её файл и просит ядро запустить. Ядро-заменитель чужих программ
не исполняет: за запущенную программу обычно говорит сама проверка. Здесь это делает Runner: как только formats запускает модуль
формата, он загружает в этот процесс настоящий код модуля, собранный для ПК. Поэтому разбирают картинки те же самые модули, что и на плате.
"""
import ctypes
import itertools
import os
import shutil
import threading
import time

import host

FORMATS = host.OS_ROOT / "formats"                                                      # исходники модулей форматов
PICTURES = ("jpeg", "png", "gif", "bmp", "webp", "svg")
SOUNDS = ("wav", "mp3", "flac", "ogg", "aac")


def needs(name: str) -> tuple:
    """Какие интерфейсы модуль называет в своём описании."""
    lines = (FORMATS / name / "module.txt").read_text(encoding="utf-8").splitlines()
    return tuple(line.split()[1] for line in lines if line.startswith("needs "))


def on_disk(*names: str, volume: str = "sys") -> dict:
    """Файлы модулей так, как они лежат на диске: путь → содержимое. program.elf здесь — одно описание: код подставит Runner."""
    files = {}
    for name in names:
        folder = f"/{volume}/SYSTEM31/FORMATS/{name.upper()}.format"
        files[f"{folder}/format.txt"] = (FORMATS / name / "format.txt").read_bytes()
        files[f"{folder}/program.elf"] = host.program_file(name=name, version="0.1.0", needs=needs(name))
    return files


def tree(*names: str) -> dict:
    """То же деревом папок — для дисков, которые описаны словарём: {"SYSTEM31": {"FORMATS": {…}}}."""
    out: dict = {}
    for path, data in on_disk(*names).items():
        at = out
        *folders, file = path.split("/")[2:]
        for folder in folders:
            at = at.setdefault(folder, {})
        at[file] = data
    return out


def write(app, *names: str, volume: str = "sys") -> None:
    """Положить модули на настоящий диск стенда. app — программа, которая умеет folder() и put() (tests/files/bench.py)."""
    made = set()
    for path, data in on_disk(*names, volume=volume).items():
        parts = path.split("/")
        for depth in range(3, len(parts)):
            folder = "/".join(parts[:depth])
            if folder not in made:
                made.add(folder)
                try:
                    app.folder(folder)
                except host.OsError:
                    pass                                                                # уже есть
        app.put(path, data)


NUMBER = itertools.count()                                                              # имя копии не повторяется: прежняя может быть ещё занята


class Runner:
    """Вместо ядра: исполняет модули форматов, которые запускает служба formats."""

    def __init__(self, *names: str) -> None:
        self.code = {name: host.build_module(FORMATS / name) for name in names}
        self.seen, self.live, self.started, self.running, self.faults = set(), [], [], True, 0
        self.thread = threading.Thread(target=self._loop, daemon=True)
        self.thread.start()

    def _loop(self) -> None:
        while self.running:
            for program in host.programs():
                if program.pointer.value in self.seen:
                    continue
                self.seen.add(program.pointer.value)
                if program.name not in self.code:
                    continue                                                            # за эту программу говорит сама проверка
                built = self.code[program.name]
                copy = built.parent / "copies" / f"{program.name}_{os.getpid()}_{next(NUMBER)}.dll"  # у каждого процесса — свои переменные
                copy.parent.mkdir(exist_ok=True)
                shutil.copyfile(built, copy)
                if error := host.host().host_run(program.pointer, str(copy)):
                    raise RuntimeError(f"{program.name}: библиотека не загрузилась: {ctypes.FormatError(error)} ({error}), {built}")
                self.started.append(program.name)
                self.live.append((program, copy, time.monotonic()))
            for entry in list(self.live):
                program, _, since = entry
                if time.monotonic() > since + 0.2 and host.host().host_threads(program.pointer) == 0:   # главная функция вернулась
                    self.faults += program.faults()
                    program.end()
                    self.live.remove(entry)
            time.sleep(0.005)

    def stop(self) -> int:
        """Закончить. Ответ — сколько раз модули форматов нарушили договор с ядром: должно быть 0."""
        self.running = False
        self.thread.join()
        faults = 0
        for program, _, _ in self.live:
            program.stop()
            faults += program.faults()
        return faults + self.faults
