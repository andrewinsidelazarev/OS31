//! Меню правой кнопки: какие действия предложить. Собирает и рисует его ОС (`os::menu`) — у всех программ оно одинаковое. Ею же
//! открываются списки «Вид файла» и «Кодировка» в окне файлов: `chooser.rs`.
//!
//! ПРАВИЛА OS31, решения пользователя 27.12.2026:
//! - меню идёт от общего к частному: сначала документ — под своим именем и со своим значком, — ниже то, на что показали;
//! - в нём есть всё, что с этим можно сделать, а чего сейчас сделать нельзя, того нет;
//! - справа в каждом пункте — клавиши, которыми то же делается без меню;
//! - где действий много, пункт с многоточием открывает второе меню: «Выделить…», как «Отметить…» в «Файлах»;
//! - «Свернуть», «Закрыть» и «Пуск» внизу добавляет сама оболочка;
//! - правый Alt, нажатый сам по себе, и клавиша меню — то же, что правая кнопка: об этом программе думать не нужно.
use crate::bar::{self, Act};
use crate::parts::{Cells, Deed, Spot};
use os::{
    alloc::{string::String, vec::Vec},
    menu::Menu,
    words::Words,
};

/// Что сделать, когда пункт выбрали.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    /// Команда из столбца.
    Act(Act),
    Cut,
    Copy,
    Paste,
    Delete,
    /// Выделить слово, абзац, всё; снять выделение.
    Word,
    Para,
    All,
    None,
    /// Таблица, сноска, колонтитул, примечание, надпись.
    Deed(Deed),
    /// Открыть второе меню.
    More(Sub),
    /// Строка списка в окне файлов: вид файла и кодировка, номера по порядку.
    Kind(usize),
    Codec(usize),
}
/// Второе меню.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sub {
    Select,
    Dress,
    Shape,
    Cells,
    Rows,
    Insert,
}
/// Что сейчас есть и что можно.
pub struct Now {
    /// Простой текст: оформлять и вставлять в него нечего.
    pub plain: bool,
    pub changed: bool,
    pub undo: bool,
    pub redo: bool,
    /// «Выделено 3 слова» — или ничего не выделено.
    pub chosen: Option<String>,
    /// В общем буфере обмена лежит текст.
    pub paste: bool,
    /// В документе есть хоть одна буква.
    pub filled: bool,
    /// Курсор стоит у слова; в его абзаце есть буквы.
    pub word: bool,
    pub para: bool,
    /// Курсор в таблице; в каком он тексте; какие примечания у этих слов.
    pub cell: Option<Cells>,
    pub spot: Spot,
    pub remarks: Vec<usize>,
    /// Какие команды сейчас включены: у них в меню галочка.
    pub on: Vec<Act>,
}
/// Команда из столбца: значок, слова и клавиши — те же, что в её подсказке. Включённая — с галочкой.
fn put(menu: &mut Menu<Do>, words: &Words, now: &Now, act: Act) {
    let (icon, tip, keys) = bar::of(act);
    // У пункта с галочкой нужно название, а не совет: «Номера строк», а не «Показать номера строк».
    let name = match act {
        Act::Wrap => "plain.wrap",
        Act::Lines => "plain.lines",
        _ => tip,
    };
    menu.add(Do::Act(act), icon, words.say(name), keys).now(now.on.contains(&act));
}

