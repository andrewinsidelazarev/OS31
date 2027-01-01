"""Общее для проверок служб Evo: компьютер с дисками, OS.SPG на нём и службы ОС на том конце провода."""
import os
import sys
from pathlib import Path

os.environ.setdefault("OS_TEST_DIR", r"E:\zx\cache\tmp\s31os\bench_z80")
sys.path[:0] = [str(Path(__file__).resolve().parent)]

import bench                                                                            # noqa: E402,F401
import test_os_z80 as base                                                              # noqa: E402
from bench import SECOND, Evo, Services                                                 # noqa: E402
from evo_model import Blocks, IdeDisk, SdCard                                           # noqa: E402,F401
from identity import ide_identity, sd_identity                                          # noqa: E402,F401
from test_os_z80 import IDE, NEMO_M, NEMO_S, RS232, SD1, SD2, SMUC_M, SMUC_S            # noqa: E402,F401


class EvoTest(base.OsTest):
    """Компьютер с дисками и OS.SPG, а на том конце провода — службы ОС."""

    MACHINE = Evo

    def machine(self, *numbers: int, sectors: int = 1 << 23, start: bool = True, **options):
        e = self.last = self.disks(*numbers, **options)
        for number in numbers:
            self.describe(e, number, sectors, 1000 + number)
        f = Services(e)
        e.connect(f)
        e.start_agent(self.code)
        if start:
            self.meet(e, f)
        return e, f

    def describe(self, e, number: int, sectors: int, serial: int) -> None:
        e.disk[number].sectors = sectors
        if number in (SD1, SD2):
            sd_identity(e.sd[number == SD2], sectors, serial)
        else:
            ide_identity((e.nemo.disks if number in (NEMO_M, NEMO_S) else e.smuc.disks)[(NEMO_M, NEMO_S, SMUC_M, SMUC_S).index(number) & 1],
                         sectors, f"SN{serial}")

    def meet(self, e, f, seconds: float = 6) -> None:
        session = f.session
        end = e.now + int(seconds * SECOND)
        while f.session in (0, session):
            self.assertLess(e.now, end, "агент не поздоровался")
            f.run(0.01)

    def old_agent(self, *numbers: int, **options):
        """То же, что machine, но служба evo думает, что OS.SPG — версии 0.4: приказа «записать и сверить» у той нет, и служба
        пишет по-прежнему — приказом записи и приказом чтения. Сама OS.SPG — нынешняя: прежние приказы она исполняет как раньше."""
        e, f = self.machine(*numbers, start=False, **options)
        f.mangle = lambda code, payload: payload[:2] + b"\4" + payload[3:] if code == 0x47 else payload
        self.meet(e, f)
        f.mangle = None
        assert f.state()["version"] == 4
        return e, f

    def restart(self, e, f) -> None:
        """Сброс Evo: агента запустили заново. Прошивка работает дальше."""
        e.slave.select(False)
        e.tx.clear(), e.rx.clear()
        e.hsint, e.vsint, e.intmask = 0, 0, 1
        e.start_agent(self.code)
        self.meet(e, f)
