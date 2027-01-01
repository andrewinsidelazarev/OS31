//! Разложить архив или часть его по диску.
//!
//! ПОРЯДОК. Файлы берём так, как они стоят в архиве, а не по папкам и не по алфавиту. В непрерывных архивах все файлы сжаты одним куском, и до того,
//! что стоит раньше, добираются только с самого начала: в другом порядке сотня файлов распаковывалась бы сотню раз.
//!
//! НА ДИСКЕ файл растёт под чужим именем (`Files::fresh`) и получает своё, лишь когда сошлась его сумма. Прервали или испорчен — прежний файл с этим
//! именем цел, а половины нового нигде не осталось.
//!
//! ИСПОРЧЕННЫЙ ФАЙЛ остальным не мешает: пропускаем его и говорим о нём в конце (`Loss`). Беда с диском — другое дело: на ней останавливаемся.
use super::{Archive, tree::Tree};
use crate::{Error, Result, abi::*, codec::add, files::Files};
use alloc::{format, string::String, vec, vec::Vec};

/// Почему остановились и на чём. `STOPPED` — остановил тот, кто просил.
pub type Trouble = (Error, String);

/// Что из архива взять не удалось.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Loss {
    /// Сколько файлов.
    pub count: usize,
    /// Не взяли ни одного.
    pub all: bool,
    /// Первый из них: `BAD_VALUE` — испорчен, `DENIED` — закрыт паролем, `NO_OPERATION` — сжат неизвестным способом.
    pub first: Option<Trouble>,
}

