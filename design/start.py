"""Категории в Пуске и на диске Программы. Кадры OS31, 100 %."""
from pathlib import Path
import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
if __name__ == "__main__":
    for name in ("TMP", "TEMP", "TMPDIR"):
        os.environ.setdefault(name, "E:/zx/cache/tmp/codex_menu/tmp")

from render import Row, Canvas, OUT, width
from PIL import Image
from app_icons import NAMES, program

APPS = (("Файлы", "app_files"), ("Консоль", "app_console"),
        ("Wild Commander", "evo_tools"), ("Музыка", "app_music"))
GAMES = tuple((name, "app_games" if name=="Змейка" else "evo_games")
              for name in ("Elite", "Dizzy", "Цивилизация", "Змейка"))
DOCS = (("Тексты", "app_texts"), ("Таблицы", "app_documents"))
TOOLS = (("Архивы", "evo_tools"), ("Калькулятор", "app_tools"))
MEDIA = (("Музыка", "music", "1 204"), ("Картинки", "picture", 318),
         ("Видео", "movie", 12), ("Документы", "text", 96))
CATEGORIES = (("Игры", "game", 124), ("Музыка и видео", "music_app", 3),
              ("Картинки", "picture", 1), ("Интернет", "globe", 1),
              ("Документы", "text", 2), ("Инструменты", "gear", 9),
              ("Демо", "movie", 12), ("Остальное", "apps", 1))
EVO = (("Игры", 118), ("Демо", 12), ("Инструменты", 7), ("Музыка и видео", 2),
       ("Документы", 1), ("Картинки", 1))
EVO_COUNT = sum(n for _, n in EVO)
TOTAL = sum(n for _, _, n in CATEGORIES)
SYSTEMS = (("Приложения OS31", TOTAL-EVO_COUNT), ("Программы Evo", EVO_COUNT))
ROOT = (("По категориям", TOTAL), *SYSTEMS, ("Недавние", 8),
        ("По папкам", None), ("По расширениям", None))
TABS = ("Программы", "Открытые (2)", "Библиотека", "Настройки")
# Условные размеры и даты в примере каталога.
STRATEGIES = (
    ("Chaos", "TRD", "640 КБ", "03.04.2025"),
    ("Dune II", "SPG", "428 КБ", "15.08.2026"),
    ("Laser Squad", "SCL", "112 КБ", "22.01.2026"),
    ("Архипелаг", "TRD", "640 КБ", "07.05.2024"),
    ("Города", "SPG", "96 КБ", "23.04.2025"),
    ("Дальний берег", "SCL", "83 КБ", "16.02.2026"),
    ("Крепость", "", "184 КБ", "20.12.2026"),
    ("Осада", "TRD", "640 КБ", "09.08.2026"),
    ("Переправа", "SCL", "64 КБ", "01.07.2025"),
    ("Рубеж", "SPG", "228 КБ", "17.10.2026"),
    ("Флот", "SPG", "124 КБ", "04.11.2025"),
    ("Цивилизация", "TRD", "640 КБ", "11.12.2026"),
)
LEFT, RIGHT = 28, 668
FOOT = 602


