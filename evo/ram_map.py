"""Карта физических страниц ZX Evolution. python evo/ram_map.py [--check]."""

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PAGE = 16 * 1024
PAGES = 256
POOL = 5


@dataclass(frozen=True)
class Area:
    code: int
    first: int
    last: int
    role: str
    owner: str
    lifetime: str

    @property
    def count(self):
        return self.last - self.first + 1


# Обе границы входят. Код передаётся по ABI и не зависит от порядка строк.
# Владелец и срок описывают штатное назначение, а не текущее содержимое.
AREAS = (
    Area(0, 0x00, 0x00, "Обычное окно #C000, верх hobeta", "Загрузчик, программа", "Запуск и работа программы"),
    Area(1, 0x01, 0x01, "Нижняя память ZX", "Программа", "Резерв совместимости"),
    Area(2, 0x02, 0x02, "Код, стек, переменные и прерывания в #8000", "OS.SPG", "До передачи управления"),
    Area(3, 0x03, 0x04, "Нижняя память ZX", "Программа", "Резерв совместимости"),
    Area(4, 0x05, 0x05, "Экран ZX в #4000, системные переменные", "BIOS, агент, загрузчик", "Загрузка, сообщения и передача управления"),
    Area(6, 0x06, 0x06, "Нижняя память ZX", "Программа", "Резерв совместимости"),
    Area(7, 0x07, 0x07, "Второй экран ZX, загрузчик QC", "Программа, evorun", "QC при запуске дискеты через BOOT"),
    Area(8, 0x08, 0x11, "Расширенная память ZX", "Программа", "Резерв адресации через #7FFD"),
    Area(9, 0x12, 0x12, "Промежуточная копия переменных BASIC", "boot.$C", "От SysSave до SysKeep, затем резерв ZX"),
    Area(10, 0x13, 0x3F, "Расширенная память ZX", "Программа", "Резерв адресации через #7FFD"),
    Area(POOL, 0x40, 0x7F, "Пул с временной выдачей", "Служба evo", "Только при доступном агенте, до начала загрузки"),
    Area(11, 0x80, 0xA0, "Резерв расширения", "Система", "В пул не выдаётся"),
    Area(12, 0xA1, 0xBF, "Промежуточные образы TAP, SNA, Z80", "Wild Commander", "Резерв плагина TAP/SNA Mounter"),
    Area(13, 0xC0, 0xE7, "RAM-диск TR-DOS для TRD или SCL", "VDOS, Mounter", "Постоянный резерв, включая тёплый RESET"),
    Area(14, 0xE8, 0xE8, "Текстовый экран", "OS.SPG", "Весь срок работы агента"),
    Area(15, 0xE9, 0xE9, "Шрифт текстового экрана", "OS.SPG", "Весь срок работы агента"),
    Area(16, 0xEA, 0xEA, "Копия системных переменных BASIC", "OS.SPG", "От SysKeep до передачи управления"),
    Area(17, 0xEB, 0xEB, "Резерв агента", "OS.SPG", "Весь срок работы агента"),
    Area(18, 0xEC, 0xEC, "Буфер секторов SD и IDE, DMA", "OS.SPG", "Весь срок работы агента"),
    Area(19, 0xED, 0xED, "Кольцевой буфер звуковых команд", "OS.SPG", "Весь срок работы агента, включая паузы"),
    Area(20, 0xEE, 0xEF, "Резерв агента", "OS.SPG", "Весь срок работы агента"),
    Area(21, 0xF0, 0xF3, "Системные страницы WC", "Wild Commander", "Резерв до перехода в WC"),
    Area(22, 0xF4, 0xF4, "Упакованный блок SPG", "Загрузчик, evorun", "Предпочтительное место при распаковке"),
    Area(23, 0xF5, 0xF5, "Тень страницы #05", "Загрузчик, evorun", "До финального копирования SPG"),
    Area(24, 0xF6, 0xF6, "Тень страницы #02", "Загрузчик, evorun", "До финального копирования SPG, hobeta или WC"),
    Area(25, 0xF7, 0xF7, "Код последнего шага", "Загрузчик, evorun", "До перехода в программу"),
    Area(26, 0xF8, 0xFB, "Системные страницы WC", "Wild Commander", "Резерв до перехода в WC"),
    Area(27, 0xFC, 0xFC, "Таблицы секторов A и B", "VDOS, Mounter", "Резерв дисководов, включая тёплый RESET"),
    Area(28, 0xFD, 0xFD, "Таблицы секторов C и D", "VDOS, Mounter", "Резерв дисководов, включая тёплый RESET"),
    Area(29, 0xFE, 0xFE, "Модуль 2 виртуального дисковода", "VDOS, Mounter", "Резерв дисководов, включая тёплый RESET"),
    Area(30, 0xFF, 0xFF, "Эмулятор контроллера ВГ93", "VDOS, Mounter", "Резерв дисководов, включая тёплый RESET"),
)


