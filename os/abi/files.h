/*
 * Интерфейс files, версия 2.8: файлы всех дисков ОС. Даёт служба files.
 *
 * ПУТЬ — UTF-8, начинается с имени тома: /sys/settings.txt, /evo/GAMES/boot.$C. Нуль в конце не нужен: длина
 * известна. «/» — список томов. Точки «.» и «..», двойные и последние черты служба убирает сама. На томах FAT32 и
 * exFAT большие и малые буквы в именах — одно и то же, на /sys — разные.
 *
 * ТОМА. /sys — диск самой ОС во flash (LittleFS). Остальные появляются, когда дисковый модуль сообщает о своём
 * диске (FILES_ATTACH): первый раздел диска evo — том /evo, второй — /evo-p2. Читаются FAT12, FAT16, FAT32 и exFAT.
 *
 * ПОЛКИ. Том с признаком FILES_VOLUME_SHELF — не диск: на нём только папки и ссылки на файлы других дисков. Такие тома держит библиотека:
 * /media, /pictures, /documents, /programs. Программе это всё равно, путь на полке открывается как любой другой. Но тому, кто обходит все
 * диски, полки надо пропускать: всё, что на них стоит, он и так встретит. Менять полку нельзя: OS_E_READ_ONLY. С версии 2.3.
 *
 * АРХИВЫ. Архив — это ещё и папка: /evo/GAMES.ZIP/ELITE/readme.txt открывается, как любой другой путь, а FILES_LIST показывает, что в архиве
 * лежит. Сам архив при этом остаётся файлом: FILES_STAT говорит «файл», и тот, кто обходит все папки, внутрь не зайдёт.
 * Менять архив так нельзя: OS_E_READ_ONLY. Кто распаковывает — в inside.h. С версии 2.4.
 *
 * СВОИ ПАПКИ. У приложения с диска их две, и прав для них не нужно. /app — само приложение: программа, картинки, уровни; только читать.
 * /data — его записи и настройки: и читать, и писать. Папка на диске появляется, когда приложение записывает туда первый файл, а до
 * этого выглядит пустой. На карте это каталог data внутри пакета .app, а у приложений самой ОС — в /sys/data. Где эти папки на самом
 * деле, решает служба programs (programs.h). Она может сделать копию приложения на диске
 * побыстрее: тогда /app — это копия, а пропала она или диск с ней — снова само приложение; файлы, открытые в тот миг, ответят
 * OS_E_NO_MEDIA, и их надо открыть заново. С версии 2.2.
 *
 * ССЫЛКИ. Символическая ссылка (ярлык) — запись «дальше по такому-то пути»: файлу или папке, в том числе на другом диске. Служба
 * проходит по ней сама: программа открывает ссылку и получает то, на что она указывает. Путь в ссылке — полный (/evo/GAMES) или от
 * папки, где лежит ссылка (../GAMES). Прав ссылка не добавляет: по ней программа попадёт только туда, куда могла бы и сама.
 * FILES_REMOVE и FILES_RENAME действуют на саму ссылку; FILES_ITSELF — тоже для открытия, вида, времени. Цели нет, или ссылки ведут по
 * кругу, — OS_E_NOT_FOUND. FAT32 и exFAT ссылок не знают, поэтому на диске это файл XSym в 1067 байтов — так же хранит их macOS. С версии 2.2.
 *
 * ФАЙЛ. Номер открытого файла действует только для того клиента, который его открыл. Клиент исчез — служба
 * закрывает его файлы сама. Смещения и размеры 64-битные: младшее слово, потом старшее. Читать один файл могут
 * сколько угодно программ; пока его кто-то пишет, остальным — OS_E_BUSY. Одной программе — не больше 48 открытых
 * файлов; дальше — OS_E_FULL, и раньше, если много взяли другие.
 *
 * НОСИТЕЛЬ вынули, сменили или Evo сбросили — файлы на нём больше не работают: OS_E_NO_MEDIA. Закрыть их всё
 * равно нужно. Записанное попадает на диск при FILES_SYNC и FILES_CLOSE, а на FAT и exFAT — ещё и само, секунды
 * через две.
 *
 * ПРАВА. /sys читают все, пишут модули с правом system.write. Остальные тома: files — читать,
 * files.write — и писать тоже. Файл /sys/settings.txt открывает только служба settings: в нём лежат пароли.
 */
#pragma once
#include "os_abi.h"

