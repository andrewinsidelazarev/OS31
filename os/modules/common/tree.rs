//! Папка целиком: скопировать, удалить, узнать размер. Общее для «Файлов» и рабочего стола.
use os::{
    Error,
    abi::*,
    alloc::{format, string::String, vec},
    files::Files,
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
        if info.link {
            let target = self.files.target(from).map_err(trouble)?;
            let _ = self.files.remove(to);
            return self.files.link(to, &target).map_err(trouble);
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
            let part = format!("{to}.part");
            let done = self.fill(from, &part, name).and_then(|()| self.files.rename(&part, to).map_err(trouble));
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
    fn fill(&mut self, from: &str, to: &str, name: &str) -> Done {
        let trouble = |error: Error| (error, String::from(name));
        let source = self.files.file(from, FILES_FOR_READ).map_err(trouble)?;
        let target = self.files.file(to, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY).map_err(trouble)?;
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
        self.files.remove(path).map_err(trouble)
    }
}
