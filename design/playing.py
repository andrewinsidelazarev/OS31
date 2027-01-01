"""Свёрнутая «Музыка». Восемь образцов из заголовка С и готовых рисунков OS31."""
from dataclasses import dataclass, replace
from pathlib import Path
import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
TEMP = r"E:\zx\cache\tmp\codex_playing"
os.environ["TMP"] = os.environ["TEMP"] = os.environ["TMPDIR"] = TEMP
from render import OUT, ROOT, config, icons, rounded, width
from music import ROUTES, TRACKS, clock, cover, settings
from viewer import filename
from weather import DAY, MOON, Desk, fit
from wallpapers import screen565
# При импорте сценарий обоев выбирает свою временную папку.
os.environ["TMP"] = os.environ["TEMP"] = os.environ["TMPDIR"] = TEMP
from PIL import Image, ImageDraw


# Знак и слова о состоянии, короткая подпись на панели, краска и действие.
STATES = {
    "playing": ("bars", "Играет", "Играет", "LIVE", "pause"),
    "paused": ("pause", "Пауза", "Пауза", "WAIT", "play"),
    "loading": ("clock", "Открывается…", "Ждём…", "WAIT", "play"),
    "error": ("warning", "Не играет", "Ошибка", "ERROR", "restart"),
    "ended": ("tick", "Очередь доиграла", "Конец", "TEXT", "play"),
}


@dataclass(frozen=True)
class Track:
    title: str = ""
    artist: str = ""
    file: str = ""
    station: str = ""
    art: int = -1
    elapsed: int = 0
    length: int | None = None
    state: str = "playing"
    route: str = "dac"
    prev: bool = True
    next: bool = True

    def labels(self, room, s):
        name = self.title or self.station
        title = fit(name, s.TITLE, room) if name else filename(self.file, room, s.TITLE)
        # У станции без названия песни её собственное имя уже стоит наверху.
        info = [self.artist]
        if self.station and self.station != name:
            info.append(self.station)
        detail = " · ".join(filter(None, info))
        if self.station and width(detail, s.LABEL) > room:
            detail = self.station if self.station != name else self.artist
        return title, fit(detail, s.LABEL, room)


def sample(key, **changes):
    song = TRACKS[key]
    return replace(Track(song.title, song.artist, art=song.cover, elapsed=song.elapsed,
                         length=song.length), **changes)


SEA = sample("song")
FLAC = sample("flac", route="bt")
RADIO = sample("unknown", station=TRACKS["unknown"].artist, artist="", route="bt", prev=False, next=False)
FILE = sample("filename", title="", file="Запись_ночного_эфира_0042.xm", prev=False)
AY = sample("ay", route="ay", length=None)


