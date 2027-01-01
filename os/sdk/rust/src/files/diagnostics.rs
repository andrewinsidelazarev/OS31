//! Отчёты CheckDisk для окна и консоли.
use crate::abi::*;
use alloc::{format, string::String};
use core::fmt::Write;

fn language(lang: &str) -> impl Fn(&'static str, &'static str, &'static str) -> &'static str + '_ {
    move |ru, en, it| match lang {
        "ru" => ru,
        "it" => it,
        _ => en,
    }
}

impl files_busy {
    /// Имя и PID на момент запроса. Для уже завершившегося процесса поиск по PID мог бы дать чужое имя.
    pub fn holder(&self) -> String {
        let name = crate::exchange::word(&self.name);
        if self.process == 0 { name.into() } else { format!("{name} (PID {})", self.process) }
    }
    pub fn activity(&self, lang: &str) -> String {
        let l = language(lang);
        let task = match self.operation {
            FILES_BUSY_CHECK => l("Проверка файловой системы", "Checking the file system", "Verifica del file system"),
            FILES_BUSY_REPAIR => l("Исправление ошибок", "Repairing the file system", "Riparazione del file system"),
            FILES_BUSY_SURFACE => l("Проверка поверхности", "Surface test", "Test della superficie"),
            FILES_BUSY_FORMAT => l("Форматирование", "Formatting", "Formattazione"),
            FILES_BUSY_READ => return l("Файл открыт для чтения", "File open for reading", "File aperto in lettura").into(),
            FILES_BUSY_WRITE => return l("Файл открыт для записи", "File open for writing", "File aperto in scrittura").into(),
            FILES_BUSY_RESTART => return l("Перезапуск системы", "System restart", "Riavvio del sistema").into(),
            FILES_BUSY_UPDATE => return l("Обновление системы", "System update", "Aggiornamento del sistema").into(),
            FILES_BUSY_CORE => return l("Запись ядра Tang", "Writing the Tang core", "Scrittura del core Tang").into(),
            FILES_BUSY_EVO => return l("Запуск программы на Evo", "Starting a program on Evo", "Avvio di un programma su Evo").into(),
            FILES_BUSY_WC => return l("Запуск Wild Commander", "Starting Wild Commander", "Avvio di Wild Commander").into(),
            FILES_BUSY_SYSTEM => return l("Системная операция", "System operation", "Operazione di sistema").into(),
            _ => return String::new(),
        };
        format!("{task}, {}%", self.permille.min(1000) / 10)
    }
}

impl files_guard {
    /// Владелец и том, затем занятие. Для перезапуска и обновления тома нет.
    pub fn description(&self, lang: &str) -> String {
        let owner = files_busy { process: self.process, operation: self.operation, permille: self.permille, name: self.name };
        let mut text = owner.holder();
        let volume = crate::exchange::word(&self.volume);
        if !volume.is_empty() {
            let _ = write!(text, " · /{volume}");
        }
        let _ = write!(text, "\n{}", owner.activity(lang));
        text
    }
}

/// Вызывать после OS_E_BUSY в рабочем потоке. Старая служба или уже снятая
/// блокировка оставляют клиенту его обычное сообщение об ошибке.
pub fn busy_message(path: &str, lang: &str, include_open: bool) -> Option<String> {
    let name = path.strip_prefix('/')?.split('/').next().filter(|s| !s.is_empty())?;
    let volume = &path[..1 + name.len()];
    let owner = super::Files::open().ok()?.busy(volume, include_open).ok()?;
    let l = language(lang);
    let disk = l("Диск", "Disk", "Disco");
    let busy = l("занят", "is busy", "occupato");
    let process = l("Процесс", "Process", "Processo");
    Some(format!("{disk} {volume} {busy}.\n{process} {}\n{}", owner.holder(), owner.activity(lang)))
}

