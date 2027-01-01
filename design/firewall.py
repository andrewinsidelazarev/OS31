"""Права на сеть. Пять статических кадров, без сетевых обращений."""
import os
import sys

sys.dont_write_bytecode = True
for key in ("TMP", "TEMP", "TMPDIR"):
    os.environ[key] = "E:/zx/cache/tmp/codex_firewall/tmp"

import numpy as np
from PIL import Image
from render import Canvas, OUT, Row, icons, width
from transfer import Transfer, REPORT, W, GAP, PAD

ACCESS = ("Интернет и домашняя сеть", "Только домашняя сеть", "Без сети")
GROUPS = ("Игры", "Музыка и видео", "Картинки", "Интернет", "Документы",
          "Инструменты", "Демо", "Остальное", "Новая группа…")
APPS = (("headphones", "Радио", "Сейчас: radio.example.org", 0),
        ("folder", "Файлы", "Сейчас: 192.168.1.23 и ещё 2", 1),
        ("text", "Тексты", "Сейчас не в сети", 2))
SERVICES = (("partly", "Погода", "Сейчас не в сети", 0),
            ("clock", "Время из интернета", "Сейчас не в сети", 0),
            ("update", "Обновления", "Сейчас не в сети", 0),
            ("share", "Общие папки: SMB", "Подключён: 192.168.1.5", None),
            ("code", "Консоль по сети", "Нет подключений", None))


