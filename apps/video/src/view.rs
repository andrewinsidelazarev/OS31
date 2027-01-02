//! Кадр и панель управления. На весь экран панель лежит поверх кадра и сама уходит.
use crate::{Action, BAR, Error, Player, Result, play};
use os::{alloc::{format, string::String, vec::Vec}, icons, screen::*};

fn time(seconds: u64) -> String {
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

impl Player {
    pub fn timeline(&self) -> Rect {
        Rect::new(32, self.size.1 - BAR + 18, self.size.0 - 64, 6)
    }
    pub fn slider(&self) -> Rect {
        let w = self.size.0;
        let space = w / 2 - 312;
        Rect::new(w / 2 + 166, self.size.1 - 34, space.clamp(60, 160), 6)
    }
    fn zones(&self) -> [(Action, Rect); 8] {
        let (w, h) = self.size;
        let (x, y) = (w / 2, h - 34);
        let button = |dx| Rect::new(x + dx - 22, y - 20, 44, 40);
        let volume = self.slider();
        [
            (Action::Seek, Rect::new(16, h - BAR, w - 32, 36)),
            (Action::Toggle, Rect::new(x - 32, y - 24, 64, 48)),
            (Action::Back, button(-64)),
            (Action::Forward, button(64)),
            (Action::List, button(-130)),
            (Action::Output, self.output_button()),
            (Action::Volume, Rect::new(volume.x - 12, y - 18, volume.w + 24, 36)),
            (Action::Full, Rect::new(w - 76, y - 20, 60, 40)),
        ]
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<Action> {
        if !self.visible {
            return None;
        }
        self.zones().into_iter().find_map(|(act, area)| {
            let sound = self.status.about.is_some_and(|a| a.rate != 0);
            let active = match act {
                Action::Volume | Action::Output => sound,
                Action::Full | Action::List => true,
                Action::Toggle => !self.path.is_empty(),
                _ => self.status.about.is_some(),
            };
            (active && area.has(x, y)).then_some(act)
        })
    }

    fn rail(&self, paper: &mut Paper, action: Action, at: Rect, amount: Option<i32>) {
        use crate::depth;
        let (look, volume) = (self.look, action == Action::Volume);
        let (hot, down) = (self.hover == Some(action), self.drag == Some(action));
        let (x, y, w) = (at.x, at.y, at.w);
        if look.light {
            let style = if !volume { &depth::TIME } else if self.status.mute { &depth::SILENT } else { &depth::VOLUME };
            return depth::rail(paper, x, y, w, amount, style, hot, down);
        }
        let color = if !volume { 0x5CE2C6 } else if self.status.mute { look.muted } else { look.accent };
        paper.round(Rect::new(x, y - 3, w, 6), look.lift, 3);
        if let Some(long) = amount {
            if long > 0 {
                paper.round(Rect::new(x, y - 3, long, 6), color, long.min(6) / 2);
            }
            let dot = |r| Rect::new(x + long - r, y - r, 2 * r, 2 * r);
            if hot || down {
                paper.round(dot(13), look.hover, 13);
            }
            paper.round(dot(9), color, 9);
            if down {
                paper.round(dot(4), 0x101B20, 4);
            }
        }
    }

    /// Отдельно обновляем только дорожку. Тени и значки пульта не посылаем на Tang с каждым кадром.
    fn progress(&self, paper: &mut Paper) {
        let at = self.timeline();
        paper.room(2048);
        paper.fill(Rect::new(0, at.y - 18, self.size.0, 36), if self.look.light { 0xF4F7FE } else { 0x0A1019 });
        let distance = self.status.about.map(|a| (u64::from(self.status.frame) * at.w as u64 / u64::from(a.frames)) as i32);
        self.rail(paper, Action::Seek, at, distance);
    }

    fn panel(&self, paper: &mut Paper, clock_only: bool) {
        use crate::depth::{self, Kind, State};
        let (w, h) = self.size;
        let (s, look) = (self.status, self.look);
        let day = look.light;
        let (ink, soft, signal, play) = if day { (0x181E34, 0x54647C, 0x007964, 0xFFFFFF) }
            else { (0xE9F1F3, 0x92A8B5, 0x5CE2C6, 0x101B20) };
        let y = h - 34;
        paper.room(if clock_only { 1024 } else { 16000 });
        let text = |p: &mut Steps, x: i32, y: i32, font: u32, word: &str, color| {
            p.text(font, x, y - self.screen.line(font) / 2, word, color);
        };
        let sound = s.about.is_some_and(|a| a.rate != 0);
        let (pos, total) = s.about.map_or((0, 0), |a| (a.units(s.frame, 1), a.units(a.frames, 1)));
        let name = self.path.rsplit('/').next().unwrap_or("");
        let right = w / 2 - 166;
        let left = if right >= 230 { 58 } else { 16 };
        let bg = if day { depth::BAR } else { look.head };
        if clock_only {
            paper.fill(Rect::new(left, y + 1, right - left, 24), bg);
        } else {
            paper.fill(Rect::new(0, h - 68, w, 68), bg);
            paper.fill(Rect::new(0, h - 68, w, 1), if day { depth::BAR_LINE } else { look.edge });
            if day {
                paper.fill(Rect::new(0, h - 67, w, 1), 0xFFFFFF);
            }
            if left > 16 {
                paper.icon(icons::MOVIE, 18, y - 14, 28, look, Some(signal));
            }
            let name = self.screen.fit_file(BODY, name, right - left);
            text(paper, left, y - 12, BODY, &name, ink);
        }
        let label = if s.ended { self.words.say("replay") } else if s.paused { self.words.say("pause") } else { "" };
        let clock = format!("{} / {}", time(pos), time(total));
        text(paper, left, y + 12, SMALL, &clock, soft);
        let x = left + 10 + self.screen.width(SMALL, &clock);
        if s.about.is_some() && !label.is_empty() && x + self.screen.width(SMALL, label) <= right {
            text(paper, x, y + 12, SMALL, label, signal);
        }
        if clock_only { return }
        if !sound && s.about.is_some() {
            text(paper, w / 2 + 118, y, BODY, self.words.say("silent"), soft);
        }
        for (act, area) in self.zones() {
            let hot = self.hover == Some(act);
            let x = area.x + area.w / 2;
            if act == Action::Seek || !sound && matches!(act, Action::Output | Action::Volume) {
                continue;
            }
            if act == Action::Volume {
                let at = self.slider();
                self.rail(paper, act, at, Some(s.volume as i32 * at.w / 100));
                let end = at.right() + 16;
                let label = format!("{} %", s.volume);
                if end + self.screen.width(BODY, &label) < w - 78 {
                    text(paper, end, y, BODY, &label, if s.mute { soft } else { ink });
                }
                continue;
            }
            let main = act == Action::Toggle;
            let on = act == Action::List && self.list.is_some() || act == Action::Output && (s.mute || self.outputs.menu.is_some());
            let disabled = main && self.path.is_empty() || matches!(act, Action::Back | Action::Forward) && s.about.is_none();
            let radius = if main { 12 } else { 9 };
            if day {
                let state = if disabled { State::Off } else if on { State::On } else if hot { State::Hot } else { State::Rest };
                depth::cap(paper, area, radius, if main { Kind::Play } else { Kind::Key }, state);
            } else {
                let face = if disabled { look.field } else if main { signal } else if on { look.accent }
                    else if hot { look.hover } else { look.lift };
                paper.round(area, face, radius);
                if !main && !on {
                    paper.border(area, look.edge, radius);
                }
                if main && hot {
                    paper.shape(area.inside(3), 0xFF00_0000 | play, 9, 2, 0);
                }
            }
            let color = if disabled { look.muted } else if main { play } else if on && !day { look.deep }
                else if hot || on { look.accent } else { ink };
            match act {
                Action::List => paper.icon(icons::LIST, x - 11, y - 11, 22, look, Some(color)),
                Action::Toggle => {
                    let icon = if s.ended { icons::REPEAT } else if s.paused || s.about.is_none() { icons::PLAY } else { icons::PAUSE };
                    paper.icon(icon, x - 14, y - 14, 28, look, Some(color));
                }
                Action::Back | Action::Forward => {
                    // Два треугольника перемотки. Вертикальная черта в «Музыке» означает смену трека.
                    let back = act == Action::Back;
                    let triangle = if back { &icons::PREV[..1] } else { &icons::NEXT[..1] };
                    let left = x - if back { 20 } else { 16 };
                    for dx in [0, 12] {
                        paper.icon(triangle, left + dx, y - 12, 24, look, Some(color));
                    }
                }
                Action::Output => paper.icon(if s.mute || s.volume == 0 { icons::MUTE } else { icons::SOUND }, x - 12, y - 11, 22, look, Some(color)),
                Action::Full => {
                    paper.icon(if self.full { icons::WINDOW } else { icons::FULLSCREEN }, area.x + 5, y - 10, 20, look, Some(color));
                    text(paper, area.x + 28, y, SMALL, if self.full { "Esc" } else { "F11" }, color);
                }
                _ => {}
            }
        }
    }

    fn message(&self, paper: &mut Paper, height: i32) {
        let key = match self.status.error {
            Some(Error::NO_MEMORY | Error::TOO_BIG) => "memory",
            Some(Error::NOT_FOUND) => "index",
            Some(Error::NO_OPERATION) => "codec",
            Some(Error::NO_MEDIA | Error::IO | Error::DENIED) => "missing",
            Some(_) => "damaged",
            None if self.path.is_empty() => "empty",
            None => "loading",
        };
        let center = |p: &mut Steps, y, font, key, color| {
            let text = self.words.say(key);
            p.text(font, (self.size.0 - self.screen.width(font, text)) / 2, y, text, color);
        };
        paper.icon(icons::MOVIE, self.size.0 / 2 - 28, height / 2 - 76, 56, self.look, None);
        center(paper, height / 2, LABEL, key, self.look.ink);
        if self.status.error.is_some() {
            center(paper, height / 2 + 38, BODY, "retry", self.look.dim);
        }
    }

    /// Сравниваем с последним показанным кадром, не с предыдущим в файле. Даже если
    /// показ пропустил кадр, на экране не останется ни одной старой точки.
    fn destination(&self, picture: &play::Image, height: i32) -> Rect {
        let (w, h) = (self.size.0, height);
        let (iw, ih) = (picture.width, picture.height);
        // Ширина основного профиля V31 округлена до целого блока 4×4, экранное отношение сторон — 16:9.
        let (aw, ah) = if (iw, ih) == (428, 240) { (16, 9) } else { (iw, ih) };
        let (width, high) = if w * ah <= h * aw { (w, (ah * w / aw).max(1)) } else { ((aw * h / ah).max(1), h) };
        Rect::new((w - width) / 2, (h - high) / 2, width, high)
    }

    fn image(&self, paper: &mut Paper, picture: &play::Image, old: Option<&play::Image>, height: i32, uncover: bool) {
        let (iw, ih) = (picture.width, picture.height);
        let Rect { x, y, w: width, h: high } = self.destination(picture, height);
        let last = if self.visible { high.min(self.size.1 - BAR - y) } else { high };
        let stride = picture.stride();
        let columns: Vec<usize> = (0..width).map(|i| (i * iw / width) as usize * 2).collect();
        let edge = |v, out, src| (v * out + src - 1) / src;
        let mut row = Vec::with_capacity(width as usize * 2);
        for sy in (0..ih).step_by(4) {
            let bottom = (sy + 4).min(ih);
            let top = edge(sy, high, ih);
            let end = edge(bottom, high, ih).min(last);
            if top >= end {
                continue;
            }
            let begin = sy as usize * stride;
            let stop = bottom as usize * stride;
            let now = &picture.pixels()[begin..stop];
            let exposed = uncover && y + end > self.size.1 - BAR;
            let before = old.filter(|_| !exposed).map(|p| &p.pixels()[begin..stop]);
            if before == Some(now) {
                continue;
            }
            // Соседние блоки объединяем. На LINK идёт только изменившееся,
            // а вместо одноцветного участка — одна команда FILL ядра Tang.
            let mut draw = |left: i32, right: i32, color: Option<u16>| {
                let l = edge(left, width, iw);
                let r = edge(right, width, iw);
                if r <= l {
                    return;
                }
                if let Some(rgb) = color {
                    let v = u32::from(rgb);
                    paper.room(16);
                    paper.fill(Rect::new(x + l, y + top, r - l, end - top),
                               (v & 0xF800) << 8 | (v & 0x07E0) << 5 | (v & 31) << 3);
                    return;
                }
                let mut start = top;
                let mut previous = -1;
                while start < end {
                    let rows = (60000 / ((r - l) * 2 + 2)).min(end - start);
                    let band = Rect::new(x + l, y + start, r - l, rows);
                    paper.room(Steps::dots(band));
                    paper.make_rows(band, |dy, pixels| {
                        let source = (start + dy) * ih / high;
                        if previous != source {
                            let at = source as usize * stride;
                            let line = &picture.pixels()[at..at + stride];
                            row.clear();
                            for &offset in &columns[l as usize..r as usize] {
                                row.extend_from_slice(&line[offset..offset + 2]);
                            }
                            previous = source;
                        }
                        pixels.extend_from_slice(&row);
                    });
                    start += rows;
                }
            };
            // Первая запись — сплошная полоса. Служба экрана сможет менять её на месте
            // даже у окна, которое временно не помещается в видеопамяти.
            let Some(before) = before else {
                draw(0, iw, None);
                continue;
            };
            let mut run = None;
            for sx in (0..iw).step_by(4) {
                let left = sx as usize * 2;
                let right = (sx + 4).min(iw) as usize * 2;
                let lines = || (0..now.len()).step_by(stride).map(|pos| pos + left..pos + right);
                let next = if lines().all(|span| now[span.clone()] == before[span]) {
                    None
                } else {
                    let pair = [now[left], now[left + 1]];
                    let solid = lines().all(|span| now[span].chunks_exact(2).all(|p| p == pair));
                    Some(solid.then(|| u16::from_le_bytes(pair)))
                };
                if run.map(|(_, color)| color) != next {
                    if let Some((from, color)) = run {
                        draw(from, sx, color);
                    }
                    run = next.map(|color| (sx, color));
                }
            }
            if let Some((from, color)) = run {
                draw(from, iw, color);
            }
        }
    }

    pub fn render(&mut self) -> Result {
        let (status, next) = play::take();
        if status.error.is_some() {
            self.original = None;
            self.picture = None;
        }
        let mut picture = next.map(|(picture, original)| {
            self.original = original;
            picture
        });
        if status.paused && let Some(data) = self.original.take()
            && let Ok(detail) = play::detail(&data) {
            picture = Some(detail);
        }
        let finished = status.ended && !self.status.ended;
        self.repaint |= status.error != self.status.error;
        let changed_second = status.about.is_some_and(|a| a.units(status.frame, 1) != a.units(self.status.frame, 1));
        self.controls |= status != play::Status { frame: status.frame, ..self.status };
        self.status = status;
        if finished && self.list.is_none() {
            self.browse();
        }
        self.refresh_list();
        let visible = !self.full || self.list.is_some() || self.outputs.menu.is_some() || status.paused || status.ended || status.error.is_some() || self.drag.is_some() || os::clock_us() < self.bar_until;
        let uncover = self.visible && !visible;
        let bar_changed = self.full && visible != self.visible;
        self.controls |= visible != self.visible;
        self.visible = visible;
        let new = picture.is_some();
        let previous = if let Some(picture) = picture {
            self.repaint |= self.picture.as_ref().is_none_or(|old| (old.width, old.height) != (picture.width, picture.height));
            self.picture.replace(picture)
        } else { None };
        let clock = os::clock_us();
        let rail = visible && (self.controls || self.repaint || clock >= self.rail_at && !status.paused && !status.ended && status.about.is_some());
        if !(new || self.repaint || rail || uncover || visible && changed_second) {
            return Ok(());
        }
        let (w, h) = self.size;
        let height = if self.full { h } else { h - BAR };
        let image = self.picture.as_ref().filter(|_| status.error.is_none());
        // Плоскость выше обычного рисунка окна. Когда видна панель, оставляем
        // за ней нижние строки и отправляем в Tang только открытую часть кадра.
        let was = self.plane;
        if let Some(frame) = image.filter(|_| self.can_scale && self.list.is_none() && !status.paused && !status.ended) {
            if new || self.repaint || bar_changed {
                let mut at = self.destination(frame, height);
                let mut rows = frame.height;
                let bottom = h - BAR - at.y;
                if self.full && visible && bottom < at.h {
                    rows = ((frame.height * bottom + at.h / 2) / at.h).max(1);
                    at.h = bottom;
                }
                self.plane = frame.width <= 640 && frame.height <= 480 && frame.width <= at.w && rows <= at.h
                    && match if frame.blocked {
                        self.screen.video_blocks(self.window, at, frame.width, rows, frame.tiles())
                    } else if frame.tiled != 0 {
                        self.screen.video_tiles(self.window, at, frame.width, rows, frame.height, frame.tiles())
                    } else {
                        self.screen.video(self.window, Some((at, (frame.width, rows), &frame.pixels()[..rows as usize * frame.stride()])))
                    } {
                        Ok(()) => {
                            if self.measuring {
                                let us = os::clock_us() - clock;
                                self.screen_us += us;
                                if us > self.slow_screen { self.slow_screen = us; self.slow_at = status.frame; }
                            }
                            self.scaled = self.scaled.wrapping_add(1);
                            true
                        }
                        Err(why) => {
                            if why == Error::NO_OPERATION { self.can_scale = false }
                            false
                        }
                    };
            }
        } else {
            self.plane = false;
        }
        if was && !self.plane {
            self.screen.video(self.window, None)?;
        }
        // Перекрытое окно, старое ядро и пауза используют обычный рисунок.
        if !self.plane && status.error.is_none() && let Some(frame) = self.picture.as_mut() {
            frame.unpack()?;
        }
        let image = self.picture.as_ref().filter(|_| status.error.is_none());
        self.repaint |= was != self.plane;
        let mut paper = Paper::new(&self.screen, self.window);
        if self.repaint {
            paper.fill(Rect::new(0, 0, w, h), if image.is_some() { 0 } else { self.look.bg });
        } else if uncover {
            paper.fill(Rect::new(0, h - BAR, w, BAR), if image.is_some() { 0 } else { self.look.bg });
        }
        if !self.plane && (new || self.repaint || uncover) {
            if let Some(image) = image {
                let old = if self.repaint { None } else { previous.as_ref().filter(|p| p.tiled == 0).or_else(|| previous.is_none().then_some(image)) };
                self.image(&mut paper, image, old, height, uncover);
            } else {
                self.message(&mut paper, height);
            }
        }
        if rail {
            self.progress(&mut paper);
            self.rail_at = clock + 250_000;
        }
        if visible && (self.controls || self.repaint || changed_second) {
            self.panel(&mut paper, !self.controls && !self.repaint);
        }
        if let Some(list) = &self.list {
            self.draw_list(&mut paper, list);
        }
        self.repaint = false;
        self.controls = false;
        if new && image.is_some() && !self.plane {
            paper.finish_frame()?;
        } else {
            paper.finish()?;
        }
        if new {
            play::presented(status.order);
            if self.measuring {
                let sent = os::clock_us();
                // Первый кадр виден во время предварительного чтения.
                // Со второго измеряем интервал между возвратами службы экрана.
                if self.previous_send > 1 {
                    let dt = sent - self.previous_send;
                    if dt > self.max_interval { self.max_interval = dt; self.max_at = status.frame; }
                    if let Some(a) = status.about && dt * 2 > a.units(1, 1_000_000) * 3 {
                        self.long_intervals += 1;
                    }
                }
                self.previous_send = if self.previous_send == 0 { 1 } else { sent };
                // Отдельные срезы для длинных файлов. Счётчик экрана
                // относится к показанным кадрам, а не к декодированным.
                if self.previous_send > 1 && sent >= self.report_at {
                    if let Ok(shown) = self.screen.shown_frames(self.window) {
                        let free = os::memory().map_or(0, |m| m.pages_free * (m.page_size / 1024));
                        os::info!("VIDEO_PROGRESS us={sent} frame={} shown={shown} send={} late={} free_kib={free}",
                                  status.frame, self.screen_us, self.long_intervals);
                    }
                    self.report_at = sent + 5_000_000;
                }
            }
        }
        if let Some(old) = previous {
            play::recycle(old);
        }
        if self.measuring && finished {
            // Дать службе экрана закончить последний обмен и сменить буфер в гашении.
            os::sleep(core::time::Duration::from_millis(100));
            let shown = self.screen.shown_frames(self.window)?;
            let source = status.about.map_or(0, |about| about.frames);
            os::info!("VIDEO_DISPLAY send={} slowsend={} interval={} late={} slowat={} maxat={}",
                      self.screen_us, self.slow_screen, self.max_interval, self.long_intervals, self.slow_at, self.max_at);
            os::info!("VIDEO_RESULT full={} shown={shown} source={source} us={} gaps={} hw={} sw={} scaled={}",
                      u32::from(self.full), status.elapsed, status.gaps, status.hw, status.sw, self.scaled);
            self.measuring = false;
        }
        Ok(())
    }
}