class Playing(Desk):
    def __init__(self, percent=100, light=False):
        super().__init__(percent, light)
        s = self.p = config(percent, "os_playing.h", "OS_PLAYING_")
        m = settings(percent, light)
        for key in ("LIVE", "WAIT", "ERROR", "SIGNAL", "SLEEVE", "RIM", "GROOVE", "DISC"):
            value = getattr(s, key + ("_LIGHT" if light else "_DARK"))
            setattr(s, key, value)
        for key in ("SIGNAL", "SLEEVE", "RIM", "GROOVE", "DISC",
                    "TITLE", "LABEL", "BODY", "LINE_14", "LINE_16", "LINE_18", "LINE_24",
                    "PLAY_W", "PLAY_H", "PLAY_R", "PLAY_FG", "PLAY_ICON", "SKIP_DX",
                    "BUTTON_H", "BUTTON_R", "NAV_ICON", "GRIP", "HIT_H", "PRESS_DOT"):
            assert getattr(s, key) == getattr(m, key), key
        for key in ("PANEL_H", "PANEL_CELL", "PANEL_PAD_Y", "BAR_H", "BAR_CELL",
                    "BAR_PAD_Y", "CELL_GAP", "FREE_R", "FREE_MARGIN", "FREE_GAP",
                    "PANEL_BG", "GLASS", "SHADOW", "SHADOW_DY", "FOCUS", "FOCUS_LINE", "FOCUS_OUT"):
            assert getattr(s, key) == getattr(self.wx, key), key

    def cell(self, kind, x, y, t, action=""):
        """Единая зона раскрытия. Обложка и название всегда внутри плиты."""
        s = self.p
        symbol, _, word, color, _ = STATES[t.state]
        w, h, r, icon, gap = (getattr(s, kind.upper() + "_" + k)
                               for k in ("W", "CELL", "R", "ICON", "GAP"))
        cy = y + h//2
        if action in ("open", "hover", "press"):
            self.box(x, y, w, h, s.HOVER if action == "hover" else s.OPEN, r,
                     s.TEXT if action == "press" else None, s.FOCUS_LINE)
        if action == "open":
            self.box(x+(w-s.MARK_W)//2, y+h-s.MARK_BOTTOM-s.MARK_H,
                     s.MARK_W, s.MARK_H, s.MARK, s.MARK_H//2)
        if action == "focus":
            self.box(x, y, w, h, None, r, s.FOCUS, s.FOCUS_LINE)
        room = w - 2*s.PANEL_PAD_X - icon - gap
        label = kind == "panel" and width(word, s.PANEL_FONT) <= room
        second = width(word, s.PANEL_FONT) if label else s.BAR_STATE
        left = x + (w-icon-gap-second)//2
        self.icon("music_app", left+icon//2, cy, icon)
        fg = getattr(s, color)
        if label:
            self.text(left+icon+gap, cy, word, s.PANEL_FONT, fg, limit=room)
        else:
            self.icon(symbol, left+icon+gap+second//2, cy, second, fg)

    def sleeve(self, index):
        s = self.p
        a, d, b = s.PAD, s.COVER, s.RIM_W
        self.box(a-b, a-b, d+2*b, d+2*b, s.RIM, s.COVER_R)
        if index >= 0:
            self.pic.paste(cover(index, d), (self.ox+a, self.oy+a), rounded(d, d, s.COVER_R, 0))
            return
        self.box(a, a, d, d, s.SLEEVE, s.COVER_R)
        c = a + d//2
        def disc(r, body=None, edge=None):
            self.box(c-r, c-r, 2*r, 2*r, body, r, edge, s.RULE)
        disc(s.DISC_R, s.DISC, s.GROOVE)
        for k in range(1, s.RINGS+1):
            disc(s.DISC_R-k*s.RING_STEP, edge=s.GROOVE)
        disc(s.LABEL_R, s.SIGNAL)
        disc(s.HOLE_R, s.DISC)

    def metadata(self, t, action):
        s = self.p
        b = s.RESTORE_PAD
        area = b, b, s.W-2*b, s.RESTORE_H
        self.focus(*area, s.RESTORE_R, action)
        if action in ("hover", "press"):
            hot = action == "hover"
            self.box(*area, None, s.RESTORE_R, s.TEXT if hot else s.PRESS,
                     s.RULE if hot else s.FOCUS_LINE)
        self.sleeve(t.art)
        key, status, _, tone, _ = STATES[t.state]
        left, right, y = s.META_X, s.W-s.PAD, s.STATE_CY
        n = s.STATE_ICON
        fg = getattr(s, tone)
        self.icon(key, left+n//2, y, n, fg)
        x = left+n+s.ICON_GAP
        used = self.text(x, y, status, s.BODY, fg, limit=right-x-n-s.ROUTE_GAP)
        room = right-(x+used+s.ROUTE_GAP)-n-s.ICON_GAP
        icon, name = ROUTES[t.route]
        short = {"dac": "ЦАП", "headphones": "Наушники", "evo_card": "Evo"}[icon]
        label = next((v for v in (name, short) if width(v, s.BODY) <= room), "")
        end = right
        if label:
            end -= self.text(right, y, label, s.BODY, s.TEXT, "r", room) + s.ICON_GAP
        self.icon(icon, end-n//2, y, n, s.TEXT)
        title, artist = t.labels(right-left, s)
        self.text(left, s.NAME_CY if artist else s.SINGLE_CY, title, s.TITLE, s.FG, limit=right-left)
        if artist:
            self.text(left, s.ARTIST_CY, artist, s.LABEL, s.LIVE, limit=right-left)

    def timeline(self, t, action, seekable):
        s = self.p
        a, y = s.PAD, s.RAIL_CY
        w = s.W-2*a
        # У прямого эфира длины нет даже при смене меток внутри передачи.
        total = 0 if t.station else t.length or 0
        ended = t.state == "ended"
        elapsed = (total if ended else min(total, t.elapsed)) if total else t.elapsed
        if t.state in ("loading", "error"):
            self.box(a, y, w, s.RULE, s.EDGE)
            return
        left = clock(elapsed)
        right = clock(total) if total else "Эфир" if t.station else "—"
        n = next(n for n in (s.LABEL, s.BODY, s.SMALL)
                 if max(width(left, n), width(right, n)) <= s.TIME_W)
        self.text(a, s.CONTROL_CY, left, n, s.FG, limit=s.TIME_W)
        self.text(s.W-a, s.CONTROL_CY, right, n if total else s.LABEL, s.TEXT, "r", s.TIME_W)
        if not total:
            self.box(a, y, w, s.RULE, s.EDGE)
            return
        active = seekable and not ended
        if active and action == "focus":
            b, h = s.FOCUS_OUT, s.RAIL_FOCUS_H
            self.box(a-b, y-h//2, w+2*b, h, None, s.BUTTON_R, s.FOCUS, s.FOCUS_LINE)
        x, travel = a+s.GRIP//2, w-s.GRIP
        filled = (elapsed*travel + total//2)//total
        h = s.TRACK_H
        self.box(x, y-h//2, travel, h, s.TRACK_BG, h//2)
        # На нуле оставляем точку внутри дорожки её же цветом. Число
        # шагов постоянно, поэтому экран сравнивает рисунки по частям.
        if filled:
            self.box(x, y-h//2, filled, h, s.SIGNAL, min(h, filled)//2)
        else:
            self.box(x+h//2, y, 1, 1, s.TRACK_BG)
        if active:
            def dot(d, col):
                self.box(x+filled-d//2, y-d//2, d, d, col, d//2)
            if action == "hover":
                dot(s.HALO, s.HOVER)
            dot(s.GRIP, s.SIGNAL)
            if action == "press":
                dot(s.PRESS_DOT, s.PLAY_FG)

    def control(self, sign, t, action):
        s = self.p
        main = sign == 0
        cx, cy = s.W//2 + sign*s.SKIP_DX, s.CONTROL_CY
        if main:
            w, h, r, d = s.PLAY_W, s.PLAY_H, s.PLAY_R, s.PLAY_ICON
            key, enabled = STATES[t.state][-1], t.state != "loading"
            bg, fg = s.SIGNAL, s.PLAY_FG
        else:
            w, h, r, d = s.BUTTON_W, s.BUTTON_H, s.BUTTON_R, s.NAV_ICON
            key, enabled = ("prev", t.prev) if sign < 0 else ("next", t.next)
            bg, fg = s.BUTTON_BG, s.FG
        x, y = cx-w//2, cy-h//2
        edge, line = None, s.RULE
        if not enabled:
            action, bg, fg = "", s.DISABLED_BG, s.DISABLED
        elif action == "press":
            if main:
                bg, fg, edge, line = s.DISABLED_BG, s.SIGNAL, s.SIGNAL, s.FOCUS_LINE
            else:
                bg, fg = s.PRESS, s.PRESS_FG
        elif action == "hover" and not main:
            bg, edge = s.HOVER, s.EDGE
        self.box(x, y, w, h, bg, r, edge, line)
        if main and action == "hover":
            b = s.HOVER_INSET
            self.box(x+b, y+b, w-2*b, h-2*b, None, r-b, fg, s.FOCUS_LINE)
        self.icon(key, cx, cy, d, fg)
        self.focus(x, y, w, h, r, action)

    def player(self, x, y, t, glass=False, target="", action="", seekable=True):
        s = self.p
        assert 0 <= x <= self.pic.width-s.W and 0 <= y <= self.pic.height-s.H
        self.ox, self.oy = x, y
        if glass:
            self.translucent(0, 0, s.W, s.H, s.FREE_R, s.GLASS, s.GLASS_ALPHA)
        else:
            self.shadow(0, 0, s.W, s.H, s.PLATE_R, s.SHADOW_BLUR, s.SHADOW_ALPHA)
            self.box(0, 0, s.W, s.H, s.PLATE_BG, s.PLATE_R, s.EDGE)
        self.metadata(t, action if target == "restore" else "")
        self.timeline(t, action if target == "rail" else "", seekable)
        for i, button in enumerate(("prev", "main", "next")):
            self.control(i-1, t, action if target == button else "")
        self.ox = self.oy = 0

    # Для образцов в оболочке скрыт отдельный виджет Bluetooth (shell.hide).
    # Выход на наушники внутри плеера от этой настройки не зависит.
    def tray(self, right, cy, small=False):
        a = self.wx
        side, n = (a.BAR_CELL, a.BAR_ICON) if small else (a.PANEL_CELL, a.PANEL_ICON)
        for key in ("sound", "wifi3"):
            self.icon(key, right-side//2, cy, n, "soft" if key == "sound" else None)
            right -= side + a.CELL_GAP
        w = max(side, width("RU")+14)
        self.text(right-w//2, cy, "RU", 16, "ink", "c")
        return right-w

    def column(self, weather, now):
        s, a = self.p, self.wx
        right = self.aw-s.FREE_MARGIN
        date = "воскресенье, 27 декабря 2026"
        w = max(width(now, 24), width(date, 18)) + 24
        y = s.FREE_MARGIN
        self.glass(right-w, y, w, 68)
        self.text(right-12, y+21, now, 24, "ink", "r")
        self.text(right-12, y+51, date, 18, "soft", "r")
        y += 68 + s.FREE_GAP
        self.widget("free", right-self.tile(weather)[0], y, weather)
        y += a.FREE_H + s.FREE_GAP
        w = 2*a.PAD_X + 2*(a.PANEL_CELL+a.CELL_GAP) + max(a.PANEL_CELL, width("RU")+14)
        self.glass(right-w, y, w, a.PANEL_H)
        left = self.tray(right-a.PAD_X, y+a.PANEL_H//2)
        assert left == right-w+a.PAD_X
        return right-s.W, y+a.PANEL_H+s.FREE_GAP

    def desktop_icons(self, kind):
        """Папка стола и док с одним свёрнутым окном по схемам оболочки."""
        x = self.aw-80 if kind == "bar" else 80
        y = 44 + (self.p.BAR_H if kind == "bar" else 0)
        for key, name in (("sd", "Карта Evo"), ("chip", "Диск ОС"), ("hdd", "Диск Nemo"),
                          ("folder", "Программы"), ("folder", "Музыка")):
            self.icon(key, x, y, 44)
            w = width(name)+14
            self.translucent(x-w//2, y+25, w, 23, 8, "bg", 0xA8)
            self.text(x, y+36, name, 16, "ink", "c")
            y += 107
        if kind == "panel":
            return
        free = kind == "free"
        dock = ("menu", "folder") if free else ("folder", "code", "game", "gear")
        w = len(dock)*60 + 8 + (0 if free else 52)
        x, y = (16, self.ah-84) if free else ((self.aw-w)//2, self.ah-76)
        self.translucent(x, y, w, 68, 16, "head", 0xE8)
        self.box(x, y, w, 68, None, 16, "line")
        for i, key in enumerate(dock):
            cx = x+34+i*60
            if key == "menu":
                self.box(cx-28, y+6, 56, 56, "lift", 13)
            self.icon(key, cx, y+34, 36, {"menu": "ink", "code": "blue"}.get(key))
        if not free:
            self.icon("music_app", x+w-30, y+34, 24)
            self.box(x+w-34, y+51, 8, 3, "muted", 1)

    def scene(self, kind, t, **options):
        s = self.p
        wall = {"free": "ether", "panel": "cassette", "bar": "wave"}[kind]
        theme = "light" if self.light else "dark"
        with Image.open(ROOT/"wallpapers"/f"zx_s31_{wall}_{theme}.png") as pic:
            self.pic.paste(screen565(pic, self.pic.size))
        self.desktop_icons(kind)
        weather, now = (DAY, "13:04") if self.light else (MOON, "21:04")
        if kind == "free":
            x, y = self.column(weather, now)
            assert x+s.W == self.aw-s.FREE_MARGIN and y+s.H <= self.ah-84
            self.player(x, y, t, glass=True, **options)
            return x, y
        panel = kind == "panel"
        end, top = self.strip(kind, now)
        if panel:
            # Стандартная кнопка свёрнутого окна не выделена.
            self.icon("music_app", 174, top+20, 20)
            self.text(192, top+20, "Музыка", 16, "dim")
            self.box(238, top+37, 8, 3, "muted", 1)
        wx = end - (self.wx.PANEL_W if panel else self.wx.BAR_W)
        self.widget(kind, wx, top, weather)
        right = wx-s.CELL_GAP
        left = right - (s.PANEL_W if panel else s.BAR_W)
        self.cell(kind, left, top, t, "open")
        gap = s.SCREEN_GAP
        x = min(max(gap, right-s.W), self.aw-gap-s.W)
        y = self.ah-s.PANEL_H-s.PANEL_GAP_Y-s.H if panel else s.BAR_H+s.PANEL_GAP_Y
        y = min(max(gap, y), self.ah-gap-s.H)
        assert left >= (334 if panel else 462) and x+s.W == right
        assert y >= (gap if panel else s.BAR_H) and y+s.H <= self.ah-(s.PANEL_H if panel else 76)
        self.player(x, y, t, **options)
        return left, top, x, y

    def sheet(self):
        """Сравнение в масштабе 1:1. У каждой плиты своё состояние ввода."""
        s = self.p
        rows = (
            ("Играет · фокус клавиатуры", SEA, "main", "focus"),
            ("Пауза · наведение", replace(FLAC, state="paused"), "main", "hover"),
            ("Карта Evo · длина неизвестна", AY, "next", "press"),
            ("Открывается · первая песня", replace(SEA, state="loading", art=-1, prev=False), "", ""),
            ("Ошибка · повторное открытие", replace(FLAC, state="error", artist="", route="dac"), "main", "press"),
            ("Конец очереди · последняя песня", sample("ay", state="ended", route="ay", next=False), "", ""),
            ("Длинные строки · перемотка", sample("long"), "rail", "press"),
            ("Только имя файла · возврат к окну", FILE, "restore", "focus"),
            ("Радио · без перемотки", RADIO, "", ""),
        )
        w, pad = 1280, 44
        step = s.H+68
        top = 234
        assert 4*pad+3*s.W == w
        self.pic = Image.new("RGB", (w, top+2*step+s.H+pad), self.color("bg"))
        self.pen = ImageDraw.Draw(self.pic)
        self.icon("music_app", pad+16, 36, 32)
        self.text(pad+46, 36, "Музыка", 24)
        self.text(pad+156, 37, "Свёрнутое окно", 18, s.TEXT)
        self.text(w-pad, 37, ("Светлая" if self.light else "Тёмная")+" тема    ·    1 : 1", 16, s.TEXT, "r")
        for kind, title, y in (("panel", "Панель задач", 72), ("bar", "Верхняя полоса", 140)):
            h, cell, size = (getattr(s, kind.upper()+"_"+k) for k in ("H", "CELL", "W"))
            self.text(pad, y+h//2, title, 18, s.TEXT)
            a = pad+172
            self.box(a, y, w-pad-a, h, s.PANEL_BG)
            for i, state in enumerate(STATES):
                cx = a+(2*i+1)*(w-pad-a)//(2*len(STATES))
                self.cell(kind, cx-size//2, y+(h-cell)//2, replace(SEA, state=state))
        for i, (caption, t, target, action) in enumerate(rows):
            x = pad + i%3*(s.W+pad)
            y = top + i//3*step
            self.text(x, y-26, caption, s.LABEL, s.FOCUS, limit=s.W)
            self.player(x, y, t, target=target, action=action)


def check_limits():
    """Проверка зон ввода, длинных показаний и крайних положений ручки."""
    c = Playing(90)
    s = c.p
    assert s.RESTORE_PAD+s.RESTORE_H <= s.RAIL_CY-s.HIT_H//2
    assert s.RAIL_CY+s.HIT_H//2 <= s.CONTROL_CY-s.PLAY_H//2
    assert s.PAD+s.TIME_W+s.FOCUS_OUT < s.W//2-s.SKIP_DX-s.BUTTON_W//2
    assert s.BUTTON_W//2+s.PLAY_W//2+2*s.FOCUS_OUT <= s.SKIP_DX
    assert s.CONTROL_CY+s.PLAY_H//2 == s.H-s.PAD
    assert FILE.labels(s.W-s.PAD-s.META_X, s)[0].endswith("…0042.xm")
    assert replace(RADIO, title="").labels(s.W-s.PAD-s.META_X, s) == (RADIO.station, "")
    for state in STATES:
        for route in ROUTES:
            c.player(16, 16, replace(AY, state=state, route=route))
    for total in (0, 1, 3599, 3600, 360000, 4294967):
        for elapsed in (0, total//2, total, total+1):
            c.player(16, 16, replace(FILE, length=total, elapsed=elapsed),
                     target="rail", action="hover", seekable=elapsed <= total)
    for i, action in enumerate(("hover", "press", "focus")):
        for kind in ("bar", "panel"):
            c.cell(kind, 16+i*130, 300, SEA, action)


def render():
    check_limits()
    for light in (False, True):
        suffix = "_light" if light else ""
        for percent in (100, 95, 90):
            for kind, song, options in (("free", SEA, {}),
                                        ("panel", FLAC, {}),
                                        ("bar", replace(SEA, state="paused"), dict(target="main", action="focus"))):
                c = Playing(percent, light)
                bounds = c.scene(kind, song, **options)
                if percent == 100:
                    file = OUT/f"playing_{kind}{suffix}.png"
                    c.save(file)
                    print(file.name, *bounds, flush=True)
        c = Playing(light=light)
        c.sheet()
        file = OUT/f"playing_states{suffix}.png"
        c.pic.point(icons.RGB565).save(file)
        print(file.name, *c.pic.size, flush=True)


if __name__ == "__main__":
    render()
