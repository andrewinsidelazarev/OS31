"""Передача по сети. Автономные кадры OS31, без обращения к сети."""
from dataclasses import dataclass, replace
from pathlib import Path
import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
if __name__ == "__main__":
    for key in ("TMP", "TEMP", "TMPDIR"):
        os.environ[key] = "E:/zx/cache/tmp/codex_transfer/tmp"

from render import ROOT, OUT, config, width, icons, LIB, font
from weather import Desk
from viewer import lighthouse
from PIL import Image
import numpy as np

W, PAD, GAP, ROW = 360, 16, 12, 60
END = W-PAD
STEP = ROW+25


@dataclass(frozen=True)
class Job:
    name: str
    peer: str
    speed: str
    percent: int | None
    sending: bool = False
    amount: str = ""
    state: str = "active"


REPORT = Job("Отчёт за декабрь.docx", "SMB · от 192.168.1.23", "1,6 МБ/с", 42)
BACKUP = Job("Архив проектов за декабрь 2026.zip", "FTP · на 192.168.1.23", "824 КБ/с", 68, True)
UPDATE = Job("OS31 0.3.5", "Обновление · от сервера", "2,1 МБ/с", 23)
STREAM = Job("Запись эфира.wav", "FTP · на 192.168.1.23", "936 КБ/с", None, True, "3,2 МБ")


def shorten(name, room):
    """Сохраняем обе стороны основы и расширение."""
    if width(name, 18) <= room:
        return name
    ext = Path(name).suffix
    stem = name.removesuffix(ext)
    for count in range(len(stem)-1, 0, -1):
        a = (count+1)//2
        label = stem[:a].rstrip()+"…"+stem[len(stem)-count+a:].lstrip()+ext
        if width(label, 18) <= room:
            return label
    raise ValueError(name)


