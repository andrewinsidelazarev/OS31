"""Настоящая служба files для рабочего стола: /sys и /evo на дисках в памяти ПК."""
import sys
import time
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parent.parent / "files"))

import host                                                                             # noqa: E402
import images                                                                           # noqa: E402
from bench import App, F                                                                # noqa: E402
from host import ABI, Client, Disk, Module                                              # noqa: E402


class RealDisks:
    """trees — что лежит на дисках: evo={"GAMES": {}, "Письмо.txt": b"…"}."""

    def __init__(self, flags: int | None = None, **trees) -> None:
        trees.pop("sys", None)
        self.system = Disk(1024, 4096, ABI["BLOCK_FLAG_ERASE"])                         # 4 МБ: на диске ОС лежит и копия обоев
        self.system.load(b"\xFF" * (1024 * 4096))
        self.kernel = Client("kernel", host.DRIVER)
        self.system.port(self.kernel, "block.system")
        self.files = Module("files")
        self.app = App()                                                                # глазами этой программы проверка смотрит, что стало на дисках
        self.source = Client("evodisk", host.SERVICE, "disk.source")
        self.link, self.disks = self.source.open("files"), {}
        for name, tree in trees.items():
            self.attach(name, tree, flags)
        self.ready(*trees)

    def attach(self, name: str, tree: dict, flags: int | None = None) -> None:
        image = images.make("fat16", tree)
        disk = Disk(len(image) // 512, 512, flags)
        disk.load(image)
        port = disk.port(self.source)
        number = self.source.call(self.link, F["ATTACH"], 0, data=name.encode(), give=port)[0][0]
        self.disks[name] = disk, number

    def ready(self, *names: str) -> None:
        while any(self.app.volumes().get(name, {}).get("state") in (None, F["VOLUME_UNKNOWN"]) for name in names):
            time.sleep(0.005)

    def find(self, path: str) -> dict | bytes | None:
        """Папка приложения глазами поддельной службы programs, а игра — глазами evorun."""
        try:
            names = self.app.list(path)
        except host.OsError:
            try:
                return self.app.get(path)
            except host.OsError:
                return None
        return {name: self.app.get(f"{path}/{name}") for name in names if name == "program.elf"}

    def detach(self, name: str) -> None:
        self.source.call(self.link, F["DETACH"], self.disks.pop(name)[1])

    def stop(self) -> None:
        for part in (self.app, self.source, self.files, self.kernel):
            part.stop()