struct Piece {
    node: u32,
    /// Которое из желаний.
    wish: u32,
    /// На диске такой файл уже есть.
    old: bool,
}
pub struct Unpack {
    archive: Archive,
    tree: Tree,
    /// Что и куда: узел оглавления и путь, которым он станет.
    wishes: Vec<(u32, String)>,
    /// Папки, каждая раньше тех, что в ней.
    folders: Vec<(u32, u32)>,
    files: Vec<Piece>,
    /// Файлов, которые на диске уже есть.
    old: usize,
    keep: bool,
}
impl Unpack {
    /// Прочитать оглавление и решить, что куда ляжет. `path` — настоящий путь архива; `wishes` — путь внутри него (пусто — всё, что в нём есть) и
    /// каким путём это станет на диске. На диске пока ничего не меняется.
    pub fn new(files: &Files, path: &str, wishes: &[(String, String)]) -> Result<Unpack> {
        let mut archive = Archive::new(path);
        let tree = archive.tree()?;
        archive.close(); // пока человек думает, архив свободен
        let mut it = Unpack { archive, tree, wishes: Vec::new(), folders: Vec::new(), files: Vec::new(), old: 0, keep: false };
        for (what, to) in wishes {
            let top = it.tree.walk(what).ok_or(Error::NOT_FOUND)?;
            it.wishes.push((top, to.clone()));
            it.plan(files, top)?;
        }
        it.files.sort_by_key(|piece| it.tree.node(piece.node).entry);
        Ok(it)
    }
    fn plan(&mut self, disk: &Files, top: u32) -> Result {
        let wish = self.wishes.len() as u32 - 1;
        let Unpack { tree, wishes, folders, files, old, .. } = self;
        // Папки от верхней до той, где мы сейчас, и есть ли они на диске. Нет папки — нет и того, что в ней: спрашивать о каждом файле незачем.
        let mut above: Vec<(u32, bool)> = Vec::new();
        tree.each(top, |number| {
            let node = tree.node(number);
            while above.last().is_some_and(|(folder, _)| *folder != node.parent) {
                above.pop();
            }
            let path = || target(tree, wishes, number, wish);
            let known = number == top || above.last().is_some_and(|(_, known)| *known);
            if node.folder {
                add(folders, (number, wish))?;
                above.push((number, known && disk.info(&path()).is_ok_and(|info| info.folder)));
            } else {
                let is_old = known && disk.info_itself(&path()).is_ok();
                *old += usize::from(is_old);
                add(files, Piece { node: number, wish, old: is_old })?;
            }
            Ok(())
        })
    }
    /// Сколько файлов на диске уже есть.
    pub fn old(&self) -> usize {
        self.old
    }
    /// Те, что уже есть, не трогать. Без этого новые встанут на их место.
    pub fn keep(&mut self) {
        self.keep = true;
    }
    fn wanted(&self) -> impl Iterator<Item = &Piece> {
        self.files.iter().filter(|piece| !(self.keep && piece.old))
    }
    /// Сколько байтов ляжет на диск.
    pub fn size(&self) -> u64 {
        self.wanted().map(|piece| self.tree.node(piece.node).size).sum()
    }
    /// Распаковать. `step` зовётся перед каждым шагом: имя файла и сколько байтов прибавилось с прошлого раза; `false` — бросить дело.
    pub fn run(mut self, files: &Files, step: &mut dyn FnMut(&str, u64) -> bool) -> Result<Loss, Trouble> {
        for &(node, wish) in &self.folders {
            let path = target(&self.tree, &self.wishes, node, wish);
            go(step, &path, 0)?;
            match files.create_folder(&path) {
                Err(Error::EXISTS) if files.info(&path).is_ok_and(|info| info.folder) => {}
                done => done.map_err(|why| (why, last(&path).into()))?,
            }
        }
        let mut block = vec![0; 64 * 1024];
        let mut loss = Loss { count: 0, all: true, first: None };
        for piece in self.files.iter().filter(|piece| !(self.keep && piece.old)) {
            let path = target(&self.tree, &self.wishes, piece.node, piece.wish);
            match one(&mut self.archive, files, self.tree.node(piece.node), &path, &mut block, step)? {
                None => loss.all = false,
                Some(why) => {
                    loss.count += 1;
                    loss.first.get_or_insert_with(|| (why, last(&path).into()));
                }
            }
        }
        // Время папок — в конце: каждый новый файл в папке его менял бы.
        for &(node, wish) in self.folders.iter().rev() {
            let modified = self.tree.node(node).modified;
            if modified != 0 {
                let _ = files.set(&target(&self.tree, &self.wishes, node, wish), Some(modified), None);
            }
        }
        loss.all &= loss.count != 0;
        Ok(loss)
    }
}
/// Один файл. Ответ `Some` — его не взять, но дело не в диске.
fn one(
    archive: &mut Archive,
    files: &Files,
    node: &super::Node,
    path: &str,
    block: &mut [u8],
    step: &mut dyn FnMut(&str, u64) -> bool,
) -> Result<Option<Error>, Trouble> {
    let trouble = |why: Error| (why, String::from(last(path)));
    go(step, path, 0)?;
    let marks = u32::from(node.marks);
    if marks != 0 {
        go(step, path, node.size)?;
        return Ok(Some(if marks & ARCHIVE_LOCKED != 0 { Error::DENIED } else { Error::NO_OPERATION }));
    }
    let (file, part) = files.fresh(path).map_err(trouble)?;
    let mut at = 0;
    let fill = || {
        loop {
            match archive.read(node.entry, at, block) {
                Ok(0) if at == node.size => break,
                Ok(size) if size != 0 && at + size as u64 <= node.size => {
                    file.write_at(at, &block[..size]).map_err(trouble)?;
                    at += size as u64;
                    go(step, path, size as u64)?;
                }
                // Короче или длиннее, чем обещало оглавление, — тоже испорчен.
                Ok(_) => return Ok(Some(Error::BAD_VALUE)),
                Err(why @ (Error::BAD_VALUE | Error::DENIED | Error::NO_OPERATION)) => return Ok(Some(why)),
                Err(why) => return Err(trouble(why)),
            }
        }
        file.close().map_err(trouble)?;
        files.replace(&part, path).map_err(trouble)?;
        if node.modified != 0 {
            let _ = files.set(path, Some(node.modified), None);
        }
        Ok(None)
    };
    let done = fill();
    if !matches!(done, Ok(None)) {
        let _ = files.remove(&part);
    }
    if let Ok(Some(_)) = done {
        go(step, path, node.size - at)?; // иначе полоска не дошла бы до конца
    }
    done
}
fn go(step: &mut dyn FnMut(&str, u64) -> bool, path: &str, bytes: u64) -> Result<(), Trouble> {
    if step(last(path), bytes) { Ok(()) } else { Err((Error::STOPPED, last(path).into())) }
}
fn target(tree: &Tree, wishes: &[(u32, String)], node: u32, wish: u32) -> String {
    let (top, to) = &wishes[wish as usize];
    if node == *top { to.clone() } else { format!("{to}/{}", tree.way(*top, node)) }
}
fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}