def middle(prefix, address, room):
    for n in range(len(address), -1, -1):
        part = address if n == len(address) else address[:(n+1)//2]+"…"+address[len(address)-n//2:]
        if width(prefix+part, 14) <= room:
            return prefix+part
    raise ValueError(prefix)


def bounds(pic, rect, bg):
    """Границы контрастных точек после вывода в RGB565, справа и снизу открытые."""
    x,y,r,b = rect
    pixels = np.asarray(pic.crop(rect), int)
    yy,xx = np.where(abs(pixels-bg).max(2) >= 32)
    return int(x+xx.min()), int(y+yy.min()), int(x+xx.max()+1), int(y+yy.max()+1)


def aligned_icon(c, name, left, cy, n, lines):
    # Убираем собственные пустые края контура, не растягивая атлас.
    x,y = left+c.ox, cy+c.oy
    rect = (x,y-n//2,x+n,y+n//2)
    back = c.pic.crop(rect)
    c.icon(name, left+n//2, cy, n)
    rgb = c.pic.point(icons.RGB565)
    color = rgb.getpixel((x-1,y))
    l,t,r,b = bounds(rgb, rect, color)
    _,a,_,d = bounds(rgb, lines, color)
    c.pic.paste(back, rect)
    c.icon(name, left+n//2+x-l, cy+round((a+d-t-b)/2), n)


class Shell(Transfer):
    def ask_network(self, rights=("Читать файлы",)):
        self.desktop_scene()
        self.translucent(0,0,self.aw,self.ah,0,"shadow",102)
        chips = []
        u = v = 0
        for label in GROUPS:
            w = width(label)+28
            if u+w > 592:
                u,v = 0,v+42
            chips.append((u,v,w,label))
            u += w+8
        h = 72+(38+26*len(rights) if rights else 0)+78+44+30+v+34+10+66
        x,y = (self.aw-640)//2,(self.ah-h)//2
        self._popup(x,y,640,h,16)
        a,b = x+24,x+616
        self.text(a+44,y+38,"«Радио» запускается в первый раз",18)
        aligned_icon(self,"headphones",a,y+38,28,(a+44,y+20,b,y+56))
        top = y+72
        if rights:
            self.text(a,top+13,"Просит разрешить:",16,"soft")
            top += 30
            for right in rights:
                self.text(a+16,top+13,"•  "+right)
                top += 26
            top += 8
        self.text(a,top+13,"Доступ к сети:",16,"dim")
        self.choice(b,top+50,592,ACCESS,0,size=14)
        top += 78
        self.box(a,top+7,22,22,"accent",6)
        self.icon("tick",a+11,top+18,16,"deep")
        self.text(a+34,top+18,"Добавить в программы")
        self.text(a,top+57,"В какую группу:",16,"dim")
        for u,v,w,label in chips:
            on = label == GROUPS[1]
            self.box(a+u,top+74+v,w,34,"accent" if on else "lift",9)
            fg = "deep" if on else "accent" if label == GROUPS[-1] else "ink"
            self.text(a+u+w//2,top+91+v,label,16,fg,"c")
        for label in ("Отмена","Запустить"):
            w = max(70,width(label))+36
            self.button(b-w,y+h-39,w,label,"main" if label=="Запустить" else "normal")
            b -= w+12
        return x,top-28,640

    def note(self, full=False):
        if full:
            self.full()
            _,bottom,_ = self.plate([REPORT],full=True)
            desc = middle("Сеть закрыта · ","192.168.1.5",256)
        else:
            self.desktop_scene()
            bottom = self.ah-self.s.TASK_H
            desc = middle("Интернет закрыт · ","radio.example.org",256)
        h = 120
        x,y = self.aw-GAP-W,bottom-GAP-h
        a,b = x+PAD,x+W-PAD
        panel = self.pic.crop((0,bottom,self.aw,self.ah))
        self.shadow(x,y,W,h,16,60,144)
        self.pic.paste(panel,(0,bottom))
        self.box(x,y,W,h,"pop",16,"edge")
        self.text(a+40,y+28,"Радио",18)
        self.text(a+40,y+50,desc,14,"dim")
        aligned_icon(self,"headphones",a,y+39,28,(a+40,y+16,b-32,y+62))
        self.box(b-24,y+16,24,24,"lift",6,"edge")
        self.icon("close",b-12,y+28,18,"ink")
        self.box(b-128,y+70,128,34,"accent",9)
        self.text(b-64,y+87,"Разрешить",16,"deep","c")
        if not full:
            self.pointer(b-5,y+38,24,0)
            self.shadow(b-82,y-40,82,32,9,24,72)
            self.box(b-82,y-40,82,32,"pop",9,"edge")
            self.text(b-41,y-24,"Скрыть",14,"ink","c")
        return x,y,W


class Settings(Canvas):
    def access(self, opened=False):
        self.window(6)
        self.section("Доступ программ")
        for line in ("Кому можно в интернет и в домашнюю сеть.",
                     "Подключиться к плате снаружи можно только из домашней сети."):
            self.text(self.left+4,self.y+8,line,16,"dim")
            self.y += 20
        self.y += 4
        w = max(map(width,ACCESS))+70
        x = self.b-w
        fields = []
        for rows in (APPS,SERVICES[:4]):
            if rows is not APPS:
                self.section("Службы OS31")
            for cy,(ic,name,note,sel) in zip(self.card(*([56]*len(rows))),rows):
                tx = self.a+38
                self.text(tx,cy-11,name,18)
                self.text(tx,cy+11,note,16,"dim",limit=x-tx-16)
                aligned_icon(self,ic,self.a,cy,24,(tx+self.ox,cy+self.oy-24,
                             x+self.ox-16,cy+self.oy+24))
                if sel is None:
                    self.text(self.b,cy,"только домашняя сеть",16,"dim","r")
                    continue
                fields.append((x,cy-17,w,34))
                active = opened and len(fields)==1
                self.box(x,cy-17,w,34,"lift",9,"accent" if active else None)
                self.text(x+16,cy,ACCESS[sel],16,"dim" if sel==2 else "ink")
                self.icon("down",self.b-19,cy,18,"ink")
        self.scroll(self.w-self.s.SCROLL_RIGHT,60,524,524,524+600+56,600)
        if opened:
            rect = self.list(fields[0],[Row(label,now=i==0) for i,label in enumerate(ACCESS)],hot=1)
            assert rect == (x,fields[0][1]+38,w,130)
        return fields


def check(path,data):
    with Image.open(path) as pic:
        assert pic.size == (1280,720)
        def pair(x,y,n,tx,right):
            bg = pic.getpixel((x-3,y))
            l,t,r,b = bounds(pic,(x-2,y-18,x+n+2,y+18),bg)
            _,a,_,d = bounds(pic,(tx,y-23,right,y+23),bg)
            assert l==x and abs(t+b-a-d)<=1, (path,x,l,(t+b-a-d)/2)
        def span(left,right,y,pad):
            base = pic.getpixel((left+2,y))
            actual = [i for i in range(left+2,right-2) if pic.getpixel((i,y))!=base]
            assert (actual[0],actual[-1]+1)==(left+pad,right-pad), (path,actual[0],actual[-1])
        if "ask" in path.name:
            x,y,w = data
            span(x,x+w,y,24)
            pair(344,178,28,388,900)
        elif "note" in path.name:
            x,y,w = data
            pair(x+16,y+39,28,x+56,x+w-48)
            assert bounds(pic,(1100,y+68,1260,y+108),pic.getpixel((1110,y+80)))[2]==1252
            assert y+120+12 == (616 if "full" in path.name else 668)
        else:
            for i,(x,y,w,h) in enumerate(data):
                if "list" in path.name and i in (1,2):
                    continue
                cy = y+46+17
                pair(370,cy,24,408,860)
                bg = pic.getpixel((880,cy))
                cols = [j for j in range(880,1168) if pic.getpixel((j,cy))!=bg]
                assert (cols[0],cols[-1]+1)==(888,1160), (path,cols[0],cols[-1])
            pair(370,602,24,408,860)
            if "list" in path.name:
                span(888,1160,307,8)


def render():
    for light in (False,True):
        for name in ("ask","note","note_full","settings","settings_list"):
            if name.startswith("settings"):
                c = Settings(light=light)
                data = c.access(name.endswith("list"))
            else:
                c = Shell(light=light)
                data = c.ask_network() if name=="ask" else c.note(name.endswith("full"))
            path = OUT/("firewall_"+name+("_light" if light else "")+".png")
            c.save(path)
            check(path,data)
            print(path.name)


if __name__ == "__main__":
    render()