enum {
  FILES_OPEN = 1,     /* in: путь; arg0: FILES_FOR_...            → ret0 номер, ret1–2 размер */
  FILES_CLOSE = 2,    /* arg0: номер */
  FILES_READ = 3,     /* arg0: номер, arg1–2: смещение, arg3: режим чтения; ответ — данные, меньше просимого — конец файла */
  FILES_WRITE = 4,    /* arg0: номер, arg1–2: смещение; in: данные → ret0 сколько записано. Между прежним концом файла и
                         смещением — нули */
  FILES_RESIZE = 5,   /* arg0: номер, arg1–2: новый размер. Добавленное — нули */
  FILES_SYNC = 6,     /* arg0: номер. Записанное точно на диске */
  FILES_STAT = 7,     /* in: путь                                 → ret0 вид и признаки, ret1–2 размер, ret3 когда изменён */
  FILES_LIST = 8,     /* in: путь папки, arg0: с какой записи начать; ответ — записи files_entry подряд
                                                                  → ret0 с какой продолжить, 0 — это всё. Размер файла, который
                         сейчас пишут, здесь и в FILES_STAT — на миг его последнего сохранения */
  FILES_REMOVE = 9,   /* in: путь файла или пустой папки */
  FILES_RENAME = 10,  /* in: старый путь, нуль, новый путь на том же томе. Готовый файл с новым именем заменяется целиком.
                         Открытый файл — OS_E_BUSY, а папку с открытыми файлами внутри переименовать можно */
  FILES_FOLDER = 11,  /* in: путь новой папки */
  FILES_VOLUME = 12,  /* arg0: номер по порядку с нуля; ответ — struct files_volume. OS_E_NOT_FOUND — больше нет.
                         Отвечает сразу, диск не трогает */
  FILES_CHECK = 13,   /* in: имя тома (/evo). Спросить диск, на месте ли носитель, и прочитать его заново, если он другой */
  FILES_SPACE = 14,   /* in: путь на томе                         → ret0 размер, ret1 свободно, КБ. Первый раз на томе FAT может занять секунды: другим диск в это время не занят */
  FILES_FLUSH = 15,   /* in: имя тома. Всё записанное на него — на носитель */
  FILES_WHERE = 16,   /* arg0: номер файла, открытого только для чтения, arg1: с какого куска. Ответ — struct files_piece подряд: где
                         файл лежит на диске    → ret0 с какого куска продолжить, 0 — это всё; ret1 размер блока. Нужно право disk */
  FILES_ATTACH = 17,  /* дисковый модуль: есть диск. in: имя (буквы a–z и цифры, через «-»), pass: порт, где модуль отвечает на вызовы
                         block.h; arg0: FILES_LATER                → ret0 номер диска. Нужно право disk.source */
  FILES_DETACH = 18,  /* диска больше нет. arg0: его номер. Модуль исчез — его диски исчезают сами */
  FILES_SET = 19,     /* in: путь; arg0: что записать — FILES_SET_TIME, FILES_SET_MARKS или оба; arg1: когда изменён, секунды с 1970 года;
                         arg2: признаки FILES_READ_ONLY, FILES_HIDDEN, FILES_SYSTEM. Файл может быть открыт. Следующая запись в
                         файл поставит время сама. На /sys времени и признаков нет: OS_E_NO_OPERATION. С версии 2.1 */
  FILES_LINK = 20,    /* in: путь новой ссылки, нуль, куда она ведёт — до 1024 байтов. Цели может ещё и не быть. С версии 2.2 */
  FILES_REAL = 21,    /* in: путь; ответ — он же, но пройдены все ссылки. arg0: FILES_ITSELF — что записано в самой ссылке. С версии 2.2 */
  FILES_SHELF = 22,   /* модуль: есть полка (выше). in: имена её томов через нуль, не больше восьми; pass: порт, где модуль отвечает на вызовы shelf.h
                                                                 → ret0 номер для FILES_DETACH. Нужно право disk.source. С версии 2.3 */
  FILES_INSIDE = 23,  /* модуль: умею показывать, что внутри файлов. pass: порт, где модуль отвечает на вызовы inside.h → ret0 номер для
                         FILES_DETACH. Такой модуль один: второму — OS_E_EXISTS. Нужно право disk.source. С версии 2.4 */
  FILES_AUDIT_START = 24,  /* с 2.5. in: /том, arg0: FILES_AUDIT_FULL, FILES_AUDIT_REPAIR → ret0 номер проверки */
  FILES_AUDIT_POLL = 25,   /* in: тот же /том, arg0: номер → struct files_audit. Повторять до done */
  FILES_AUDIT_CANCEL = 26, /* in: тот же /том, arg0: номер. Дождаться done, прежде чем извлекать носитель */
  FILES_FORMAT_PREPARE = 27, /* с 2.6. in: /том, arg0: FILES_FAT32 или FILES_EXFAT, arg1..3: метка → ret0 билет */
  FILES_FORMAT_START = 28,   /* in: тот же /том, arg0: билет → ret0 номер. Дождаться done через FILES_AUDIT_POLL */
  FILES_SMART = 29,          /* in: /том → struct block_smart из block.h для всего диска, право files */
  FILES_BUSY = 30,           /* с 2.7. in: /том, arg0: 0 или FILES_BUSY_INCLUDE_OPEN → struct files_busy, право files */
  FILES_GUARD = 31           /* с 2.8. arg0: FILES_GUARD_... — подготовиться к прерыванию работы ОС */
};
/* Кто сейчас занял физический диск целиком на время проверки или форматирования.
 * После отказа начать такую операцию можно передать FILES_BUSY_INCLUDE_OPEN:
 * если диск не занят целиком, назвать одного из владельцев открытых на нём файлов.
 * Это касается всех разделов диска. Нет владельца — OS_E_NOT_FOUND. */