class Transfer(Desk):
    def __init__(self, percent=100, light=False):
        super().__init__(percent, light)
        self.style = config(percent, "os_playing.h", "OS_PLAYING_")
        self.hidden = None

    def arrow(self, x, y, sending, mini=False):
        # Поворот штатной стрелки «Назад» вокруг центра её поля.
        n = 20 if mini else 22
        tone = "blue" if sending else "green"
        if not mini:
            self.box(x-14, y-14, 28, 28, tone, 14)
        turn = Image.Transpose.ROTATE_270 if sending else Image.Transpose.ROTATE_90
        for path, holes, *_ in LIB["back"]:
            mask = icons.coverage(tuple(path), holes, n).transpose(turn)
            self.pic.paste(self.color(tone if mini else "deep"),
                           (x-n//2, y-n//2), mask)

    def tray(self, right, cy, small=False):
        for ic in ("sound", "wifi3"):
            self.icon(ic, right-20, cy, 24, "soft" if ic == "sound" else None)
            right -= 44
        if self.hidden:
            self.arrow(right-10, cy, self.hidden.sending, True)
            right -= 24
        self.text(right-20, cy, "RU", 16, "ink", "c")
        return right-40

    def desktop_scene(self, files=False):
        suffix = "_light" if self.light else ""
        if files:
            # Статичный слой рабочего стола и окна из макета «Пуска».
            with Image.open(OUT/f"files_programs_root{suffix}.png") as pic:
                self.pic.paste(pic)
        else:
            theme = "light" if self.light else "dark"
            with Image.open(ROOT/"wallpapers"/f"zx_s31_ether_{theme}.png") as pic:
                self.pic.paste(pic.resize(self.pic.size, Image.Resampling.LANCZOS))
            for i, (ic, label) in enumerate((("sd", "Карта Evo"), ("chip", "Диск ОС"),
                                             ("hdd", "Диск Nemo"), ("folder", "Программы"),
                                             ("folder", "Музыка"))):
                cy = 44+107*i
                self.icon(ic, 80, cy, 44)
                w = width(label)+14
                self.translucent(80-w//2, cy+25, w, 23, 8, "bg", 168)
                self.text(80, cy+36, label, 16, "ink", "c")
        _, top = self.strip("panel", "13:04")
        if files:
            self.box(154, top, 176, 40, "lift", 9)
            self.icon("folder", 174, top+20, 20)
            self.text(192, top+20, "Файлы")
            self.box(232, top+37, 20, 3, "accent", 1)

    def full(self):
        if self.light:
            with Image.open(ROOT/"wallpapers/zx_s31_wave_light.png") as pic:
                self.pic.paste(pic)
        else:
            self.pic.paste(lighthouse().resize(self.pic.size, Image.Resampling.LANCZOS))

    def progress(self, x, y, job, color):
        w = END-PAD
        if self.light:
            self.box(x, y, w, 4, 0xFFBDCBE0, 2, 0xFF9CAEC6)
        else:
            self.box(x, y, w, 4, "edge", 2)
        if job.percent is None:
            start, length = 116, 88
        else:
            start, length = 0, round(w*job.percent/100)
        if length:
            self.box(x+start, y, length, 4, color, 2)

    def bearing(self, letter, last=False):
        """Поле крайней буквы при текущем контрасте в RGB565."""
        mask = font(18).getmask(letter)
        glyph = Image.new("RGB", mask.size, self.color("pop"))
        glyph.paste(self.color("ink"), (0,0), Image.frombytes("L",mask.size,bytes(mask)))
        bg = Image.new("RGB",(1,1),self.color("pop")).point(icons.RGB565).getpixel((0,0))
        xx = np.where(abs(np.asarray(glyph.point(icons.RGB565),int)-bg).max(2)>=32)[1]
        if not len(xx):
            return 0
        return int(width(letter,18)-1-xx.max() if last else xx.min())

    def row(self, x, y, job, hover=False):
        cx, cy = x+PAD+14, y+20
        tx, right = x+PAD+28+12, x+END
        tone = "blue" if job.sending else "green"
        status = job.amount if job.percent is None else f"{job.percent} %"
        info = job.speed
        if job.state == "done":
            tone, status, info = "green", "готово", ""
            # Видимый контур галочки 28 × 21. Полточки вниз при растеризации.
            for path, holes, *_ in LIB["tick"]:
                mask = icons.coverage(tuple(path), holes, 36)
                shifted = Image.new("L", mask.size)
                shifted.paste(mask, (0,1))
                self.pic.paste(self.color(tone), (cx-18,cy-18), Image.blend(mask,shifted,.5))
        elif job.state == "failed":
            tone, info = "red", "связь прервана"
            self.icon("warning", cx, cy, 28, tone)
        else:
            self.arrow(cx, cy, job.sending)

        # Для обеих колонок берём базовые линии левой, включая режим наведения.
        room = right-tx-12-(24 if hover else width(status,18))
        title = shorten(job.name, room)
        title_y = y-font(18).getbbox(title, anchor="ls")[1]-6
        peer_y = y+36-font(14).getbbox(job.peer, anchor="ls")[3]
        if hover:
            self.box(right-24, title_y-12, 24, 24, "lift", 6, "edge")
            self.icon("close", right-12, title_y, 18, "ink")
        else:
            self.text(right+self.bearing(status[-1], True), title_y, status, 18,
                      tone if job.state == "done" else "ink", "r")
        self.text(tx-self.bearing(title[0]), title_y, title, 18, "ink", limit=room)
        if info:
            right -= self.text(right, peer_y, info, 14, "dim", "r")+10
        self.text(tx, peer_y, job.peer, 14, "dim", limit=right-tx)
        self.progress(x+PAD, y+ROW-4, job, tone)

    def plate(self, jobs, extra=0, full=False, hover=False, origin=None):
        assert 1 <= len(jobs) <= 3 and (not extra or len(jobs) == 3)
        h = 2*PAD+ROW+(len(jobs)-1)*STEP+(34 if extra else 0)
        bottom = self.ah if full else self.ah-self.s.TASK_H
        x, y = origin or (self.aw-GAP-W, bottom-GAP-h)
        s = self.style
        panel = self.pic.crop((0,bottom,self.aw,self.ah)) if not full else None
        self.shadow(x, y, W, h, s.PLATE_R, s.SHADOW_BLUR, s.SHADOW_ALPHA)
        if panel:
            self.pic.paste(panel, (0,bottom))
        self.box(x, y, W, h, s.PLATE_BG, s.PLATE_R, s.EDGE)
        for i, job in enumerate(jobs):
            top = y+PAD+i*STEP
            if i:
                self.box(x+PAD, top-13, END-PAD, 1, "line")
            self.row(x, top, job, hover)
        if extra:
            self.text(x+PAD, top+ROW+27, f"и ещё {extra}", 14, "dim")
        return x, y, h


    def states(self):
        self.box(0, 0, self.aw, self.ah, "bg")
        items = (("Приём", REPORT), ("Под указателем", REPORT),
                 ("Завершено", replace(REPORT, percent=100, state="done")),
                 ("Связь прервана", replace(BACKUP, state="failed")),
                 ("Размер неизвестен", STREAM), ("Скрыто на панели задач", None))
        for i, (caption, job) in enumerate(items):
            x, y = 56+628*(i%2), (54, 310, 526)[i//2]
            c = Transfer(light=self.light)
            c.box(0, 0, c.aw, c.ah, "bg")
            if job:
                c.plate([job], full=True, hover=i==1, origin=(40,40))
                check_row(c.pic.point(icons.RGB565), 40, 56, hover=i==1)
                if i == 1:
                    c.pointer(388, 64, 24, 0)
                    tip = "Скрыть. Передача продолжится"
                    w = width(tip,14)+24
                    c.shadow(396-w,134,w,32,8,20,80)
                    c.box(396-w,134,w,32,"pop",8,"edge")
                    c.text(396-w//2,150,tip,14,"ink","c")
                crop = c.pic.crop((16,16,424,186 if i==1 else 164))
                self.pic.paste(crop.resize((612, crop.height*3//2), Image.Resampling.LANCZOS),
                               (x-36,y-36))
            else:
                c.hidden = BACKUP
                c.strip("panel", "13:04")
                crop = c.pic.crop((920,668,1280,720))
                self.pic.paste(crop.resize((540,78),Image.Resampling.LANCZOS), (x,y+30))
            self.text(x, y-26, caption, 18, "soft")


def check_row(pic, x, y, hover=False):
    """Проверка видимых границ до увеличения деталей и после записи экранов."""
    rgb = np.asarray(pic.crop((x,y,x+W,y+ROW)), int)
    visible = abs(rgb-rgb[24,7]).max(2) >= 32

    def bounds(l,t,r,b):
        yy,xx = np.where(visible[t:b,l:r])
        return (l+xx.min(),t+yy.min(),l+xx.max()+1,t+yy.max()+1)

    l,t,r,b = bounds(4,0,50,48)
    assert (l,r,t+b) == (16,44,40), (l,t,r,b)
    l,t,r,b = bounds(50,0,226,48)
    assert (l,t,b) == (56,0,40), (l,t,r,b)
    assert bounds(4,55,355,60) == (16,56,344,60)
    if not hover:
        assert bounds(280,0,355,23)[2] == 344
    else:
        assert bounds(310,0,354,22)[::2] == (320,344)
        assert not visible[19:30,320:344].any()


def render():
    assert len({width(str(n),18) for n in range(10)}) == 1
    for light in (False, True):
        for kind in ("one","three","full","states","90"):
            c = Transfer(90 if kind == "90" else 100, light)
            if kind == "states":
                c.states()
            else:
                panel = None
                if kind == "full":
                    c.full()
                    c.plate([STREAM], full=True)
                else:
                    c.desktop_scene(kind=="three")
                    panel = c.pic.crop((0,c.ah-52,c.aw,c.ah))
                    if kind=="three":
                        c.plate([REPORT,BACKUP,UPDATE],extra=2)
                    else:
                        c.plate([REPORT])
            path = OUT/("transfer_"+kind+("_light" if light else "")+".png")
            c.save(path)
            with Image.open(path) as pic:
                assert pic.size == (1280,720)
                if kind != "states":
                    x,y = {"one":(908,564), "three":(908,360), "full":(908,616),
                           "90":(844,528)}[kind]
                    for i in range(3 if kind=="three" else 1):
                        check_row(pic, x, y+PAD+i*STEP)
                    if panel is not None:
                        assert panel == c.pic.crop((0,c.ah-52,c.aw,c.ah))
            print(path.name)


if __name__ == "__main__":
    render()