/// Статус получаем от диска. RAW без единиц измерения, порядок байтов от старшего к младшему.
pub fn smart_report(volume: &str, a: &block_smart, lang: &str) -> String {
    let l = language(lang);
    let status = match a.state {
        BLOCK_SMART_DISABLED => l("S.M.A.R.T. выключен на диске", "S.M.A.R.T. disabled on drive", "S.M.A.R.T. disattivato sul disco"),
        BLOCK_SMART_LEGACY => l("Нужен OS.SPG 0.12 или новее", "Requires OS.SPG 0.12 or later", "Richiede OS.SPG 0.12 o successivo"),
        BLOCK_SMART_READY => match a.health {
            BLOCK_HEALTH_OK => l("Диск не сообщает о сбое", "Drive reports no failure", "Il disco non segnala guasti"),
            BLOCK_HEALTH_FAIL => l("Диск сообщает об угрозе отказа", "Drive predicts failure", "Il disco segnala un possibile guasto"),
            _ => l("Общий статус неизвестен", "Overall status unknown", "Stato generale sconosciuto"),
        },
        _ => l("S.M.A.R.T. не поддерживается", "S.M.A.R.T. not supported", "S.M.A.R.T. non supportato"),
    };
    let mut out = format!("CheckDisk  {volume}  S.M.A.R.T.\n{status}\n");
    if a.state != BLOCK_SMART_READY {
        return out;
    }
    if a.health == BLOCK_HEALTH_FAIL {
        let _ = writeln!(out, "{}", l("Сохраните копию важных файлов.", "Back up important files.", "Salva i file importanti."));
    }
    let _ = writeln!(
        out,
        "{}",
        l("ID   Текущее   Худшее   Порог   RAW (hex)", "ID   Current   Worst   Limit   RAW (hex)", "ID   Attuale   Peggiore   Soglia   RAW (hex)")
    );
    let mut found = false;
    // 30 записей по 12 байтов после двух байтов версии. Порог ищем по ID, порядок может отличаться.
    for attr in a.data[2..362].chunks_exact(12).filter(|b| b[0] != 0 && b[0] != 255) {
        found = true;
        let id = attr[0];
        let limit = a.limits[2..362].chunks_exact(12).find(|b| a.thresholds != 0 && b[0] == id);
        let raw = attr[5..11].iter().rev().fold(0u64, |n, &b| (n << 8) | b as u64);
        let _ = write!(out, "{id:03}      {:3}      {:3}      ", attr[3], attr[4]);
        if let Some(b) = limit {
            let _ = write!(out, "{:3}", b[1]);
        } else {
            out.push_str("  –");
        }
        let _ = writeln!(out, "      {raw:012X}");
    }
    let note = if found {
        l("Значения RAW зависят от модели диска.", "RAW values depend on the drive model.", "I valori RAW dipendono dal modello.")
    } else {
        l("Нет атрибутов стандартного формата.", "No standard attribute entries.", "Nessun attributo standard.")
    };
    let _ = writeln!(out, "{note}");
    out
}

impl files_audit {
    /// Целое устройство либо до 512 участков по 32 КиБ, как в files::surface.
    pub fn surface_plan(&self) -> u32 {
        if self.flags & FILES_AUDIT_SAMPLE == 0 {
            self.total_sectors
        } else {
            self.total_sectors.min(16 * 1024 * 1024 / self.sector_size.max(1))
        }
    }
}

pub(super) fn surface_report(volume: &str, a: &files_audit, lang: &str) -> String {
    let l = language(lang);
    let quick = a.flags & FILES_AUDIT_SAMPLE != 0;
    let plan = a.surface_plan();
    let status = if a.status == OS_E_STOPPED {
        l("Отменено", "Cancelled", "Annullato")
    } else if a.status < 0 || a.complete == 0 || plan == 0 || a.scanned != plan {
        l("Тест не завершён", "Test incomplete", "Test incompleto")
    } else if a.unreadable > 0 {
        l("Есть нечитаемые секторы", "Unreadable sectors found", "Trovati settori illeggibili")
    } else if quick && a.retries > 0 {
        l("Выборка прочитана с повторами", "All sampled sectors read after retries", "Campione letto con ulteriori tentativi")
    } else if quick {
        l("Все секторы выборки прочитаны", "All sampled sectors read", "Tutti i settori del campione letti")
    } else if a.retries > 0 {
        l("Все секторы прочитаны с повторами", "All sectors read after retries", "Lettura completata con tentativi ripetuti")
    } else {
        l("Все секторы прочитаны", "All sectors read", "Tutti i settori letti")
    };
    let kind = if quick {
        l("Быстрый тест поверхности", "Quick surface test", "Test rapido della superficie")
    } else {
        l("Весь диск", "Whole disk", "Disco intero")
    };
    let mut out = format!("CheckDisk  {volume}  {kind}\n{status}\n");
    if quick && a.total_sectors > 0 {
        let share = u64::from(a.scanned) * 10_000 / u64::from(a.total_sectors);
        let _ = writeln!(out, "{}  {}{}{:02}%", l("Покрытие", "Coverage", "Copertura"), share / 100, l(",", ".", ","), share % 100);
    }
    if a.status < 0 {
        let _ = writeln!(out, "{}  {}", l("Код ОС", "OS status", "Codice OS"), a.status);
    }
    let mut row = |label: &str, n: u32| {
        let _ = writeln!(out, "{label}  {n}");
    };
    row(l("Проверено секторов", "Sectors tested", "Settori controllati"), a.scanned);
    row(l("Секторов на диске", "Total sectors", "Settori totali"), a.total_sectors);
    row(l("Байт в секторе", "Sector bytes", "Byte per settore"), a.sector_size);
    row(l("Нечитаемых секторов", "Unreadable sectors", "Settori illeggibili"), a.unreadable);
    if a.unreadable != 0 {
        row(l("Первый сбойный LBA", "First bad LBA", "Primo LBA errato"), a.first_bad);
        row(l("Последний сбойный LBA", "Last bad LBA", "Ultimo LBA errato"), a.last_bad);
    }
    row(l("Порций с повтором", "Retried blocks", "Blocchi riprovati"), a.retries);
    row(l("Дольше всего на 32 КиБ, мс", "Slowest 32 KiB, ms", "32 KiB più lenti, ms"), a.max_ms);
    row(l("Время, мс", "Time, ms", "Tempo, ms"), a.elapsed_ms);
    if a.elapsed_ms > 0 {
        row(l("Средняя скорость, КиБ/с", "Average KiB/s", "Media KiB/s"), (a.read_kb as u64 * 1000 / a.elapsed_ms as u64) as u32);
    }
    out
}
