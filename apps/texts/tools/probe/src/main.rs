//! Щуп ядра для проверок на ПК. Запуск: `probe <команда> <параметры>`.
//!
//! | Команда | Что делает |
//! |---|---|
//! | `face <шрифт>` | печатает сведения о шрифте: гарнитура, начертание, размеры |
//! | `glyphs <шрифт> <кегль> <текст> <файл>` | рисует каждый знак текста и пишет в файл: код, глиф, ширину, место и точки |
//! | `line <шрифт> <кегль> <текст> <файл.pgm>` | пишет строку текста серой картинкой: чёрным по белому |
//! | `tell <файл>` | читает RTF, DOCX или TXT и пересказывает документ строками — такими же, как `make_samples.py` |
//! | `convert <файл> <файл>` | читает один формат и пишет другой: по расширению |
//! | `page <текст> <ширина> <масштаб %> <файл.ppm> <шрифты…>` | раскладывает документ и рисует его лентой шириной в столько точек |
use engine::doc::{self, Align, CharStyle, Doc, ParaStyle, Pos};
use engine::fonts::Book;
use engine::layout;
use engine::paint::{self, Band, Cache, View};
use engine::plain;
use engine::raster::{self, Shape};
use engine::ttf::Face;
use std::io::Write;

fn open(path: &str) -> Face {
    let bytes = std::fs::read(path).unwrap_or_else(|why| panic!("{path}: {why}"));
    Face::open(Box::new(bytes), 0).unwrap_or_else(|why| panic!("{path}: {why:?}"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["face", path] => {
            let face = open(path);
            println!("family {}", face.family);
            println!("style {}", face.style);
            println!("units {} glyphs {} ascent {} descent {} gap {} xheight {}", face.units, face.glyphs, face.ascent, face.descent, face.gap, face.x_height);
            println!("bold {} italic {} mono {} kerning {}", face.bold, face.italic, face.mono, face.has_kerning());
            println!("underline {:?} strike {:?}", face.underline, face.strike);
        }
        ["glyphs", path, size, text, out] => glyphs(&open(path), size.parse().expect("кегль"), text, out, false, 0.0),
        ["glyphs", path, size, text, out, "slant"] => glyphs(&open(path), size.parse().expect("кегль"), text, out, true, 0.0),
        ["glyphs", path, size, text, out, "bold", by] => glyphs(&open(path), size.parse().expect("кегль"), text, out, false, by.parse().expect("толщина")),
        ["line", path, size, text, out] => line(&open(path), size.parse().expect("кегль"), text, out),
        // Распаковать пакет шрифтов в папку и сказать, что в нём было.
        ["unpack", path, out] => {
            let started = std::time::Instant::now();
            let cabinet = engine::cabinet::open(&std::fs::read(path).expect("пакет"), 4 << 20).expect("архив");
            println!("ms {}", started.elapsed().as_micros() as f32 / 1000.0);
            for (name, bytes) in cabinet.files() {
                std::fs::write(format!("{out}/{name}"), bytes).expect("запись");
                println!("{name} {}", bytes.len());
            }
        }
        ["tell", path] => tell(&load(path)),
        // Весь документ словами: с таблицами, сносками, колонтитулами и надписями. Одинаковые пересказы — одинаковые документы.
        ["retell", path] => {
            let it = load(path);
            println!("{}\nпотери {:b}", engine::rich::told(&it.doc), it.lost.0);
        }
        ["convert", path, out] => {
            let doc = load(path).doc;
            let started = std::time::Instant::now();
            let bytes = if out.ends_with(".docx") { engine::docx::write(&doc) } else { engine::rtf::write(&doc) };
            eprintln!("запись: {:.1} мс, {} байт", started.elapsed().as_micros() as f32 / 1000.0, bytes.len());
            std::fs::write(out, bytes).expect("запись");
        }
        ["sheets", file, zoom, out, fonts @ ..] => sheets(file, zoom.parse().expect("масштаб"), out, fonts),
        ["speed", file, fonts @ ..] => speed(file, fonts),
        ["page", file, wide, zoom, out, fonts @ ..] => page(file, wide.parse().expect("ширина"), zoom.parse().expect("масштаб"), out, fonts),
        _ => {
            eprintln!("probe face <шрифт> | glyphs <шрифт> <кегль> <текст> <файл> [slant | bold <точек>]");
            std::process::exit(2);
        }
    }
}

fn load(path: &str) -> engine::rich::Opened {
    let bytes = std::fs::read(path).unwrap_or_else(|why| panic!("{path}: {why}"));
    let started = std::time::Instant::now();
    let opened = if engine::docx::is(&bytes) || engine::docx::is_compound(&bytes) {
        engine::docx::read(&bytes)
    } else if engine::rtf::is(&bytes) {
        engine::rtf::read(&bytes)
    } else {
        Ok(engine::rich::Opened { doc: Doc::from_plain(plain::decode(&bytes, None).text), lost: Default::default() })
    };
    eprintln!("чтение: {:.1} мс", started.elapsed().as_micros() as f32 / 1000.0);
    opened.unwrap_or_else(|why| panic!("{path}: {why:?}"))
}
/// Сколько занимает раскладка всего документа и одна набранная буква: в начале, посередине, в последнем абзаце каждого места.
fn speed(file: &str, fonts: &[&str]) {
    let mut it = load(file);
    let mut book = Book::new();
    for path in fonts {
        book.add(open(path));
    }
    let mut flow = engine::flow::Flow::new();
    let started = std::time::Instant::now();
    flow.sync(&mut it.doc, &book);
    println!("абзацев {}, страниц {}, вся раскладка {:.1} мс", it.doc.paras.len(), flow.pages(), started.elapsed().as_micros() as f32 / 1000.0);
    let (body, all) = (it.doc.body(), it.doc.paras.len());
    let cell = (0..body).filter(|para| it.doc.paras[*para].home != 0).nth(5);
    for (place, para) in [("начало", Some(0)), ("середина", Some(body / 2)), ("конец", Some(body - 1)), ("ячейка", cell), ("сноска или колонтитул", (all > body).then_some(all - 1))] {
        let Some(para) = para else { continue };
        let mut at = doc::Pos { para, at: 0 };
        let mut worst = 0;
        let started = std::time::Instant::now();
        for letter in ["с", "л", "о", "в", "о", " "].repeat(5) {
            let one = std::time::Instant::now();
            at = it.doc.insert(at, letter, 0, true);
            flow.sync(&mut it.doc, &book);
            worst = worst.max(one.elapsed().as_micros());
        }
        println!("{place}: буква {:.2} мс, самая долгая {:.2} мс", started.elapsed().as_micros() as f32 / 30_000.0, worst as f32 / 1000.0);
    }
}
/// Пересказ: абзац — строка `P`, под ней его куски. Длины — в твипах.
fn tell(it: &engine::rich::Opened) {
    let doc = &it.doc;
    let labels: std::collections::BTreeMap<usize, String> = doc.labels().into_iter().collect();
    let color = |color: u32| if color == doc::AUTO { "auto".into() } else { format!("{color:06X}") };
    for para in 0..doc.paras.len() {
        let shape = doc.shapes.get(doc.paras[para].shape);
        println!(
            "P {} left={} right={} first={} before={} after={} line={} label='{}' page={} named={}",
            format!("{:?}", shape.align).to_lowercase(), shape.left, shape.right, shape.first, shape.before, shape.after, shape.line, labels.get(&para).map_or("", |label| label), u8::from(shape.page_before), shape.named
        );
        let mut from = 0;
        for run in doc.runs(para) {
            let look = doc.chars.get(run.style);
            let end = from + run.len as usize;
            if let Some(doc::Object::Picture { width, height, .. }) = usize::from(run.object).checked_sub(1).map(|at| &doc.objects[at]) {
                println!("  картинка {width}x{height}");
            } else {
                let marks: String = [(doc::BOLD, 'b'), (doc::ITALIC, 'i'), (doc::UNDERLINE, 'u'), (doc::STRIKE, 's'), (doc::SUPER, '^'), (doc::SUB, 'v')].iter().filter(|(bit, _)| look.marks & bit != 0).map(|(_, sign)| *sign).collect();
                let link = usize::from(look.link).checked_sub(1).map_or("", |at| &doc.links[at]);
                println!("  {} {} [{marks}] {} {} '{link}' '{}'", doc.fonts[usize::from(look.font)], f32::from(look.size) / 2.0, color(look.color), color(look.back), &doc.text(para)[from..end]);
            }
            from = end;
        }
    }
    let lost: Vec<&str> = engine::rich::Lost::ALL.iter().filter(|(one, _)| it.lost.has(*one)).map(|(_, key)| *key).collect();
    println!("лист {:?}\nне взято: {}", doc.page, lost.join(", "));
}

/// Каждый знак: код (4 байта), глиф (2), ширина в единицах шрифта (2), сдвиг влево и вверх (по 2, со знаком), ширина и
/// высота картинки (по 2), потом точки. Числа — младшим байтом вперёд. Знак, который не нарисовался, — ширина 0xFFFF.
fn glyphs(face: &Face, size: f32, text: &str, out: &str, slant: bool, bold: f32) {
    let mut file = std::fs::File::create(out).expect("файл для ответа");
    let mut pair = None;
    for sign in text.chars() {
        let glyph = face.glyph(sign);
        let kern = pair.map_or(0, |left| face.kern(left, glyph));
        pair = Some(glyph);
        let mut row = Vec::new();
        row.extend_from_slice(&(sign as u32).to_le_bytes());
        row.extend_from_slice(&glyph.to_le_bytes());
        row.extend_from_slice(&face.advance(glyph).to_le_bytes());
        row.extend_from_slice(&kern.to_le_bytes());
        match raster::draw(face, glyph, Shape { size, shift: 0.0, slant, bold }) {
            Some(bitmap) => {
                for value in [bitmap.left as i16, bitmap.top as i16, bitmap.width as i16, bitmap.height as i16] {
                    row.extend_from_slice(&value.to_le_bytes());
                }
                row.extend_from_slice(&bitmap.alpha);
            }
            None => row.extend_from_slice(&[0, 0, 0, 0, 0xFF, 0xFF, 0, 0]),
        }
        file.write_all(&row).expect("запись ответа");
    }
}

/// Строка текста картинкой PGM. Перо идёт дробными шагами, а буква рисуется со сдвигом на ближайшую четверть точки.
fn line(face: &Face, size: f32, text: &str, out: &str) {
    let scale = size / f32::from(face.units);
    let (ascent, high) = ((f32::from(face.ascent) * scale).ceil() as i32, (f32::from(face.ascent + face.descent) * scale).ceil() as usize + 2);
    let wide = text.chars().map(|sign| f32::from(face.advance(face.glyph(sign))) * scale).sum::<f32>().ceil() as usize + 8;
    let mut sheet = vec![255u8; wide * high];
    let mut pen = 4.0f32;
    for sign in text.chars() {
        let glyph = face.glyph(sign);
        let quarter = ((pen - pen.floor()) * 4.0).floor() / 4.0;
        if let Some(bitmap) = raster::draw(face, glyph, Shape { size, shift: quarter, slant: false, bold: 0.0 }) {
            for row in 0..bitmap.height {
                for column in 0..bitmap.width {
                    let (x, y) = (pen.floor() as i32 + bitmap.left + column as i32, ascent + 1 - bitmap.top + row as i32);
                    if x >= 0 && (x as usize) < wide && y >= 0 && (y as usize) < high {
                        let at = y as usize * wide + x as usize;
                        sheet[at] = (u32::from(sheet[at]) * (255 - u32::from(bitmap.alpha[row * bitmap.width + column])) / 255) as u8;
                    }
                }
            }
        }
        pen += f32::from(face.advance(glyph)) * scale;
    }
    let mut file = std::fs::File::create(out).expect("файл для ответа");
    file.write_all(format!("P5 {wide} {high} 255\n").as_bytes()).and_then(|()| file.write_all(&sheet)).expect("запись ответа");
}

/// Документ для проверок пишется простым текстом с пометками — щуп превращает их в оформление:
/// строка с `# ` — заголовок, с `= ` — по центру, с `> ` — по ширине с красной строкой, с `S ` и `T ` — 10 и 8 пунктов; внутри строки `*жирный*`,
/// `_курсив_`, `~подчёркнутый~`, `^маркер^`, `|выделенное|`. Это язык щупа, а не программы.
fn marked(text: &str) -> (Doc, Vec<(usize, u32, u32)>) {
    // Выделение: абзац и байты в нём. В тексте оно обозначено знаками `|…|`.
    let (mut chosen, mut open) = (Vec::new(), None::<u32>);
    let mut doc = Doc::new();
    doc.fonts.push("Liberation Sans".into());
    let mut at = Pos::default();
    for (number, line) in text.lines().enumerate() {
        if number > 0 {
            at = doc.insert(at, "\n", 0, false);
        }
        let (kind, body) = match line.split_at_checked(2) {
            Some((mark @ ("# " | "= " | "> " | "S " | "T "), rest)) => (mark, rest),
            _ => ("", line),
        };
        let start = at;
        let mut look = CharStyle::PLAIN;
        for part in body.split_inclusive(['*', '_', '~', '^', '|']) {
            let (word, mark) = match part.char_indices().next_back() {
                Some((last, sign)) if "*_~^|".contains(sign) => (&part[..last], Some(sign)),
                _ => (part, None),
            };
            let style = doc.chars.id(look);
            at = doc.insert(at, word, style, false);
            match mark {
                Some('*') => look.marks ^= doc::BOLD,
                Some('_') => look.marks ^= doc::ITALIC,
                Some('~') => look.marks ^= doc::UNDERLINE,
                Some('^') => look.back = if look.back == doc::AUTO { 0xFFE066 } else { doc::AUTO },
                Some('|') => match open.take() {
                    Some(from) => chosen.push((at.para, from, at.at as u32)),
                    None => open = Some(at.at as u32),
                },
                _ => {}
            }
        }
        match kind {
            "# " => {
                doc.restyle(start, at, |look| CharStyle { font: 1, size: 40, marks: look.marks | doc::BOLD, ..look });
                doc.reshape(at.para, at.para, |shape| ParaStyle { before: 240, after: 120, ..shape });
            }
            "= " => doc.reshape(at.para, at.para, |shape| ParaStyle { align: Align::Center, ..shape }),
            // Мелкий текст: 10 и 8 пунктов — чтобы видеть, что на экране ещё читается.
            "S " | "T " => {
                let size = if kind == "S " { 20 } else { 16 };
                doc.restyle(start, at, |look| CharStyle { size, ..look });
                doc.reshape(at.para, at.para, |_| ParaStyle { after: 120, ..ParaStyle::PLAIN });
            }
            "> " => doc.reshape(at.para, at.para, |shape| ParaStyle { align: Align::Justify, first: 567, after: 120, ..shape }),
            // Новый абзац наследует свойства прежнего (так работает Enter); строке без пометки возвращаем обычные.
            _ => doc.reshape(at.para, at.para, |_| ParaStyle::PLAIN),
        }
    }
    (doc, chosen)
}

/// Цвета листа — как у светлой темы программы.
fn look(scale: f32) -> View<'static> {
    View { scale, ink: 0x1A1A1A, select: 0xB8D4FF, paper: 0xFFFFFF, frame: 0xD8DEE8, line: 0x8997AB, mark: 0x5544C5, dim: 0x54647C, talk: 0xFFF1D9, dash: 0x99530A, note: 0x00396F, rule: 0x8191A9, seam: 0x6E7C96, night: None, live: None, pages: Default::default(), pictures: &() }
}
/// Весь документ лентой листов, как его показывает программа: с таблицами, колонтитулами, сносками и надписями.
fn sheets(file: &str, zoom: f32, out: &str, fonts: &[&str]) {
    let mut doc = load(file).doc;
    let mut book = Book::new();
    for path in fonts {
        book.add(open(path));
    }
    let mut flow = engine::flow::Flow::new();
    let started = std::time::Instant::now();
    flow.sync(&mut doc, &book);
    let scale = zoom / 100.0 * 96.0 / 1440.0;
    let (wide, high) = (((doc.page.width as f32 * scale) as usize).max(1), (flow.height() * scale).ceil() as usize);
    println!("листов {} раскладка {:.1} мс точек {wide}x{high}", flow.pages(), started.elapsed().as_micros() as f32 / 1000.0);
    let mut sheet = vec![0xFFFFu16; wide * high];
    let mut cache = Cache::new(1 << 20);
    for (number, pixels) in sheet.chunks_mut(wide * 32).enumerate() {
        let mut band = Band { height: pixels.len() / wide, pixels, width: wide, left: 0, top: (number * 32) as i32 };
        for leaf in flow.leaves.iter().skip(1) {
            let y = (leaf.line * scale) as i32;
            band.fill(0, y, wide as i32, y + 1, paint::point(0x8997AB));
        }
        paint::tape(&mut band, &doc, &flow, &book, &mut cache, &look(scale), doc.page.left as f32 * scale, 0.0, None);
    }
    save(out, wide, &sheet);
}
/// Точки экрана — в картинку PPM.
fn save(out: &str, wide: usize, sheet: &[u16]) {
    let mut file = std::fs::File::create(out).expect("файл для ответа");
    let rgb: Vec<u8> = sheet.iter().flat_map(|&p| [(p >> 8 & 0xF8) as u8, (p >> 3 & 0xFC) as u8, (p << 3 & 0xF8) as u8]).collect();
    file.write_all(format!("P6 {wide} {} 255\n", sheet.len() / wide.max(1)).as_bytes()).and_then(|()| file.write_all(&rgb)).expect("запись ответа");
}