/// Первое меню: документ и то, на что показали.
pub fn first(words: &Words, name: &str, now: &Now) -> Menu<Do> {
    let mut menu = Menu::new("text", name);
    for (act, can) in [(Act::Save, now.changed), (Act::Undo, now.undo), (Act::Redo, now.redo)] {
        if can {
            put(&mut menu, words, now, act);
        }
    }
    if now.filled {
        menu.add(Do::More(Sub::Select), "tick", words.say("menu.select"), "");
    }
    let chosen = now.chosen.as_deref();
    menu.apart().head("letters", chosen.unwrap_or(words.say("menu.here")));
    if chosen.is_some() {
        menu.add(Do::Cut, "move", words.say("menu.cut"), "Ctrl+X");
        menu.add(Do::Copy, "copy", words.say("menu.copy"), "Ctrl+C");
    }
    if now.paste {
        menu.add(Do::Paste, "copy", words.say("menu.paste"), "Ctrl+V");
    }
    if now.plain {
        menu.apart();
        put(&mut menu, words, now, Act::Wrap);
        put(&mut menu, words, now, Act::Lines);
    } else {
        menu.add(Do::More(Sub::Dress), "bold", words.say("menu.dress"), "");
        menu.add(Do::More(Sub::Shape), "align_left", words.say("menu.shape"), "");
        menu.add(Do::More(Sub::Insert), "folderplus", words.say("menu.insert"), "");
    }
    if now.cell.is_some() {
        menu.add(Do::More(Sub::Cells), "tick", words.say("menu.cells"), "");
        menu.add(Do::More(Sub::Rows), "table", words.say("menu.rows"), "");
    }
    for number in &now.remarks {
        menu.add(Do::Deed(Deed::EditRemark(*number)), "rename", words.say("remark.edit"), "");
        menu.add(Do::Deed(Deed::DropRemark(*number)), "close", words.say("remark.drop"), "");
    }
    // В сноске, колонтитуле, надписи — дорога назад и способ их убрать.
    let (drop, back) = match now.spot {
        Spot::Text => (None, false),
        Spot::Top | Spot::Foot => (Some((Deed::DropHead, "head.drop")), true),
        Spot::Note => (Some((Deed::DropNote, "note.drop")), true),
        Spot::Frame => (Some((Deed::DropFrame, "frame.drop")), true),
    };
    if back {
        menu.add(Do::Deed(Deed::Back), "back", words.say("menu.back"), "Esc");
    }
    if let Some((deed, key)) = drop {
        menu.danger(Do::Deed(deed), "trash", words.say(key), "");
    }
    if chosen.is_some() {
        menu.danger(Do::Delete, "trash", words.say("menu.delete"), "Delete");
    }
    menu
}
/// Второе меню: оно встаёт на место первого.
pub fn second(words: &Words, sub: Sub, now: &Now) -> Menu<Do> {
    // Команды из столбца, кучками: между ними — черта.
    let acts = |icon: &str, title: &str, heaps: &[&[Act]]| {
        let mut menu = Menu::new(icon, words.say(title));
        for heap in heaps {
            menu.apart();
            heap.iter().for_each(|act| put(&mut menu, words, now, *act));
        }
        menu
    };
    match sub {
        Sub::Select => {
            let mut menu = Menu::new("tick", words.say("menu.select"));
            // На пустом месте слова нет, а в пустом абзаце выделять нечего.
            if now.word {
                menu.add(Do::Word, "letters", words.say("menu.word"), "");
            }
            if now.para {
                menu.add(Do::Para, "align_left", words.say("menu.para"), "");
            }
            menu.add(Do::All, "text", words.say("menu.all"), "Ctrl+A");
            if now.chosen.is_some() {
                menu.apart().add(Do::None, "close", words.say("menu.none"), "Esc");
            }
            menu
        }
        Sub::Dress => {
            let letters = [Act::Bold, Act::Italic, Act::Underline, Act::Strike, Act::Super, Act::Sub];
            acts("bold", "menu.dress", &[&letters, &[Act::Font, Act::Size], &[Act::Clear]])
        }
        Sub::Shape => {
            let sides = [Act::Left, Act::Center, Act::Right, Act::Justify];
            acts("align_left", "menu.shape", &[&sides, &[Act::Outdent, Act::Indent], &[Act::Break]])
        }
        Sub::Cells => {
            let mut menu = Menu::new("table", words.say("menu.cells"));
            for (deed, icon, key) in [(Deed::Cell, "symbol", "cells.cell"), (Deed::Row, "list", "cells.row"), (Deed::Column, "bars", "cells.column"), (Deed::Table, "table", "cells.table")] {
                menu.add(Do::Deed(deed), icon, words.say(key), "");
            }
            menu
        }
        Sub::Rows => {
            let mut menu = Menu::new("table", words.say("menu.rows"));
            for (deed, icon, key) in [(Deed::Above, "up", "rows.above"), (Deed::Below, "down", "rows.below"), (Deed::Before, "left", "rows.before"), (Deed::After, "right", "rows.after")] {
                menu.add(Do::Deed(deed), icon, words.say(key), "");
            }
            menu.apart();
            let Some(cells) = now.cell else { return menu };
            if cells.merge {
                menu.add(Do::Deed(Deed::Merge), "copy", words.say("rows.merge"), "");
            }
            if cells.split {
                menu.add(Do::Deed(Deed::Split), "table", words.say("rows.split"), "");
            }
            menu.add(Do::Deed(Deed::Head), "pin", words.say("rows.head"), "").now(cells.head);
            menu.danger(Do::Deed(Deed::DropRow), "trash", words.say("rows.drop.row"), "");
            menu.danger(Do::Deed(Deed::DropColumn), "trash", words.say("rows.drop.column"), "");
            menu.danger(Do::Deed(Deed::DropTable), "trash", words.say("rows.drop.table"), "");
            menu
        }
        Sub::Insert => {
            let mut menu = Menu::new("folderplus", words.say("menu.insert"));
            let add = |menu: &mut Menu<Do>, deed: Deed, icon: &'static str, key: &str| {
                menu.add(Do::Deed(deed), icon, words.say(key), "");
            };
            put(&mut menu, words, now, Act::Table);
            // Сноски, надписи и примечания бывают у самого текста: ни в колонтитул, ни в другую сноску их не ставят.
            if now.spot == Spot::Text {
                if now.cell.is_none() {
                    put(&mut menu, words, now, Act::Break);
                }
                add(&mut menu, Deed::Frame, "encoding", "insert.frame");
                menu.apart();
                add(&mut menu, Deed::Note, "superscript", "insert.note");
                add(&mut menu, Deed::EndNote, "superscript", "insert.endnote");
                add(&mut menu, Deed::Remark, "rename", "insert.remark");
                menu.apart();
                add(&mut menu, Deed::Top, "arrive", "insert.top");
                add(&mut menu, Deed::Foot, "depart", "insert.foot");
            }
            menu.apart();
            add(&mut menu, Deed::PageNumber, "numbered", "insert.page");
            add(&mut menu, Deed::PageCount, "numbered", "insert.pages");
            menu
        }
    }
}