def roles(areas):
    """Каждая ячейка ответа ABI имеет ровно одну статическую роль."""
    result = [None] * PAGES
    codes = set()
    for area in areas:
        if not 0 <= area.code < 64 or area.code in codes:
            raise ValueError(f"Недопустимый или повторный код роли {area.code}")
        codes.add(area.code)
        if not 0 <= area.first <= area.last < PAGES:
            raise ValueError(f"Неверные границы роли {area.code}")
        for page in range(area.first, area.last + 1):
            if result[page] is not None:
                raise ValueError(f"Пересечение на #{page:02X} у ролей {result[page]} и {area.code}")
            result[page] = area.code
    if None in result:
        raise ValueError(f"Пропущена страница #{result.index(None):02X}")
    if POOL != 5 or [i for i, code in enumerate(result) if code == POOL] != list(range(0x40, 0x80)):
        raise ValueError("По ABI роль 5 принадлежит только страницам #40…#7F")
    if len(result) != 256 or len(result) * PAGE != 4 * 1024 * 1024:
        raise ValueError("Размер памяти Evo должен быть 4 МиБ из 256 страниц")
    return bytes(result)


def verify_sources(root, areas):
    """Сверить назначения с потребителями, включая последнюю страницу RAM-диска."""
    by_code = {area.code: area for area in areas}
    sources = {}

    def verify(path, pattern, name, expected):
        if path not in sources:
            sources[path] = (root / path).read_text(encoding="utf-8")
        found = re.findall(pattern, sources[path], flags=re.MULTILINE)
        if len(found) != 1 or int(found[0].replace("#", "0x"), 0) != expected:
            raise ValueError(f"{path} — проверьте {name}, ожидается {expected:#x}, найдено {found}")

    def asm(file, name, expected, directive="equ"):
        pattern = rf"^[ \t]*{name}[ \t]+{directive}[ \t]+(#[0-9A-Fa-f]+|[0-9]+)[ \t]*(?:;.*)?$"
        verify("evo/z80/" + file, pattern, name, expected)

    for name, code in (("OWN_FIRST", 14), ("TXT_PAGE", 14), ("SYS_KEEP", 16), ("BUF_PAGE", 18), ("SND_PAGE", 19)):
        asm("os.asm", name, by_code[code].first)
    asm("os.asm", "OWN_LAST", by_code[20].last)
    asm("os.asm", "SpgPage2:", by_code[2].first, "db")
    asm("os.asm", "SpgPage3:", by_code[0].first, "db")
    asm("sysvars.asm", "SYS_PAGE", by_code[9].first)
    if by_code[15].first != (by_code[14].first ^ 1):
        raise ValueError("Страница шрифта должна быть TXT_PAGE xor 1")

    plan = "os/modules/evorun/src/plan.rs"
    disk = "os/modules/evorun/src/disk.rs"

    def rust(path, name, expected, suffix=""):
        verify(path, rf"^\s*(?:pub\s+)?const\s+{name}\s*:\s*[^=;]+?=\s*(0x[0-9A-Fa-f]+|[0-9]+){suffix}\s*;", name, expected)

    rust(plan, "PAGE", PAGE)
    for name, code in (("PACKED", 22), ("SHADOW5", 23), ("SHADOW2", 24), ("LAST", 25)):
        rust(plan, name, by_code[code].first)
    agent = r"^\s*pub\s+const\s+AGENT\s*:[^=;]+?=\s*"
    verify(plan, agent + r"(0x[0-9A-Fa-f]+)\s*\.\.=", "AGENT.first", by_code[14].first)
    verify(plan, agent + r"0x[0-9A-Fa-f]+\s*\.\.=\s*(0x[0-9A-Fa-f]+)\s*;", "AGENT.last", by_code[20].last)
    for name, code in (("EMULATOR_PAGE", 30), ("MODULE_PAGE", 29), ("TABLE_PAGE", 27), ("LOADER_PAGE", 7), ("MEMORY_PAGE", 13)):
        rust(disk, name, by_code[code].first)
    rust(disk, "TABLE", PAGE // 2)
    rust(disk, "SECTOR", 256)
    rust(disk, "TRACK", 16, r"\s*\*\s*SECTOR")
    rust(disk, "MEMORY", by_code[13].count * PAGE // (16 * 256), r"\s*\*\s*TRACK")

    for name, value in (("XMEM_PAGE", PAGE), ("XMEM_EVO", 1), ("XMEM_MAP", 6),
                        ("XMEM_ROLE", 63), ("XMEM_AVAILABLE", 64), ("XMEM_TAKEN", 128)):
        pattern = rf"\b{name}\s*=\s*(0x[0-9A-Fa-f]+|[0-9]+)(?=\s*(?:[,}}]|/\*))"
        verify("os/abi/xmem.h", pattern, name, value)


def document(areas):
    rows = []
    for a in areas:
        span = f"#{a.first:02X}" + (f"…#{a.last:02X}" if a.count > 1 else "")
        rows.append(f"| `{span}` | {a.count} | {a.count * PAGE // 1024} | {a.code} | {a.role} | {a.owner} | {a.lifetime} |")
    return """<!-- Файл создаёт ram_map.py. Править карту в генераторе. -->
# Физическая память ZX Evolution в OS31

В Evo 256 страниц по 16 КиБ, всего 4 МиБ. Обе границы диапазонов включены.
Номера страниц шестнадцатеричные, коды ролей десятичные. Адрес физического
байта равен номеру страницы, умноженному на 16384, плюс смещение от 0 до 16383.

| Страницы | Количество | КиБ | Код | Назначение | Владелец | Срок |
|---|---:|---:|---:|---|---|---|
""" + "\n".join(rows) + """
| **Всего** | **256** | **4096** | | | | |

## Как прочитать карту

Вызов службы [xmem](../os/abi/xmem.h) с кодом `XMEM_MAP = 6` и драйвером
`arg[1] = XMEM_EVO` возвращает 256 байт даже при закрытом пуле. Индекс байта
совпадает с номером физической страницы. Младшие шесть бит (`байт & XMEM_ROLE`)
содержат код из таблицы. Только у пула с кодом 5 бит 6 (`XMEM_AVAILABLE`)
показывает доступность пула в этом сеансе, бит 7 (`XMEM_TAKEN`) отмечает
выданную страницу. В `ret` приходят число доступных страниц с учётом выданных,
число свободных, размер страницы и номер сеанса. Нулевой сеанс означает,
что устройство недоступно.
Снимок карты сам по себе прав на запись не даёт. Роли вне пула описывают
резерв. Сведения об активном монтировании в ответ не входят.

Например, для страницы `#40` значение `0x05` означает закрытый пул,
`0x45` — доступный пул и невыданную страницу. Проверяйте занятость
по биту 7 отдельно. Код 0 обозначает страницу `#00` и не служит
признаком свободной памяти.

В консоли команда `xmem` показывает состояние и карту. После номера страницы
или диапазона следует код роли. Знак `+` отмечает свободные страницы, `*` —
выданные. Квота одного процесса составляет 1/4 пула, то есть 16 страниц
(256 КиБ) из 64. Команда `xmem test` берёт две страницы, проверяет начальные
нули, запись и чтение 32 КиБ, затем частичную запись и чтение через границу
страниц. Время в микросекундах относится к обмену полным блоком через SDK.
Перед выводом результата консоль возвращает блок службе.

## Когда доступен пул

Страницы `#40…#7F` занимают 1024 КиБ по физическим адресам `#100000…#1FFFFF`.
У порта `#7FFD` даже в режиме 1024 КиБ номер страницы ограничен `#3F`.
Регистры TS-Conf PAGE0…PAGE3 принимают все восемь бит. Поэтому нижняя
граница защищает от обычного переключения банков ZX, но программа TS-Conf
может занять любую страницу.

При первой команде `PUT`, `FETCH`, `CALL`, `START` или `RUN_WC` выдача
полностью блокируется до перезапуска OS.SPG. Загрузчик пишет в память
ещё до `START`. Отмена загрузки и повторное установление связи сами по себе
не возвращают доступ. После потери сеанса старые выдачи использовать нельзя.

## Агент, диски и звук

* [Агент](z80/os.asm) занимает страницу `#02` и весь диапазон `#E8…#EF`,
  включая запасные страницы. [Загрузчик](z80/sysvars.asm) сохраняет
  `#5C00…#5FFF` из страницы `#05` во временной `#12`, затем агент переносит
  эту копию в `#EA`.
* [Дисковые команды](z80/shared/blk_serve.asm) используют один буфер `#EC`
  для обеих SD, IDE Nemo и SMUC. [STORE_SD](z80/os_store.asm) может занять
  все 32 сектора по 512 байт, поэтому у буфера нет гарантированно свободного хвоста.
* [Звуковое прерывание](z80/os_sound.asm) временно подключает кольцо `#ED`
  в окно `#C000`, затем возвращает страницу из `SpgPage3`. При смене окна
  [TextWindow](z80/os_text.asm) сначала обновляет эту ячейку, затем пишет
  в PAGE3 (`#13AF`). Память самой карты General Sound учитывается отдельно.

У звука и дисков разные физические страницы, но одно окно процессора.
Приём через DMA требует согласовать обращение с кэшем Z80 перед чтением
данных процессором. Для этого в [драйвере SPI](z80/shared/zifi_spi.asm)
есть `SpiLink_Sweep`. Размеры буферов и номера страниц нельзя переносить
из этой карты на ESP или Tang. У них собственная память.

## Виртуальный дисковод и запуск программ

[План дискеты](../os/modules/evorun/src/disk.rs) использует виртуальный
дисковод TR-DOS (VDOS). В доступном напрямую TRD на SD Evo или IDE Nemo
данные остаются в файле. Для дисковода A в первой половине `#FC` помещаются
2048 номеров секторов, до 1 МиБ образа. Остальные половины страниц
`#FC…#FD` зарезервированы под B, C и D. Все SCL и TRD без прямого доступа
(включая SMUC, Tang и архивы) используют RAM-диск `#C0…#E7`. Его размер
равен 160 дорожкам по 16 секторов по 256 байт. Для SCL первая дорожка
строится из каталога, затем копируются данные. Изменения RAM-диска
автоматически в исходный файл не записываются.

[Последний шаг](z80/fin_img.asm) включает виртуальный дисковод A через
`#29AF` и сохраняет маску в ячейке NVRAM `#B0`. Резерв дисковода остаётся
даже после тёплого RESET. Это не гарантия сохранности содержимого дискеты.

[Загрузчик SPG](../os/modules/evorun/src/spg.rs) выбирает страницы по
[плану](../os/modules/evorun/src/plan.rs). Если предпочтительные `#F4…#F7`
нужны программе, он берёт другие свободные страницы. Блоки для занятых
агентом страниц ждут в тенях, [финальный код](z80/fin_spg.asm) переносит
их на место после передачи управления. У [hobeta](../os/modules/evorun/src/hobeta.rs)
окна используют `#05`, тень `#F6` для `#02` и `#00`.

После передачи управления Wild Commander действует его собственная карта.
В ней резерв TAP/SNA занимает `#A1…#BF`, RAM-диск Mounter — `#C0…#E7`,
расширения улучшенного WC — `#E8…#EF`, системные страницы — `#F0…#FF`.
Роли `#E8…#EB` тогда меняются на CORE32, метаданные WMF, проверку носителя
и защиту записи SD соответственно. Агент в этот момент уже не работает.

## Обновление

Единственный источник таблицы — [ram_map.py](ram_map.py). Из корня проекта
запустите `python evo/ram_map.py` для обновления документа, констант Z80
и массива Rust. Команда `python evo/ram_map.py --check` проверяет покрытие,
границы, согласованность с агентом, загрузчиками и ABI xmem, а также все три файла
без записи на диск.
"""


def outputs(root):
    table = roles(AREAS)
    verify_sources(root, AREAS)
    pool = next(area for area in AREAS if area.code == POOL)
    asm = (
        "; Generated by evo/ram_map.py. Inclusive physical page numbers.\n"
        f"RAM_POOL_FIRST equ #{pool.first:02X}\n"
        f"RAM_POOL_LAST equ #{pool.last:02X}\n"
    )
    rust = (
        "// Generated by evo/ram_map.py. See evo/MEMORY.md.\n"
        f"pub const FIRST: usize = 0x{pool.first:02X};\n"
        f"pub const COUNT: usize = {pool.count};\n"
        f"pub const PAGE: usize = {PAGE};\n"
        "pub const ROLES: [u8; 256] = [\n"
    )
    for first in range(0, PAGES, 16):
        rust += "    " + ", ".join(map(str, table[first:first + 16])) + f", // #{first:02X}..#{first + 15:02X}\n"
    return {
        "evo/MEMORY.md": document(AREAS),
        "evo/z80/ram_map.inc": asm,
        "os/modules/evo/src/ram_map.rs": rust + "];\n",
    }


def generate(root, check):
    stale = []
    for name, text in outputs(root).items():
        path = root / name
        data = text.encode("utf-8")
        if path.is_file() and path.read_bytes() == data:
            continue
        if check:
            stale.append(name)
        else:
            path.write_bytes(data)
    if stale:
        raise ValueError("Обновите файлы командой python evo/ram_map.py — " + ", ".join(stale))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="проверить без изменения файлов")
    args = parser.parse_args()
    try:
        generate(ROOT, args.check)
    except (ValueError, KeyError, OSError) as exc:
        print(f"ram_map.py — {exc}", file=sys.stderr)
        return 1
    print("Карта Evo проверена. 256 страниц, 4096 КиБ.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