/// Разложить документ в колонку листа A4 и нарисовать лентой: ширина — столько точек, высота — сколько вышло.
/// В первой строке ответа — число абзацев, строк и высота в точках.
fn page(file: &str, wide: usize, zoom: f32, out: &str, fonts: &[&str]) {
    let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("{file}: {why}"));
    let (doc, chosen) = marked(&plain::decode(&bytes, None).text);
    let mut book = Book::new();
    for path in fonts {
        book.add(open(path));
    }
    let scale = zoom / 100.0 * 96.0 / 1440.0;
    let column = (doc.page.width - doc.page.left - doc.page.right) as f32;
    let labels: std::collections::BTreeMap<usize, String> = doc.labels().into_iter().collect();
    let laid: Vec<layout::Laid> = (0..doc.paras.len()).map(|para| layout::lay(&doc, para, &book, column, labels.get(&para).map_or("", |label| label), Default::default(), &[])).collect();
    let total: f32 = laid.iter().map(|one| one.height).sum();
    let high = (total * scale).ceil() as usize + 32;
    let left = (wide as f32 - column * scale) / 2.0;
    let mut sheet = vec![0xFFFFu16; wide * high];
    let mut cache = Cache::new(256 << 10);
    let view = look(scale);
    // Рисуем полосами по 32 строки точек — так же, как это будет делать программа.
    for (number, pixels) in sheet.chunks_mut(wide * 32).enumerate() {
        let mut band = Band { height: pixels.len() / wide, pixels, width: wide, left: 0, top: (number * 32) as i32 };
        let mut y = 16.0;
        for (para, one) in laid.iter().enumerate() {
            let select = chosen.iter().find(|(place, ..)| *place == para).map(|&(_, from, to)| (from, to));
            paint::paragraph(&mut band, &doc, para, one, &book, &mut cache, &view, left, y, select);
            y += one.height * scale;
        }
    }
    let lines: usize = laid.iter().map(|one| one.lines.len()).sum();
    println!("paragraphs {} lines {lines} height {high} cache {}", doc.paras.len(), cache.bytes());
    // Где раскладка поставила каждую строку, в точках: верх, низ, левый и правый край текста. Проверка сверит это
    // с тем, что на самом деле нарисовано.
    let mut y = 16.0;
    for (para, one) in laid.iter().enumerate() {
        let mut top = y + one.before * scale;
        for line in &one.lines {
            let text = &doc.text(para)[line.from as usize..line.to as usize];
            let gaps = text.trim_end().matches(' ').count() as f32;
            let from = left + line.x * scale;
            println!("line {:.1} {:.1} {:.1} {:.1} {}", top, top + line.height * scale, from, from + (line.width + line.stretch * gaps) * scale, text.trim_end().chars().count());
            top += line.height * scale;
        }
        y += one.height * scale;
    }
    save(out, wide, &sheet);
}