enum { FILES_BUSY_INCLUDE_OPEN = 1 };
enum { FILES_BUSY_CHECK = 1, FILES_BUSY_REPAIR = 2, FILES_BUSY_SURFACE = 3, FILES_BUSY_FORMAT = 4,
       FILES_BUSY_READ = 5, FILES_BUSY_WRITE = 6, FILES_BUSY_RESTART = 7, FILES_BUSY_UPDATE = 8,
       FILES_BUSY_CORE = 9, FILES_BUSY_EVO = 10, FILES_BUSY_WC = 11, FILES_BUSY_SYSTEM = 12 };
struct files_busy {
  uint32_t process, operation, permille; /* номер процесса, FILES_BUSY_..., прогресс 0…1000 (0 для открытого файла) */
  char name[OS_NAME_SIZE];              /* имя модуля клиента с нулём в конце */
};
/* Для служб с правом system.update, disk или screen.core. Только STOP требует system.update.
 * LOOK → struct files_guard, OS_E_NOT_FOUND — препятствий сейчас нет. Снимок ничего не резервирует.
 * TAKE arg1: причина (FILES_BUSY_RESTART…FILES_BUSY_SYSTEM). OS_E_BUSY — отложить действие.
 * FILES_BUSY_SYSTEM — любое другое действие, которое может прервать работу системы.
 * После успешного TAKE новые конфликтующие работы не начнутся до DROP или закрытия связи.
 * STOP arg1: cookie показанного человеку задания. Запросить отмену только этой проверки.
 * После отмены дождаться освобождения и снова вызвать TAKE. Запись и форматирование не прерываются. */
enum { FILES_GUARD_LOOK = 0, FILES_GUARD_TAKE = 1, FILES_GUARD_DROP = 2, FILES_GUARD_STOP = 3 };
struct files_guard {
  uint32_t process, operation, permille, cookie, count, can_stop;
  char name[OS_NAME_SIZE]; /* имя модуля, запустившего работу */
  char volume[32];         /* имя тома без начальной черты, пусто для самой операции TAKE */
};
/* Проверка держит весь физический диск до окончания работы. Если на нём открыты файлы,
 * START отвечает OS_E_BUSY. Клиент ушёл — проверку останавливаем. Для проверки требуется
 * files, для исправления ещё и files.write. Сырые секторы клиенту не выдаются. */
/* Быстрое форматирование требует files, files.write и disk.format. PREPARE не меняет диск.
 * Метка — до 11 байтов [A-Za-z0-9 _-] без концевых пробелов, остаток из 12 байтов нулевой.
 * Получить подтверждение пользователя между PREPARE и START. Билет одного клиента на
 * один том годен 120 с. После START не прерывать запись. За ней следует проверка.
 * FILES_AUDIT_FORMAT бывает только в отчёте, передавать его в AUDIT_START нельзя. */
/* SURFACE проверяет чтение всего физического диска, включая остальные разделы.
 * С 2.7 SURFACE | SAMPLE проверяет до 512 участков по 32 КиБ от начала до конца диска.
 * Носитель до 16 МиБ читается целиком. В обоих режимах total_sectors — размер диска,
 * scanned — число проверенных секторов, complete — выполнен весь план, при отмене 0.
 * Другие флаги с SURFACE несовместимы. SAMPLE без SURFACE недопустим. */
