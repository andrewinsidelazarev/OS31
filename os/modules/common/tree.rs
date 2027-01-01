//! Папка целиком: скопировать, удалить, узнать размер. Общее для «Файлов» и рабочего стола.
use os::{
    Error,
    abi::*,
    alloc::{format, string::String, vec},
    files::{File, Files},
};

/// Почему не вышло и на чём споткнулись. `STOPPED` — остановил тот, кто просил.
pub type Trouble = (Error, String);
type Done = Result<(), Trouble>;

pub struct Tree<'a> {
    pub files: &'a Files,
    /// Зовётся перед каждым шагом: имя файла и сколько байтов скопировано с прошлого раза. `false` — бросить дело.
    pub step: &'a mut dyn FnMut(&str, u64) -> bool,
}
fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}
impl Tree<'_> {
    fn go(&mut self, name: &str, copied: u64) -> Done {
        if (self.step)(name, copied) { Ok(()) } else { Err((Error::STOPPED, name.into())) }
    }
    pub fn copy(&mut self, from: &str, to: &str) -> Done {
        let name = name_of(from);
        let trouble = |error: Error| (error, String::from(name));
        self.go(name, 0)?;
        let info = self.files.info_itself(from).map_err(trouble)?;
        // На диске библиотеки вместо файлов ссылки, но человек копирует саму песню, а не ссылку на неё.
        if info.link && crate::places::on_shelf(from) {
            let real = self.files.real(from).map_err(trouble)?;
            return self.copy(&real, to);
        }
        if info.link {
            let target = self.files.target(from).map_err(trouble)?;
            return self.link(to, &target);
        }
        if info.folder {
            match self.files.create_folder(to) {
                Err(Error::EXISTS) => {}
                done => done.map_err(trouble)?,
            }
            for (inner, _) in self.files.list(from).map_err(trouble)? {
                self.copy(&format!("{from}/{inner}"), &format!("{to}/{inner}"))?;
            }
        } else {
            // Пишем рядом и лишь потом даём настоящее имя: прерванное копирование не испортит того, что там лежало.
            let source = self.files.file(from, FILES_FOR_READ).map_err(trouble)?;
            let (target, part) = self.files.fresh(to).map_err(trouble)?;
            let done = self.fill(&source, target, name).and_then(|()| self.files.replace(&part, to).map_err(trouble));
            if done.is_err() {
                let _ = self.files.remove(&part);
                return done;
            }
        }
        if info.modified != 0 {
            let _ = self.files.set(to, Some(info.modified), None);
        }
        Ok(())
    }
    /// Перенести на другой диск. Каждый файл удаляется сразу, как скопирован, и только он сам: появился в папке за это время новый — он останется
    /// на месте, и папка вместе с ним. Удаляй мы потом всю папку разом, он пропал бы.
    #[allow(dead_code)] // нужно «Файлам»: рабочий стол переносит одни программы
    pub fn carry(&mut self, from: &str, to: &str) -> Done {
        let name = name_of(from);
        let trouble = |error: Error| (error, String::from(name));
        let info = self.files.info_itself(from).map_err(trouble)?;
        if !info.folder || info.link {
            self.copy(from, to)?;
            return self.files.patiently(|| self.files.remove(from)).map_err(trouble);
        }
        self.go(name, 0)?;
        match self.files.create_folder(to) {
            Err(Error::EXISTS) => {}
            done => done.map_err(trouble)?,
        }
        for (inner, _) in self.files.list(from).map_err(trouble)? {
            self.carry(&format!("{from}/{inner}"), &format!("{to}/{inner}"))?;
        }
        if info.modified != 0 {
            let _ = self.files.set(to, Some(info.modified), None);
        }
        match self.files.patiently(|| self.files.remove(from)) {
            Err(_) if self.files.list(from).is_ok_and(|left| !left.is_empty()) => Ok(()),
            done => done.map_err(trouble),
        }
    }
    /// Ссылка `to`, ведущая на `target`. Она появляется рядом, под другим именем, и только потом занимает место прежнего: не вышло — оно цело.
    pub fn link(&mut self, to: &str, target: &str) -> Done {
        let name = name_of(to);
        let trouble = |error: Error| (error, String::from(name));
        let ((), part) = self.files.aside(to, |part| self.files.link(part, target)).map_err(trouble)?;
        let old = self.files.info_itself(to).is_ok_and(|info| info.folder && !info.link);
        let cleared = if old { self.remove(to) } else { Ok(()) };
        let done = cleared.and_then(|()| self.files.replace(&part, to).map_err(trouble));
        if done.is_err() {
            let _ = self.files.remove(&part);
        }
        done
    }
    fn fill(&mut self, source: &File, target: File, name: &str) -> Done {
        let trouble = |error: Error| (error, String::from(name));
        let mut block = vec![0; 64 * 1024];
        let mut at = 0;
        loop {
            let size = source.read_at(at, &mut block).map_err(trouble)?;
            if size == 0 {
                break;
            }
            target.write_at(at, &block[..size]).map_err(trouble)?;
            at += size as u64;
            self.go(name, size as u64)?;
        }
        target.close().map_err(trouble)
    }
    pub fn remove(&mut self, path: &str) -> Done {
        let name = name_of(path);
        let trouble = |error: Error| (error, String::from(name));
        self.go(name, 0)?;
        if self.files.info_itself(path).map_err(trouble)?.folder {
            for (inner, _) in self.files.list(path).map_err(trouble)? {
                self.remove(&format!("{path}/{inner}"))?;
            }
        }
        self.files.patiently(|| self.files.remove(path)).map_err(trouble)
    }
}
