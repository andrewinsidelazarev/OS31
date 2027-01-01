"""Клиент files 2.5 для независимых проверок на образах дисков."""
import struct
import time
from types import SimpleNamespace

from bench import F


FIELDS = """status done phase permille elapsed_ms read_kb total_sectors sector_size cluster_size
 clusters free bad lost cross_links cycles broken sizes names
files dirs mismatch boot_errors bitmap_errors fsinfo fsinfo_errors unreadable first_bad
errors warnings fixed system complete flags first_cluster dirty upcase_errors bytes_lo bytes_hi first_issue
scanned retries max_ms last_bad""".split()
RESULT = struct.Struct("<i" + "I" * (len(FIELDS) - 1))


def start(app, path="/evo", *, full=False, repair=False):
    flags = (F["AUDIT_FULL"] if full else 0) | (F["AUDIT_REPAIR"] if repair else 0)
    return app.path("AUDIT_START", path, flags)[0][0]


def poll(app, token, path="/evo"):
    data = app.path("AUDIT_POLL", path, token, room=RESULT.size)[1]
    return SimpleNamespace(**dict(zip(FIELDS, RESULT.unpack(data))))


def finish(app, token, path="/evo", *, timeout=30):
    end = time.monotonic() + timeout
    last = 0
    while True:
        report = poll(app, token, path)
        assert last <= report.permille <= 1000, report
        if report.done:
            return report
        last = report.permille
        if time.monotonic() > end:
            app.path("AUDIT_CANCEL", path, token)
            raise TimeoutError(report)
        time.sleep(0.005)


def audit(app, path="/evo", *, full=False, repair=False):
    return finish(app, start(app, path, full=full, repair=repair), path)