class Start(Canvas):
    drives = (("sd", "Карта Evo"), ("music", "Медиатека"), ("picture", "Картинки"),
              ("text", "Документы"), ("play", "Программы"))

    def icon(self,name,cx,cy,n=24,tint=None):
        if name in NAMES:
            program(self,name,cx,cy,n,tint)
        else:
            super().icon(name,cx,cy,n,tint)

    def shell(self, files, lang="EN"):
        self.box(0, 0, 1280, 720, "bg")
        if files:
            for i, (ic, label) in enumerate(self.drives):
                self.icon(ic, 78, 45+106*i, 40)
                self.text(78, 80+106*i, label, align="c")
        self.box(0, 668, 1280, 52, "head")
        self.box(0, 668, 1280, 1, "line")
        self.box(6, 674, 40, 40, "lift", 9)
        self.icon("menu", 26, 694, 24, "ink")
        self.icon("app_files",78,694,24)
        self.icon("app_console",122,694,24)
        if files:
            self.box(154, 674, 176, 40, "lift", 9)
            self.icon("app_files",174,694,20)
            self.text(192, 694, "Файлы")
            self.box(232, 711, 20, 3, "accent", 1)
        self.text(1114, 694, lang, align="c")
        self.icon("wifi0", 1158, 694)
        self.text(1228, 686, "13:04", 18, "ink", "c")
        self.text(1228, 703, "24.12.2026", 14, "dim", "c")

    def heading(self, y, label, group=False, link=""):
        cy = y+17
        a = LEFT+10 if group else LEFT+12
        b = RIGHT-10 if link else RIGHT-13
        if group:
            self.icon("down", a+8, cy, 16, "dim")
            a += 24
        a += self.text(a, cy, label, 16, "soft")+12
        if link:
            self.icon("right", b-6, cy, 16, "accent")
            b -= 20
            b -= self.text(b, cy, link, 16, "accent", "r")+12
        self.box(a, cy, b-a, 1, "line")
        return y+34

    def tiles(self, y, items):
        for i, (label, ic) in enumerate(items):
            cx = LEFT+80+160*i
            if label == "Цивилизация":
                self.box(cx-76, y, 152, 78, "lift", 10)
            self.icon(ic,cx,y+27,38)
            self.text(cx, y+59, label, 16, "ink", "c", 148)
        return y+92

    def result(self, y, label, *, selected=False, location="", evo=True):
        cy = y+24
        if selected:
            self.box(LEFT, y, RIGHT-LEFT, 48, "lift", 9, "accent", 2)
        self.icon("evo_games" if evo else "app_games",8+42+14,cy,28)
        x = 8+82
        x += self.text(x, cy, label)
        r = RIGHT-14
        r -= self.text(r, cy, "Игра Evo · стратегия" if evo else "Игра · стратегия",
                       14, "dim", "r")
        if location:
            self.text(x+12, cy, location, 14, "dim", limit=r-x-24)
        return y+48

    def shelf(self, y, items):
        for i, (title, ic, count) in enumerate(items):
            cx = LEFT+80+160*i
            if title == "Игры":
                self.box(cx-76, y, 152, 96, "lift", 10)
            self.icon(ic, cx, y+25, 38)
            dx = -1 if title in ("Видео", "Интернет") else 0
            self.text(cx+dx, y+56, title, 16, "ink", "c", 148)
            self.text(cx, y+78, str(count), 14, "dim", "c")
        return y+104

    def library(self, y):
        y = self.shelf(self.heading(y, "Файлы"), MEDIA)
        y = self.heading(y, "Программы")+4
        for i, (title, count) in enumerate(SYSTEMS):
            x = LEFT+326*i
            self.box(x, y, 314, 48, "field", 9, "edge")
            self.icon("evo_set" if i else "os31_set",x+30,y+24,32)
            self.text(x+55, y+24, title)
            self.text(x+299, y+24, str(count), 16, "soft", "r")
        y = self.heading(y+64, "По категориям")
        self.shelf(self.shelf(y, CATEGORIES[:4]), CATEGORIES[4:])
        self.pointer(144, y+36, 24, 0)

    def scroll(self, y, available, content, offset=0):
        if content > available:
            x = RIGHT+8
            self.box(x, y, 4, available, "field", 2)
            grip = max(28, available*available//content)
            pos = (available-grip)*offset//(content-available)
            self.box(x, y+pos, 4, grip, "muted", 2)

    def start(self, search=False, offset=0, library=False):
        self.shell(False, "RU" if search else "EN")
        height = 548 if search else 640
        top = 662-height
        self.shadow(8, top, 680, height, 16, 48, 80 if self.light else 144)
        self.box(8, top, 680, height, "pop", 16, "edge")
        cy = top+42
        self.field(LEFT, cy, 640, "страт" if search else "",
                   "focus", search=True, placeholder=not search)
        if not search:
            self.text(LEFT+42, cy, "Начните печатать, чтобы найти", 18, "muted")
        self.box(625, cy-12, 35, 24, None, 7, "edge")
        self.text(642, cy, "RU" if search else "EN", 14, "soft", "c")
        y = top+80
        if library:
            self.library(y)
        elif search:
            y = self.heading(y, "В Пуске")
            y = self.result(y, "Цивилизация", selected=True)
            y = self.heading(y, "На дисках · ещё 3")
            for title in ("Dune II", "Laser Squad", "Chaos"):
                y = self.result(y, title, location="Nemo HDD Master / GAMES")
        else:
            # Только плитки и заголовки попадают в прокручиваемую область.
            sheet = Start(light=self.light)
            sheet.box(LEFT, 0, RIGHT-LEFT, 720, "pop")
            end = sheet.tiles(0, APPS)
            for title, items, count in (("Игры", GAMES, CATEGORIES[0][2]), ("Документы", DOCS, 2),
                                        ("Инструменты", TOOLS, 9)):
                link = f"Все · {count}" if count > len(items) else ""
                end = sheet.heading(end, title, True, link)
                end = sheet.tiles(end, items)
            available = FOOT-24-y
            assert 0 <= offset <= max(0, end-available)
            self.pic.paste(sheet.pic.crop((LEFT, offset, RIGHT, offset+available)), (LEFT, y))
            self.scroll(y, available, end, offset)
        self.box(LEFT, FOOT, 640, 1, "line")
        self.choice(536, 632, 508, TABS, 2 if library else 0)
        self.box(LEFT, 612, 508, 40, None, 10, "edge")
        self.key(RIGHT, 632, "Esc", "закрыть")
        if not (search or library):
            self.pointer(483, top+238-offset, 24, 0)
            x, y = 434, top+296-offset
            self.shadow(x, y, 224, 78, 9, 24, 72)
            self.box(x, y, 224, 78, "pop", 9, "edge")
            self.text(x+12, y+18, "Игра · стратегия", limit=200)
            self.text(x+12, y+39, "Программа Evo · дискета TRD", 14, "dim", limit=200)
            self.text(x+12, y+59, "Карта Evo / GAMES", 14, "dim", limit=200)

    def files(self, root=False, evo=False, *, split=None):
        self.shell(True)
        s = self.s
        frame = (72, 14, 1136, 640)
        self.shadow(*frame, s.FRAME_R, s.FRAME_SHADOW,
                    s.FRAME_ALPHA_LIGHT if self.light else s.FRAME_ALPHA_DARK)
        self.box(*frame, s.FRAME_BG, s.FRAME_R)
        bar = s.FRAME_BAR_LIGHT if self.light else s.FRAME_BAR_DARK
        self.box(72, 14, 1136, 30, bar, s.FRAME_R)
        self.box(72, 26, 1136, 18, bar)
        self.box(*frame, None, s.FRAME_R, s.FRAME_EDGE)
        self.icon("app_files",96,29,20)
        self.text(114, 29, "Файлы")
        self.icon("close", 1190, 30, 16, "dim")
        self.ox, self.oy = 80, 46
        self.box(0, 0, self.w, self.h, "bg")
        self.text(20, 25, "Диски", 14, "dim")
        for i, (ic, label) in enumerate(self.drives):
            cy = 69+42*i
            if ic == ("sd" if split else "play"):
                self.box(8, cy-19, 180, 38, "lift", 9)
            self.icon(ic, 30, cy, 24, "soft" if ic == "play" else None)
            self.text(52, cy, label)
        self.icon("back", 222, 25, 22, "soft")
        self.icon("up", 262, 25, 20, "soft")
        self.box(284, 7, 705, 36, "field", 9)
        path = ["Диски", "Программы"]
        if split:
            path = ["Диски", "Карта Evo", "Проекты"]
        elif evo:
            path.append("Программы Evo")
        elif not root:
            path.extend(("По категориям", "Игры", "Стратегии"))
        x = 296
        for i, label in enumerate(path):
            if i:
                self.icon("right", x+17, 25, 14, "muted")
                x += 32
            x += self.text(x, 25, label, 16, "ink" if i == len(path)-1 else "dim")
        self.box(997, 7, 115, 36, "lift", 9)
        self.text(1054, 25, "Две панели", 16, "soft", "c")

        if split:
            split(self)
        else:
            self.catalog(root,evo)
        x = 18
        for key, label in (("Enter", "открыть"), ("Backspace", "выше"),
                           ("Ctrl+C", "копировать"), ("Ctrl+F", "найти")):
            r = x+2*s.KEY_PAD+width(key, 14)+s.KEY_LABEL+width(label, 14)
            self.key(r, 577, key, label)
            x = r+22

    def catalog(self,root,evo):
        self.box(204, 50, 908, 504, "panel", 12, "line")
        programs = not (root or evo)
        name_x = 254
        self.text(name_x, 64, "Имя", 14, "soft")
        self.icon("up", name_x+39, 64, 12, "soft")
        if programs:
            self.text(686, 64, "Система", 14, "dim")
            self.text(942, 64, "Размер", 14, "dim", "r")
        self.text(1092, 64, "Изменён" if programs else "Программ", 14, "dim", "r")
        for y in (78, 524):
            self.box(208, y, 900, 1, "line")
        if programs:
            rows = STRATEGIES
        elif evo:
            rows = (("Все программы Evo", EVO_COUNT), *EVO)
        else:
            rows = ROOT
        step = 36 if programs else 30
        for i, row in enumerate(rows):
            cy = 80+step//2+step*i
            if i == 0:
                self.box(214, cy-step//2+1, 888, step-2, "accent", 6)
            fg = "deep" if not i else "ink"
            self.text(name_x, cy, row[0], 16, fg)
            if programs:
                _, fmt, size, date = row
                self.icon("evo_games" if fmt else "app_games",234,cy,22,fg if not i else None)
                self.text(686, cy, "Evo · "+fmt if fmt else "OS31", 16, fg)
                self.text(942, cy, size, 16, fg, "r")
                self.text(1092, cy, date, 16, fg, "r")
            else:
                sets = {"Приложения OS31":"os31_set", "Программы Evo":"evo_set",
                        "Все программы Evo":"evo_set"}
                if row[0] in sets:
                    self.icon(sets[row[0]],234,cy,22,fg if not i else None)
                else:
                    self.icon("folder", 234, cy, 22)
                if row[1] is not None:
                    self.text(1092, cy, str(row[1]), 16, fg, "r")
        self.text(224, 538, f"всего: {len(rows)}", 14, "dim")

    def category(self, folder=False, genres=False):
        s = self.s
        title = "Категория: папка GAMES" if folder else "Категория: Elite"
        a, y, b = self.plate(title, "folder" if folder else "evo_games",
                             378 if folder else 336, w=480)
        self.text(a+s.PLATE_HEAD_TEXT, y+68, "37 программ Evo" if folder else
                  "Программа Evo · SPG", 16, "dim")
        y += 28
        for offset, label, value in ((98, "Категория", "Игры"), (150, "Жанр", "Не указан")):
            self.text(a, y+offset, label)
            self.button(a+124, y+offset, b-a-124, value, "drop")
        if folder:
            self.box(a, y+186, 22, 22, "accent", 6)
            self.icon("tick", a+11, y+197, 18, "deep")
            self.text(a+32, y+197, "Для всех 37 программ в папке")
        self.text(a, y+(239 if folder else 197),
                  "ОС запомнит выбор сама. Файл игры не меняется." if not folder else
                  "ОС запомнит выбор сама. Файлы игр не меняются.", 16, "dim", limit=b-a)
        w = (b-a-s.BUTTON_GAP)//2
        self.button(a, self.actions[1], w, "Сохранить", "main")
        self.button(b-w, self.actions[1], w, "Отмена")
        if genres:
            labels = ("Не указан", "Аркады", "Приключения", "Стратегии", "Головоломки",
                      "Гонки", "Ролевые", "Спорт", "Платформеры", "Шутеры", "Логические",
                      "Симуляторы", "Настольные")
            field = (a+124, y+150-s.BUTTON_H//2, b-a-124, s.BUTTON_H)
            self.list(field, [Row(text, now=i==0) for i,text in enumerate(labels)], hot=3)


def check_image(path, name):
    """Проверяем границы на прямых участках уже записанного кадра RGB565."""
    with Image.open(path) as pic:
        assert pic.size == (1280, 720)

        def span(y, left, right):
            pixel = pic.load()
            assert pixel[left-1, y] != pixel[left, y], (name, left, y)
            assert pixel[right-1, y] != pixel[right, y], (name, right, y)

        def edges(l, t, r, b, bg):
            # На RGB565 исключаем слабый ореол сглаживания текста и значков.
            px = pic.load()
            visible = [x for x in range(l, r) if any(
                max(abs(a-c) for a,c in zip(px[x,y], bg)) >= 32 for y in range(t,b))]
            return visible[0], visible[-1]+1

        if name.startswith("start"):
            query = name == "start_search"
            span(500, 8, 688)
            span(156 if query else 64, 28, 668)
            span(602, 28, 668)
            span(632, 28, 536)
            assert edges(12, 612, 684, 652, pic.getpixel((16,632))) == (28,668)
            if query:
                span(252, 28, 668)
            elif name == "start_library":
                span(298, 28, 342)
                span(298, 354, 668)
                span(408, 32, 184)
                for x in (28, 354):
                    bg = pic.getpixel((x+7,302))
                    assert edges(x+6,284,x+308,321,bg) == (x+16,x+298)
                    assert edges(x+6,282,x+50,322,bg) == (x+16,x+44)
                    assert edges(x+50,282,x+230,322,bg)[0] == x+56
                for y in (136,376,480):
                    for cx in (108,268,428,588):
                        bg = pic.getpixel((cx-60,y+20))
                        for u,v in ((4,45),(45,67),(68,90)):
                            # Указатель справа от значка «Игры» не входит в замер.
                            r = cx+26 if (cx,y)==(108,376) else cx+74
                            a,b = edges(cx-74,y+u,r,y+v,bg)
                            assert abs(a+b-2*cx) <= 1, (cx,y,u,a,b)
                headers = (119,257,359)
            else:
                headers = (211,463)
                for cx in (108,268,428):
                    bg = pic.getpixel((cx-60,245))
                    assert sum(edges(cx-30,236,cx+30,274,bg)) == 2*cx
                    assert abs(sum(edges(cx-70,277,cx+70,302,bg))-2*cx) <= 2
                span(255, 352, 504)
                span(346, 434, 658)
                for cy, title, link in ((211, "Игры", "Все · 124"), (463, "Инструменты", "Все · 9")):
                    span(cy, 62+width(title)+12, 638-width(link)-12)
            for cy in ((211,293) if query else headers):
                bg = pic.getpixel((LEFT, cy))
                assert edges(LEFT,cy-12,130,cy+12,bg)[0] == 41
                if query or name == "start_library":
                    assert pic.getpixel((654,cy)) != bg == pic.getpixel((655,cy))
                else:
                    assert edges(600,cy-12,RIGHT,cy+12,bg)[1] == 655
        else:
            span(141, 284, 1192)
            span(141, 294, 1182)
            if name == "category_list":
                span(420, 548, 856)
                span(519, 850, 854)
                span(519, 556, 848)
            elif name.startswith("category"):
                y = 157 if name.endswith("_folder") else 178
                span(346, 400, 880)
                for dy in (126, 178):
                    span(y+dy, 548, 856)
                cy = 649-y
                span(cy, 424, 635)
                span(cy, 645, 856)


def render():
    assert TOTAL == 153 and EVO_COUNT == 141
    assert len(STRATEGIES) == 12 and sum(bool(r[1]) for r in STRATEGIES) == 11
    for light in (False, True):
        test = Start(light=light)
        test.scroll(102, 476, 1088)
        assert [x for x in range(668, 688) if test.pic.getpixel((x, 130)) == test.color("muted")] == list(range(676, 680))
        for name in ("start_categories", "start_search", "start_library", "files_categories",
                     "files_programs_evo",
                     "files_programs_root", "category_plate", "category_plate_folder", "category_list"):
            c = Start(light=light)
            if name.startswith("start"):
                c.start(name == "start_search", library=name == "start_library")
            else:
                c.files(name == "files_programs_root", name == "files_programs_evo")
                if name.startswith("category_"):
                    c.category(name.endswith("_folder"), name=="category_list")
            path = OUT/(name+("_light" if light else "")+".png")
            c.save(path)
            check_image(path, name)
            print(path.name)


if __name__ == "__main__":
    render()