enum { FILES_AUDIT_FULL = 1, FILES_AUDIT_REPAIR = 2, FILES_AUDIT_FORMAT = 4, FILES_AUDIT_SURFACE = 8, FILES_AUDIT_SAMPLE = 16 };
struct files_audit {
  int32_t status;    /* отрицательное — ошибка ОС или OS_E_STOPPED при отмене */
  uint32_t done, phase, permille; /* 0 подготовка, 1 загрузочная запись, 2 таблицы, 3 дерево, 4 поиск потерь, 5 поверхность, 6 ремонт, 7 конец, 8 форматирование */
  uint32_t elapsed_ms, read_kb, total_sectors, sector_size, cluster_size;
  uint32_t clusters, free, bad, lost, cross_links, cycles, broken, sizes, names;
  uint32_t files, dirs, mismatch, boot_errors, bitmap_errors;
  uint32_t fsinfo, fsinfo_errors, unreadable, first_bad; /* fsinfo, first_bad — 0xFFFFFFFF, если неизвестны */
  uint32_t errors, warnings, fixed, system, complete, flags; /* complete — завершён обход метаданных либо план SURFACE */
  uint32_t first_cluster, dirty, upcase_errors, bytes_lo, bytes_hi, first_issue; /* first_issue от начала тома, иначе 0xFFFFFFFF */
  uint32_t scanned, retries, max_ms, last_bad; /* с 2.6. Секторов проверено, порций с повтором, мс самой долгой порции, последний сбойный сектор */
};
enum { FILES_FOR_READ = 1, FILES_FOR_WRITE = 2, FILES_CREATE = 4, FILES_NEW = 8, FILES_EMPTY = 16 };  /* NEW — файла ещё не должно быть, EMPTY — начать с пустого */
enum { FILES_OUTSIDE = 64 };  /* в arg0 у OPEN и STAT: только настоящий файл на диске, внутрь архивов не заглядывать. С версии 2.4 */
enum { FILES_ITSELF = 32 };  /* в arg0 у OPEN, STAT, SET и REAL: последнее имя пути — сама ссылка, а не то, на что она указывает */
enum { FILES_SET_TIME = 1, FILES_SET_MARKS = 2 };
enum { FILES_LATER = 1 };  /* не читать диск, пока к нему не обратятся */

/* Режим одного FILES_READ. Ноль — обычное точное чтение с проверками
   драйвера. FAST разрешает упростить контроль полезных данных. При отсутствии
   поддержки действует EXACT. Метаданные ФС, запись и проверки не меняются. */
enum { FILES_READ_EXACT = 0, FILES_READ_FAST = 1 };
/* Вид — младшие 4 разряда, выше — признаки. */
enum { FILES_IS_FILE = 1, FILES_IS_FOLDER = 2, FILES_IS_LINK = 3, FILES_KIND = 15, FILES_READ_ONLY = 16, FILES_HIDDEN = 32, FILES_SYSTEM = 64 };

struct files_entry {        /* следующая запись — через size байтов */
  uint16_t size;            /* этой записи целиком, кратно 4 */
  uint16_t type;            /* вид и признаки */
  uint32_t bytes[2];
  uint32_t modified;        /* когда изменён: секунды с 1970 года по Гринвичу; 0 — неизвестно */
  char name[];              /* с нулём в конце */
};

enum {                      /* что с томом */
  FILES_VOLUME_UNKNOWN = 0, /* диск есть, но его ещё не читали */
  FILES_VOLUME_READY = 1,
  FILES_VOLUME_EMPTY = 2,   /* нет носителя или он не отвечает */
  FILES_VOLUME_STRANGE = 3  /* носитель есть, а знакомой файловой системы на нём нет */
};
enum { FILES_LITTLEFS = 1, FILES_FAT12 = 2, FILES_FAT16 = 3, FILES_FAT32 = 4, FILES_EXFAT = 5, FILES_SHELVES = 6 /* полка */ };
enum { FILES_VOLUME_READ_ONLY = 1, FILES_VOLUME_REMOVABLE = 2, FILES_VOLUME_SLOW = 4, FILES_VOLUME_SHELF = 8 };  /* SLOW — читает меньше мегабайта в секунду; с версии 2.2 */
struct files_volume {
  uint32_t state;           /* FILES_VOLUME_... */
  uint32_t system;          /* файловая система */
  uint32_t flags;           /* FILES_VOLUME_READ_ONLY, FILES_VOLUME_REMOVABLE, FILES_VOLUME_SLOW */
  uint32_t kbytes;          /* размер, КБ */
  char name[32];            /* имя тома без черты */
  char label[48];           /* метка, которую дал пользователь */
  char device[48];          /* название диска */
};
struct files_piece { uint32_t block, count; };  /* первый блок куска на диске и сколько их подряд */
