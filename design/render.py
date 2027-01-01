"""Настройки. Эталонные кадры для SCREEN_OPEN, из заголовка и таблиц C."""
from pathlib import Path
from dataclasses import dataclass
import math
import re
import sys
import runpy
from types import SimpleNamespace
from functools import lru_cache

ROOT = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0,str(ROOT))
import icons
from PIL import Image, ImageDraw, ImageFont
import numpy as np

OUT = ROOT / "previews"
EXTRA = OUT / "details"
LIB = icons.load()
ATLAS = runpy.run_path(str(ROOT.parent/"os/tools/fonts.py"))
GLYPHS = set(ATLAS["CHARS"])
TABS = [
    ("desktop","Рабочий стол"), ("monitor","Экран"), ("sound","Звук"),
    ("keyboard","Язык и клавиатура"), ("mouse","Мышь"), ("bluetooth","Bluetooth"),
    ("wifi3","Сеть"), ("clock","Дата и время"), ("sd","Диски"),
    ("apps","Приложения"), ("shield","Защита"), ("update","Обновление"), ("info","О системе")]


def config(percent, file="os_settings.h", prefix="OS_SET_"):
    """Файл C служит исходной таблицей размеров, а не копией значений из Python."""
    header = (ROOT/"export"/file).read_text(encoding="utf-8")
    fields = {}
    for key,value in re.findall(rf"^#define {prefix}(\w+) (\S+)$",header,re.M):
        if value.startswith("cmd_argb_"):
            value = value.removeprefix("cmd_argb_")
            assert value in icons.COLORS
        else:
            value = int(value,0)
        key,_,suffix = re.fullmatch(r"(.*?)(_(100|95|90))?",key).groups()
        if not suffix or int(suffix)==percent:
            assert key not in fields
            fields[key] = value
    return SimpleNamespace(**fields)


@lru_cache(None)
def font(size):
    assert size in (14,16,18,24)
    return ImageFont.truetype(str(icons.FONT),size)


@lru_cache(None)
def glyph(c,n):
    # Ровно тот же шрифт, ширина пера 1/256 точки и базовая линия,
    # что в tools/fonts.py. Межбуквенный кернинг атлас не применяет.
    assert c in GLYPHS, c
    ft = font(n)
    return round(ft.getlength(c)*256), ft.getmetrics()[0]


@lru_cache(None)
def width(text,n=16):
    return (sum(glyph(c,n)[0] for c in text)+128)//256


@lru_cache(None)
def rounded(w,h,r,line):
    # Полоса сглаживания занимает одну точку. Внутренность рамки прозрачна.
    y,x = np.ogrid[:h,:w]
    u,v = abs(x+.5-w/2)-w/2+r,abs(y+.5-h/2)-h/2+r
    dist = np.hypot(u.clip(0),v.clip(0))+np.minimum(np.maximum(u,v),0)-r
    coverage = (.5-dist).clip(0,1)
    if line:
        coverage -= (.5-dist-line).clip(0,1)
    return Image.fromarray(np.rint(coverage*255).astype("uint8"))


@dataclass(frozen=True)
class Row:
    text: str
    icon: str = ""
    keys: str = ""
    note: str = ""
    now: bool = False
    apart: bool = False
    danger: bool = False
    head: bool = False

    @property
    def key_width(self):
        return width(self.keys,14)+24 if self.keys else 0


class Canvas:
    """Рисуем от угла клиента с целыми координатами, как в screen.h."""
    def __init__(self,percent=100,light=False):
        self.s = s = config(percent)
        self.light = light
        self.w,self.h = s.W,s.H
        self.aw,self.ah = 1280-2*s.HDMI_X,720-2*s.HDMI_Y
        self.pic = Image.new("RGB",(self.aw,self.ah),self.color(s.CANVAS))
        self.ox = self.oy = 0
        self.left = s.NAV_W+s.PAGE_PAD
        self.right = s.W-s.PAGE_PAD
        self.a,self.b = self.left+s.GROUP_PAD,self.right-s.GROUP_PAD
        self.pen = ImageDraw.Draw(self.pic)
        self.extent = 0
        assert len(TABS)==s.NAV_COUNT and self.aw-s.W == 160 and self.ah-s.H == 120
        assert self.ah-s.TASK_H-(s.WIN_Y+s.H+s.FRAME)==s.WIN_Y-s.FRAME_TOP

    def color(self,key):
        return icons.rgb(key,self.light)

    def save(self,file):
        s = self.s
        result = Image.new("RGB",(1280,720))
        result.paste(self.pic.point(icons.RGB565),(s.HDMI_X,s.HDMI_Y))
        result.save(file)

    def box(self,x,y,w,h,body,r=0,edge=None,line=1):
        assert min(w,h)>0
        x,y = x+self.ox,y+self.oy
        if body:
            if r:
                self.pic.paste(self.color(body),(x,y),rounded(w,h,r,0))
            else:
                self.pic.paste(self.color(body),(x,y,x+w,y+h))
        if edge:
            self.pic.paste(self.color(edge),(x,y),rounded(w,h,r,line))

    def text(self,x,cy,text,n=16,col="ink",align="l",limit=None):
        w = width(text,n)
        if limit is not None:
            assert w <= limit, (text,n,w,limit)
        x += self.ox-{"l":0,"r":w,"c":w//2}[align]
        y = cy+self.oy-getattr(self.s,f"LINE_{n}")//2
        assert x>=0 and x+w<=self.pic.width, (text,x,w)
        dx = 0
        for char in text:
            step,ascent = glyph(char,n)
            self.pen.text((x+(dx+128)//256,y+ascent),char,self.color(col),font=font(n),anchor="ls")
            dx += step
        return w


    def icon(self,name,cx,cy,n=24,tint=None):
        icons.icon(self.pic,LIB,name,cx+self.ox,cy+self.oy,n,self.light,tint)

    def pointer(self,cx,cy,n,style):
        s = self.s
        colors = ((s.POINTER_WHITE,s.POINTER_BLACK),(s.POINTER_BLACK,s.POINTER_WHITE),
                  (s.POINTER_COLOR,s.POINTER_OUTLINE))[style]
        for (nums,holes,*_),col in zip(LIB["pointer"],colors):
            mask = icons.coverage(tuple(nums),holes,n)
            self.pic.paste(self.color(col),(cx+self.ox-n//2,cy+self.oy-n//2),mask)

    def shadow(self,x,y,w,h,r,blur,alpha):
        # SHAPE с мягкой кромкой. Расстояние считается до самой фигуры.
        # Ни чтения соседних точек фона, ни свёртки изображения здесь нет.
        s = self.s
        y += s.SHADOW_DY
        margin = blur//2
        yy,xx = np.ogrid[-margin:h+margin,-margin:w+margin]
        u,v = abs(xx+.5-w/2)-w/2+r,abs(yy+.5-h/2)-h/2+r
        dist = np.hypot(u.clip(0),v.clip(0))+np.minimum(np.maximum(u,v),0)-r
        step = np.rint(128-dist*256/blur).clip(0,256).astype(int)
        norm = math.erf(2.5/math.sqrt(2))
        lut = np.array([round(alpha*(.5+.5*math.erf((i-128)/51.2/math.sqrt(2))/norm))
                        for i in range(257)],np.uint8)
        self.pic.paste(self.color(s.SHADOW),(self.ox+x-margin,self.oy+y-margin),Image.fromarray(lut[step]))

    def focus(self,x,y,w,h,r,state,out=None):
        s = self.s
        if state=="focus":
            b = s.FOCUS_OUT if out is None else out
            self.box(x-b,y-b,w+2*b,h+2*b,None,r+b,s.FOCUS,s.FOCUS_LINE)

    # Общие поверхности оболочки. Координаты вызова относительно клиента,
    # ограничения — по рабочему экрану, как в shell/src/popup.rs.
    def _popup(self,x,y,w,h,r):
        self.shadow(x,y,w,h,r,60,144)
        self.box(x,y,w,h,"pop",r,"edge")

    def _short(self,x,cy,room,label,n,color):
        if width(label,n)>room:
            while label and width(label+"…",n)>room:
                label = label[:-1]
            label += "…"
        self.text(x,cy,label,n,color,limit=room)

    def _item(self,x,y,w,h,row,hot,with_icons):
        cy = y+h//2
        if hot:
            self.box(x,y,w,h,"accent",9)
        ink = "deep" if hot else "red" if row.danger else "ink"
        dim = "deep" if hot else "dim"
        if row.icon:
            self.icon(row.icon,x+22,cy,20,ink if hot or row.danger else None)
        right = x+w-12
        if row.now:
            self.icon("tick",right-9,cy,18,"deep" if hot else "accent")
            right -= 28
        if row.keys:
            right -= self.text(right,cy,row.keys,14,dim,"r")+12
        left = x+(44 if with_icons else 14)
        self._short(left,cy-10 if row.note else cy,right-left,row.text,16,ink)
        if row.note:
            self._short(left,cy+9,right-left,row.note,14,dim)

    def menu(self,point,title,icon,rows,hot=None):
        """Меню открытого окна. Служебные команды добавляет оболочка."""
        rows = [*rows, Row("Свернуть","minimize","Win+↓",apart=bool(rows)),
                Row("Закрыть","close","Alt+F4",danger=True),
                Row("Пуск","menu","Win",apart=True)]
        w = max(width(r.text,18 if r.head else 16)+80+r.key_width for r in rows)
        w = min(460,max(250,w))
        frame = 76+13*sum(r.apart for r in rows)
        pitch = max(28,min(39,(self.ah-16-frame)//len(rows)))
        h = frame+pitch*len(rows)
        x = max(8,min(point[0]+self.ox,self.aw-w-8))-self.ox
        y = max(8,min(point[1]+self.oy,self.ah-h-8))-self.oy
        self._popup(x,y,w,h,16)
        if icon:
            self.icon(icon,x+32,y+30,24)
        self._short(x+56,y+30,w-72,title,18,"ink")
        self.box(x+16,y+59,w-32,1,"line")
        top = y+66
        for i,row in enumerate(rows):
            if row.apart:
                self.box(x+16,top+6,w-32,1,"line")
                top += 13
            if row.head:
                cy = top+(pitch-3)//2
                if row.icon:
                    self.icon(row.icon,x+32,cy,24)
                self._short(x+56,cy,w-72,row.text,18,"ink")
            else:
                self._item(x+10,top,w-20,pitch-3,row,i==hot,True)
            top += pitch
        return x,y,w,h

    def list(self,field,rows,title="",hot=None,first=None):
        """Список под полем. hot и first — номера в полном наборе строк."""
        assert rows
        fx,fy,fw,fh = field
        head = 40 if title else 0
        frame = 16+head
        steps = [(50 if r.note else 38)+(9 if r.apart else 0) for r in rows]
        above,below = fy+self.oy-12,self.ah-12-(fy+self.oy+fh)
        under = frame+sum(steps)<=below or below>=above
        room = below if under else above

        def place(start):
            h = frame
            end = start
            while end<len(rows) and h+steps[end]<=room:
                h += steps[end]
                end += 1
            return h,end

        last = next(i for i in range(len(rows)) if place(i)[1]==len(rows))
        if first is None:
            aim = hot if hot is not None else next((i for i,r in enumerate(rows) if r.now),0)
            first = next(i for i in range(aim+1) if aim<place(i)[1])
        first = max(0,min(first,last))
        h,end = place(first)
        scroll = end-first<len(rows)
        with_icons = any(r.icon for r in rows)
        need = max(max(width(r.text),width(r.note,14))+r.key_width+
                   (44 if with_icons else 14)+(40 if r.now else 12)+16 for r in rows)
        w = min(460,max(fw,need))
        x = max(8,min(fx+self.ox,self.aw-w-8))-self.ox
        y = fy+fh+4 if under else fy-4-h
        self._popup(x,y,w,h,12)
        if title:
            self._short(x+22,y+26,w-44,title,18,"ink")
        top = y+8+head
        across = w-16
        for i in range(first,end):
            row = rows[i]
            if row.apart:
                self.box(x+16,top+4,w-32,1,"line")
                top += 9
            step = 50 if row.note else 38
            if row.head:
                self._short(x+22,top+step//2-1,across-28,row.text,14,"dim")
            else:
                self._item(x+8,top,across,step-2,row,i==hot,with_icons)
            top += step
        if scroll:
            track = h-frame
            grip = max(24,track*(end-first)//len(rows))
            pos = (track-grip)*first//max(1,last)
            self.box(x+w-6,y+8+head,4,track,"field",2)
            self.box(x+w-6,y+8+head+pos,4,grip,"muted",2)
        return x,y,w,h

    def field(self,x,cy,w,value,state="",search=False,clear=False,small=False,placeholder=False):
        s = self.s
        h = s.SEARCH_H if small else s.FIELD_H
        y = cy-h//2
        edge = s.FOCUS if state in ("focus","press") else s.FIELD_HOVER_EDGE if state=="hover" else s.FIELD_EDGE
        self.box(x,y,w,h,s.FIELD_BG,s.FIELD_R,edge,2 if state=="focus" else 1)
        if search:
            self.icon("search",x+s.SEARCH_CX,cy,s.SEARCH_ICON,s.PLACEHOLDER)
        tx = x+(s.SEARCH_TEXT if search else s.FIELD_PAD)
        if clear:
            self.icon("close",x+w-s.SEARCH_CX,cy,18,s.NOTE_FG)
        room = x+w-tx-(s.SEARCH_TEXT if clear else s.FIELD_PAD)
        size = 16 if small else 18
        tone = s.PLACEHOLDER if placeholder else s.FIELD_FG
        if state=="press" and not placeholder:
            self.box(tx-2,cy-11,width(value,size)+4,22,s.FIELD_SELECT,2)
            tone = s.FIELD_SELECT_FG
        self.text(tx,cy,value,size,tone,limit=room)
        if state=="focus":
            self.box(tx+(0 if placeholder else width(value,size)+2),cy-s.CARET_H//2,s.CARET_W,s.CARET_H,s.CARET)

    def tab(self,x,cy,w,i,on=False,state=""):
        s = self.s
        ic,caption = TABS[i]
        tone = getattr(s,"TAB_"+ic.upper())
        h = s.TAB_H
        y = cy-h//2
        if state=="hover":
            self.box(x,y,w,h,s.TAB_HOVER,s.TAB_R)
        if on or state=="press":
            self.box(x,y,w,h,s.TAB_ON,s.TAB_R)
            tone = s.TAB_ON_FG
        self.icon(ic,x+s.TAB_ICON_CX,cy,s.TAB_ICON,tone)
        self.text(x+s.TAB_TEXT,cy,caption,s.FONT_ROW,
                  s.TAB_ON_FG if on or state=="press" else s.TAB_FG,limit=w-s.TAB_TEXT-6)
        self.focus(x,y,w,h,s.TAB_R,state,s.TAB_FOCUS_OUT)

    def key(self,r,cy,label,explain):
        s = self.s
        x = r-self.text(r,cy,explain,14,s.NOTE_FG,"r")-s.KEY_LABEL
        w = width(label,14)+2*s.KEY_PAD
        self.box(x-w,cy-s.KEY_H//2,w,s.KEY_H,s.KEY_BG,s.KEY_R,s.KEY_EDGE)
        self.text(x-w//2,cy,label,14,s.KEY_FG,"c")
        return x-w-s.KEY_GAP

    def button(self,x,cy,w,label,kind="normal",state="",*,content_dx=0):
        s = self.s
        small = kind in ("step","remove","add")
        h,r = (s.SMALL_H,s.SMALL_R) if small else (s.BUTTON_H,s.BUTTON_R)
        y = cy-h//2
        bg,fg = (s.SMALL_BG,s.SMALL_FG) if small else (s.BUTTON_BG,s.BUTTON_FG)
        edge = None
        if kind=="main":
            bg,fg = s.MAIN_BG,s.MAIN_FG
        elif kind=="danger":
            bg,fg = s.DANGER_BG,s.DANGER_FG
        elif kind=="remove":
            fg = s.REMOVE_FG
        elif kind=="add":
            bg,fg = s.ADD_BG,s.ADD_FG
        if state=="hover" and kind not in ("main","danger"):
            bg,edge = s.BUTTON_HOVER,s.BUTTON_HOVER_EDGE
        elif state=="press":
            if kind in ("danger","main"):
                bg,fg,edge = s.FIELD_BG,bg,bg
            elif kind=="remove":
                bg,fg = s.DANGER_BG,s.DANGER_FG
            else:
                bg,fg = s.PRESS,s.PRESS_FG
        elif state=="off":
            bg,fg = s.FIELD_BG,s.DISABLED
        self.box(x,y,w,h,bg,r,edge,s.HOVER_LINE if state=="press" else 1)
        if state=="hover" and kind in ("main","danger"):
            t = s.HOVER_INSET
            self.box(x+t,y+t,w-2*t,h-2*t,None,r-t,fg,s.HOVER_LINE)
        self.focus(x,y,w,h,r,state)
        cx = x+w//2
        if kind=="step":
            # В атласе нет треугольников. Это три вершины SCREEN_PATH.
            a,b = s.ARROW_W//2,s.ARROW_H//2
            pts = (0,12*64,(12-b)*64,1,(12+a)*64,(12+b)*64,1,(12-a)*64,(12+b)*64)
            mask = icons.coverage(pts,False,24)
            if label=="down":
                mask = mask.transpose(Image.Transpose.FLIP_TOP_BOTTOM)
            self.pic.paste(self.color(fg),(self.ox+cx-12,self.oy+cy-12),mask)
            return
        if kind=="drop":
            self.icon("down",x+w-s.DROP_PAD-3,cy,s.DROP_ICON,fg)
            self.text(x+s.DROP_PAD,cy,label,16,fg,limit=w-2*s.DROP_PAD-s.DROP_ICON)
            return
        if kind=="add":
            cx += content_dx
            half = s.PLUS_SIZE//2
            line = s.PLUS_LINE
            shift = half+s.PLUS_GAP//2
            px = cx-(width(label)+s.PLUS_GAP)//2
            self.box(px-half,cy-line//2,2*half,line,fg,1)
            self.box(px-line//2,cy-half,line,2*half,fg,1)
            cx += shift
        self.text(cx,cy,label,s.FONT_CONTROL,fg,"c",w-16-(24 if kind=="add" else 0))

    def choice(self,right,cy,w,items,sel,state="",arrows=False,hot=None,*,size=None):
        s = self.s
        h = s.CHOICE_H
        x,y = right-w,cy-h//2
        self.box(x,y,w,h,s.CHOICE_BG,s.CHOICE_R,s.CHOICE_EDGE)
        self.focus(x,y,w,h,s.CHOICE_R,state)
        t,gap = s.CHOICE_INSET,s.CHOICE_GAP
        for i,label in enumerate(items):
            u = x+t+(w-2*t+gap)*i//len(items)
            v = x+t+(w-2*t+gap)*(i+1)//len(items)-gap
            shade = s.CHOICE_ON if i==sel else s.HOVER if i==hot else None
            if shade:
                self.box(u,y+t,v-u,h-2*t,shade,s.CHOICE_INNER_R)
            if i==sel:
                self.box((u+v-s.CHOICE_MARK_W)//2,y+h-t-s.CHOICE_MARK_H,
                         s.CHOICE_MARK_W,s.CHOICE_MARK_H,s.CHOICE_MARK,1)
            fg = s.CHOICE_ON_FG if i==sel or i==hot else s.CHOICE_FG
            cx = (u+v)//2
            if arrows:
                self.pointer(cx-(width(label)+s.CHOICE_ICON_GAP)//2,cy,s.CHOICE_ICON,i)
                cx += (s.CHOICE_ICON+s.CHOICE_ICON_GAP)//2
            self.text(cx,cy,label,size or s.FONT_CONTROL,fg,"c",v-u-8-(26 if arrows else 0))

    def switch(self,right,cy,on,state=""):
        s = self.s
        w,h,t = s.SWITCH_W,s.SWITCH_H,s.SWITCH_INSET
        x,y = right-w,cy-h//2
        self.focus(x,y,w,h,h//2,state)
        if state=="hover":
            margin = s.HOVER_OUT
            self.box(x-margin,y-margin,w+2*margin,h+2*margin,None,h//2+margin,s.SWITCH_HOVER_EDGE)
        self.box(x,y,w,h,s.SWITCH_ON if on else s.SWITCH_OFF,h//2)
        self.box(x+t+(w-h if on else 0),y+t,h-2*t,h-2*t,
                 s.SWITCH_ON_GRIP if on else s.SWITCH_OFF_GRIP,h//2-t)

    def slider(self,right,cy,value,f,state="",w=None):
        s = self.s
        w = w or s.CONTROL_W
        x = right-w
        h = s.SLIDER_HIT_H
        self.focus(x,cy-h//2,w,h,s.SLIDER_FOCUS_R,state)
        line = s.SLIDER_TRACK
        grip = s.SLIDER_GRIP
        a = x+grip//2
        track = w-s.SLIDER_VALUE-s.SLIDER_GAP-grip
        px = round(track*f)
        self.box(a,cy-line//2,track,line,s.SLIDER_BASE,line//2)
        if px:
            self.box(a,cy-line//2,px,line,s.SLIDER_FILL,line//2)
        if state=="hover":
            d = grip+2*s.HOVER_OUT
            self.box(a+px-d//2,cy-d//2,d,d,s.HOVER,d//2)
        self.box(a+px-grip//2,cy-grip//2,grip,grip,s.SLIDER_GRIP_FG,grip//2)
        if state=="press":
            d = s.SLIDER_PRESS_DOT
            self.box(a+px-d//2,cy-d//2,d,d,s.PRESS_FG,d//2)
        self.text(right,cy,value,18,s.SLIDER_VALUE_FG,"r",s.SLIDER_VALUE)

    def link(self,x,cy,state=""):
        s = self.s
        label = "Вернуть обычное"
        w = width(label,14)
        area = x-s.LINK_PAD,cy-s.LINK_H//2,w+2*s.LINK_PAD,s.LINK_H
        if state in ("hover","press"):
            self.box(*area,s.HOVER if state=="hover" else s.PRESS,s.LINK_R)
        self.text(x,cy,label,14,s.RESET_FG if state!="press" else s.PRESS_FG)
        self.focus(*area,s.LINK_R,state,s.LINK_FOCUS_OUT)
        return w


    def desktop(self):
        """Оболочка перерисована из примитивов. Обои выключены."""
        s = self.s
        for i,(name,caption) in enumerate((("chip","Диск ОС"),("sd","Карта Evo"))):
            self.icon(name,68,45+i*100,48)
            self.text(68,85+i*100,caption,16,"ink","c")
        y = self.ah-s.TASK_H
        self.box(0,y,self.aw,s.TASK_H,s.TASK_BG)
        self.box(0,y,self.aw,1,s.DIVIDER)
        self.box(6,y+6,40,40,s.TASK_ACTIVE,9)
        self.icon("menu",26,y+26,24,"ink")
        self.icon("folder",78,y+26,24)
        self.icon("code",122,y+26,24,"blue")
        self.box(154,y+6,176,40,s.TASK_ACTIVE,9)
        self.icon("gear",174,y+26,22)
        self.text(192,y+26,"Настройки")
        self.box(232,y+43,20,3,s.FOCUS,1)
        self.icon("wifi3",self.aw-122,y+26)
        self.text(self.aw-52,y+18,"13:04",18,"ink","c")
        self.text(self.aw-52,y+35,"25.12.2026",14,"dim","c")
        x,y = s.WIN_X-s.FRAME,s.WIN_Y-s.FRAME_TOP
        w,h = s.W+2*s.FRAME,s.H+s.FRAME+s.FRAME_TOP
        self.shadow(x,y,w,h,s.FRAME_R,s.FRAME_SHADOW,s.FRAME_ALPHA_LIGHT if self.light else s.FRAME_ALPHA_DARK)
        self.box(x,y,w,h,s.FRAME_BG,s.FRAME_R)
        bar = s.FRAME_BAR_LIGHT if self.light else s.FRAME_BAR_DARK
        self.box(x,y,w,s.FRAME_TOP-2,bar,s.FRAME_R)
        self.box(x,y+s.FRAME_R,w,s.FRAME_TOP-2-s.FRAME_R,bar)
        self.box(x,y,w,h,None,s.FRAME_R,s.FRAME_EDGE)
        self.text(x+s.FRAME_TITLE_X,y+15,"Настройки")
        self.icon("close",x+w-6-s.FRAME_CLOSE//2,y+16,16,s.NOTE_FG)
        self.ox,self.oy = s.WIN_X,s.WIN_Y

    def window(self,which):
        self.desktop()
        s = self.s
        self.box(0,0,s.W,s.H,s.CANVAS)
        self.box(0,0,s.NAV_W,s.H,s.NAV_BG)
        self.box(s.NAV_W-1,0,1,s.H,s.DIVIDER)
        w = s.NAV_W-s.NAV_L-s.NAV_R
        self.field(s.NAV_L,s.SEARCH_TOP+s.SEARCH_H//2,w,"Поиск настроек",search=True,small=True,placeholder=True)
        for i in range(len(TABS)):
            cy = s.TAB_Y+i*s.TAB_STEP+s.TAB_STEP//2
            assert cy+s.TAB_H//2 < s.H
            self.tab(s.NAV_L,cy,w,i,i==which)
        title_ic,title = TABS[which]
        cy = s.TITLE_H//2
        self.icon(title_ic,self.left+s.TITLE_ICON//2,cy,s.TITLE_ICON,s.TITLE_ICON_FG)
        right = self.key(self.right,cy,"← →","Выбор")
        right = self.key(right,cy,"Tab","Переход")
        self.text(self.left+s.TITLE_TEXT,cy,title,s.FONT_TITLE,s.TITLE_FG,limit=right-self.left-s.TITLE_TEXT)
        self.y = s.TITLE_H

    def section(self,caption,action=None):
        s = self.s
        step = s.GROUP_ACTION_H if action else s.GROUP_TITLE_H
        cy = self.y+step//2
        self.text(self.left+s.GROUP_TITLE_X,cy,caption,18,s.GROUP_FG)
        if action:
            self.button(self.right-s.ADD_W,cy,s.ADD_W,action,"add")
        self.y += step

    def card(self,*heights):
        s = self.s
        height = sum(heights)
        self.box(self.left,self.y,self.right-self.left,height,s.GROUP_BG,s.GROUP_R,s.GROUP_EDGE)
        centers = []
        for i,h in enumerate(heights):
            if i:
                self.box(self.a,self.y,self.b-self.a,s.RULE,s.DIVIDER)
            centers.append(self.y+h//2)
            self.y += h
        assert self.y<=self.h, (self.y,self.h)
        return centers

    def row(self,cy,title,note,control,tag=None,reset=False,connected=False):
        s = self.s
        x = self.a
        if tag in ("RU","EN"):
            self.box(x,cy-s.CODE_H//2,s.CODE_W,s.CODE_H,s.CODE_BG,s.CODE_R,s.CODE_EDGE)
            self.text(x+s.CODE_W//2,cy,tag,16,s.CODE_FG,"c")
            x += s.CODE_INDENT
        elif tag:
            self.icon(tag,x+s.ITEM_ICON//2,cy,s.ITEM_ICON)
            x += s.ITEM_INDENT
        available = self.b-control-s.ROW_GAP-x
        t = cy+s.ROW_TITLE_DY-(s.ROW_EXTRA_H//2 if "\n" in note else 0)
        n = self.text(x,t,title,s.FONT_ROW,s.ROW_FG,limit=available)
        if reset:
            start = n+s.RESET_GAP
            assert start+self.link(x+start,t)<=available,(title,available)
        if connected:
            self.icon("tick",x+n+18,t,s.STATUS_ICON,s.POSITIVE)
        lines = note.splitlines()
        assert 1 <= len(lines) <= 2
        for i,line in enumerate(lines):
            self.text(x,t+s.ROW_NOTE_DY-s.ROW_TITLE_DY+i*s.ROW_EXTRA_H,line,
                      s.FONT_NOTE,s.POSITIVE if connected else s.NOTE_FG,limit=available)

    def scroll(self,x,y,h,visible,total,first=0,state=""):
        s = self.s
        grip = max(s.SCROLL_MIN_H,round(h*visible/total))
        w = s.SCROLL_W if state not in ("hover","press") else s.SCROLL_GRAB_W
        top = y+round((h-grip)*first/(total-visible))
        self.box(x-s.SCROLL_W//2,y,s.SCROLL_W,h,s.SCROLL_BASE,s.SCROLL_W//2)
        self.box(x-w//2,top,w,grip,s.SCROLL_HOT if state else s.SCROLL_GRIP,w//2)
        self.focus(x-w//2,top,w,grip,w//2,state)

    def page_end(self,extra):
        s = self.s
        if extra:
            visible = self.y-s.TITLE_H
            self.scroll(s.W-s.SCROLL_RIGHT,s.TITLE_H,visible,visible,visible+extra)
        self.extent = self.y

    def language(self):
        self.window(3)
        s,b = self.s,self.b
        cy, = self.card(s.ROW_H)
        self.row(cy,"Язык системы","Язык меню и сообщений.",s.CONTROL_W)
        self.choice(b,cy,s.CONTROL_W,["Русский","English","Italiano"],0)
        self.section("Языки ввода","Добавить язык")
        first,second,combo = self.card(*[s.ROW_H]*3)
        for i,(y,tag,title,note) in enumerate(((first,"RU","Русский","Раскладка ЙЦУКЕН · при запуске"),
                                             (second,"EN","Английский (США)","Раскладка QWERTY"))):
            step = s.STEP_GAP+s.STEP_W
            x = b-s.REMOVE_W
            self.row(y,title,note,s.REMOVE_W+2*step,tag)
            self.button(x-2*step,y,s.STEP_W,"up","step","off" if not i else "")
            self.button(x-step,y,s.STEP_W,"down","step","off" if i else "")
            self.button(x,y,s.REMOVE_W,"Убрать","remove")
        self.row(combo,"Сочетание клавиш","Меняет язык ввода.",s.HOTKEY_W)
        self.choice(b,combo,s.HOTKEY_W,["Shift+Ctrl","Shift+Alt","Caps Lock","Win+пробел"],0,"focus")
        self.section("Повтор клавиш")
        delay,speed = self.card(s.TALL_H,s.TALL_H)
        self.row(delay,"Задержка","Пауза перед первым повтором.",s.CONTROL_W)
        self.slider(b,delay,"500 мс",1/3)
        self.row(speed,"Скорость","Сколько раз в секунду повторять знак.",s.CONTROL_W,reset=True)
        self.slider(b,speed,"25 раз/с",.8)
        self.page_end(4*s.ROW_H+s.GROUP_TITLE_H)

    def network(self,hover=True):
        self.window(6)
        s,b = self.s,self.b
        h = s.DENSE_H
        cy, = self.card(h)
        self.row(cy,"Wi-Fi","Искать беспроводные сети.",s.SWITCH_W)
        self.switch(b,cy,True)
        self.section("Доступные сети","Другая сеть")
        rows = self.card(h,h,h)
        for i,(title,note) in enumerate([("Маяк-42","Подключено · сильный сигнал"),
                                         ("Лунный сад","Средний сигнал · нужен пароль"),
                                         ("Северный ветер","Слабый сигнал · открытая сеть")]):
            cy = rows[i]
            self.row(cy,title,note,s.ACTION_W,"wifi"+str(3-i),connected=i==0)
            hot = hover and i==1
            self.button(b-s.ACTION_W,cy,s.ACTION_W,"Подключиться" if i else "Свойства",
                        state="hover" if hot else "")
            if hot:
                self.icon("hand",b-20,cy+16)
        self.section("Адрес и доступ")
        ip,share,proxy = self.card(h,h,h)
        self.row(ip,"Адрес платы","192.0.2.31 · выдал роутер",s.SHORT_W,"router")
        self.choice(b,ip,s.SHORT_W,["Автоматически","Вручную"],0)
        for y,key,title,note in ((share,"share","Общие папки","Открыть файлы платы другим компьютерам."),
                                 (proxy,"proxy","Прокси-сервер","Выходить в интернет через другой компьютер.")):
            x = b-s.SWITCH_W-s.SWITCH_GAP-s.CHANGE_W
            self.row(y,title,note,b-x,key)
            self.button(x,y,s.CHANGE_W,"Настроить…")
            self.switch(b,y,False)
        self.page_end(4*s.ROW_H+s.GROUP_TITLE_H)

    def mouse(self):
        self.window(4)
        s,b = self.s,self.b
        h = s.DENSE_H
        speed,accel,double = self.card(h,h,h)
        self.row(speed,"Скорость указателя","Как далеко сдвинется стрелка.",s.CONTROL_W,reset=True)
        self.slider(b,speed,"7 из 9",.75,"focus")
        self.row(accel,"Ускорение","При резком движении стрелка идёт дальше.",s.SWITCH_W)
        self.switch(b,accel,True)
        self.row(double,"Двойной щелчок","Допустимая пауза между щелчками.",s.CONTROL_W)
        self.slider(b,double,"500 мс",350/850)
        self.section("Колесо и кнопки")
        way,lines,main = self.card(h,h,h)
        self.row(way,"Направление прокрутки","Куда листать, если крутить колесо от себя.",s.SHORT_W)
        self.choice(b,way,s.SHORT_W,["Вверх","Вниз"],0)
        self.row(lines,"Шаг прокрутки","Сколько строк пролистать за один щелчок.",s.CONTROL_W)
        self.slider(b,lines,"3 строки",2/19)
        self.row(main,"Основная кнопка","Ею выбирают и открывают файлы.",s.SHORT_W)
        self.choice(b,main,s.SHORT_W,["Левая","Правая"],0)
        self.section("Указатель")
        kind, = self.card(h)
        self.row(kind,"Вид указателя","Выберите заметный на фоне цвет.",s.CONTROL_W)
        self.choice(b,kind,s.CONTROL_W,["Белый","Чёрный","Цветной"],0,arrows=True)
        self.page_end(2*s.ROW_H)

    def screen(self):
        self.window(1)
        s,b = self.s,self.b
        h = s.TALL_H
        area,rate = self.card(s.DENSE_H,s.DENSE_H)
        self.row(area,"Размер картинки","Уменьшите, если края не видны.",s.CONTROL_W)
        self.choice(b,area,s.CONTROL_W,["100 %","95 %","90 %"],0)
        self.row(rate,"Частота обновления","Сколько кадров в секунду выводить.",s.SHORT_W,reset=True)
        self.choice(b,rate,s.SHORT_W,["60 Гц","50 Гц"],1)
        self.section("Когда никто не работает")
        idle,wait = self.card(h,h)
        self.row(idle,"Гасить экран","Картинка вернётся при движении мыши.",s.SWITCH_W)
        self.switch(b,idle,True)
        self.row(wait,"Время ожидания","Через сколько минут погаснет экран.",s.DROP_W)
        self.choice(b,wait,s.DROP_W,["5 мин","15 мин","30 мин"],1)
        self.section("Индикатор платы")
        led, = self.card(h)
        self.row(led,"Яркость","Как ярко светится огонёк на плате.",s.CONTROL_W)
        self.slider(b,led,"40 %",.4)
        self.page_end(0)

    def time(self):
        self.window(7)
        s,b = self.s,self.b
        h = s.ROW_H
        tz,dst = self.card(h,h)
        self.row(tz,"Часовой пояс","Выберите ближайший город.",s.DROP_W)
        self.button(b-s.DROP_W,tz,s.DROP_W,"Рим  ·  UTC+1","drop")
        self.row(dst,"Летнее время","Переводить часы по правилам города.",s.SWITCH_W)
        self.switch(b,dst,True)
        self.section("Сверка часов")
        sync,server,now = self.card(h,h,h)
        self.row(sync,"Время из интернета","Устанавливать точное время автоматически.",s.SWITCH_W)
        self.switch(b,sync,True)
        self.row(server,"Сервер времени","С какими часами сверяться.",s.DROP_W)
        self.button(b-s.DROP_W,server,s.DROP_W,"Автоматически","drop")
        self.row(now,"Последняя сверка","Сегодня в 12:45",s.ACTION_W,"clock")
        self.button(b-s.ACTION_W,now,s.ACTION_W,"Сверить сейчас")
        self.section("Как показывать время")
        fmt, = self.card(h)
        self.row(fmt,"Формат часов","На рабочем столе и в программах.",s.DROP_W)
        self.choice(b,fmt,s.DROP_W,["24 часа","12 часов"],0)
        self.page_end(3*s.ROW_H)


    def plate(self,title,icon,h,tint="accent",w=None):
        s = self.s
        w = w or s.PLATE_W
        x,y = (self.w-w)//2,(self.h-h)//2
        assert x>0 and y>0
        # Один прямоугольник с постоянной альфой поверх клиентской области.
        # Рамка и панель задач нарисованы ОС и остаются на своих местах.
        self.pic.paste(self.color(s.DIM_BG),(self.ox,self.oy),Image.new("L",(self.w,self.h),s.DIM_ALPHA))
        self.shadow(x,y,w,h,s.PLATE_R,s.PLATE_SHADOW,s.PLATE_ALPHA)
        self.box(x,y,w,h,s.PLATE_BG,s.PLATE_R,s.PLATE_EDGE)
        left,right = x+s.PLATE_PAD,x+w-s.PLATE_PAD
        cy = y+s.PLATE_HEAD_CY
        self.icon(icon,left+s.PLATE_HEAD_ICON//2,cy,s.PLATE_HEAD_ICON,tint)
        self.text(left+s.PLATE_HEAD_TEXT,cy,title,24,s.TITLE_FG,
                  limit=right-left-s.PLATE_HEAD_TEXT-s.PLATE_CLOSE)
        self.icon("close",right-s.PLATE_CLOSE//2,cy,s.PLATE_CLOSE_ICON,s.NOTE_FG)
        self.actions = (right,y+h-s.PLATE_PAD-s.BUTTON_H//2)
        return left,y,right

    def answers(self,yes,no="Отмена",danger=False,focus=""):
        s = self.s
        b,y = self.actions
        x = b-s.ACCEPT_W
        self.button(x-s.BUTTON_GAP-s.CANCEL_W,y,s.CANCEL_W,no,state="focus" if focus=="no" else "")
        self.button(x,y,s.ACCEPT_W,yes,"danger" if danger else "main","focus" if focus=="yes" else "")

    def timer(self):
        s = self.s
        x,y,b = self.plate("Оставить так?","monitor",s.TIMER_H,w=s.TIMER_W)
        self.text(x,y+s.TIMER_MSG_CY,"Частота экрана изменилась с 60 на 50 Гц.",18,"ink",limit=b-x)
        left = 12
        self.text(x,y+s.TIMER_LEFT_CY,f"Вернётся само через {left} с",18,s.TIMER_FILL)
        self.box(x,y+s.TIMER_BAR_Y,b-x,s.TIMER_BAR_H,s.TIMER_BASE,2)
        self.box(x,y+s.TIMER_BAR_Y,round((b-x)*left/s.TIMER_LIMIT_S),s.TIMER_BAR_H,s.TIMER_FILL,2)
        self.answers("Оставить","Вернуть",focus="yes")

    def city_item(self,x,cy,w,name,country,zone,on=False,state=""):
        s = self.s
        selected = on or state=="press"
        h = s.CITY_HIGHLIGHT_H
        a = x+s.CITY_ITEM_PAD
        if selected or state=="hover":
            self.box(x,cy-h//2,w,h,s.CITY_ON if selected else s.HOVER,s.CITY_ITEM_R)
        self.focus(x,cy-h//2,w,h,s.CITY_ITEM_R,state,2)
        if selected:
            self.icon("tick",a+9,cy,18,s.CITY_ON_FG)
        self.text(a+s.CITY_SELECTED_PAD,cy,name,18,s.CITY_ON_FG if selected else s.ROW_FG,
                  limit=s.CITY_COUNTRY_X-s.CITY_SELECTED_PAD-s.CITY_ITEM_PAD-6)
        col = s.CITY_ON_FG if selected else s.NOTE_FG
        self.text(x+s.CITY_COUNTRY_X,cy,country,16,col,limit=w-s.CITY_COUNTRY_X-88)
        self.text(x+w-s.CITY_ITEM_PAD,cy,zone,16,col,"r")

    def city(self):
        s = self.s
        x,y,b = self.plate("Выберите город","globe",s.CITY_H,w=s.CITY_W)
        self.field(x,y+s.CITY_FIELD_Y+s.FIELD_H//2,b-x,"Ма","focus",search=True,clear=True)
        items = [("Мадрид","Испания","UTC+1"),("Малага","Испания","UTC+1"),
                 ("Мальмё","Швеция","UTC+1"),("Манчестер","Великобритания","UTC+0"),
                 ("Марсель","Франция","UTC+1"),("Махачкала","Россия","UTC+3")]
        assert len(items)==s.CITY_ROWS
        for i,(name,country,zone) in enumerate(items):
            cy = y+s.CITY_LIST_Y+s.CITY_ROW_H*i+s.CITY_ROW_H//2
            self.city_item(x,cy,b-x-s.CITY_SCROLL_GAP-s.SCROLL_W,name,country,zone,on=i==0)
        self.scroll(b-s.SCROLL_W//2,y+s.CITY_LIST_Y,s.CITY_ROWS*s.CITY_ROW_H,s.CITY_ROWS,17)
        self.answers("Выбрать")

    def form(self):
        s = self.s
        x,y,b = self.plate("Подключение к Wi-Fi","wifi3",s.FORM_H,"green")
        for i,(name,value) in enumerate((("Имя сети","Лунный сад"),("Пароль","•"*10))):
            dy = y+s.FORM_STEP*i
            self.text(x,dy+s.FORM_LABEL_CY,name,18)
            self.field(x,dy+s.FORM_FIELD_Y+s.FIELD_H//2,b-x,value,"focus" if i else "")
        self.answers("Подключиться")

    def ask(self):
        s = self.s
        x,y,b = self.plate("Забыть сеть «Маяк-42»?","trash",s.ASK_H,"red")
        self.text(x,y+s.ASK_MSG_CY,"Плата отключится от сети и удалит пароль.",16,"ink",limit=b-x)
        self.text(x,y+s.ASK_DETAIL_CY,"Для подключения его придётся ввести снова.",16,"soft",limit=b-x)
        self.answers("Да, забыть","Нет",danger=True,focus="no")

    def states(self):
        """Отдельный лист для переноса в ОС. Столбцы показывают независимые признаки."""
        s = self.s
        self.pic = Image.new("RGB",(1280,1080),self.color(s.CANVAS))
        self.pen = ImageDraw.Draw(self.pic)
        self.icon("gear",38,36,28)
        self.text(66,36,"Настройки",24)
        self.text(214,37,"Состояния элементов",18,s.NOTE_FG)
        self.text(1256,37,"Светлая тема" if self.light else "Тёмная тема",16,s.NOTE_FG,"r")
        rows = ("Вкладка","Поле поиска","Вариант","Переключатель","Ползунок","Действие",
                "Главное действие","Опасное действие","Вверх по списку","Добавление","Выбор из списка",
                "Возврат","Поле ввода","Строка списка","Закрытие","Прокрутка","Удаление из списка")
        pitch = 55
        self.box(16,68,1248,48+pitch*len(rows)+10,s.GROUP_BG,s.GROUP_R,s.GROUP_EDGE)
        cols = ("Покой","Под указателем","Выбрано или нажато","Под клавишами")
        for i,label in enumerate(("Элемент",*cols)):
            if not i:
                self.text(34,94,label,18,s.NOTE_FG)
            else:
                self.text(350+(i-1)*258,94,label,18,s.GROUP_FG,"c")
        for i,label in enumerate(rows):
            cy = 116+pitch*i+pitch//2
            self.box(32,116+pitch*i,1216,1,s.DIVIDER)
            self.text(34,cy,label,16,s.TAB_FG)
            for k,state in enumerate(("","hover","press","focus")):
                c = 350+k*258
                on = k==2
                if i==0:
                    self.tab(c-112,cy,224,1,on,state)
                elif i==1:
                    self.field(c-110,cy,220,"Ма" if on else "Поиск настроек",state,True,on,True,not on)
                elif i==2:
                    self.choice(c+110,cy,220,["Левая","Правая"],int(on),state,hot=1 if k==1 else None)
                elif i==3:
                    self.switch(c+26,cy,on,state)
                elif i==4:
                    self.slider(c+110,cy,"65 %" if on else "40 %",.65 if on else .4,state,220)
                elif 5<=i<=10:
                    w,t,kind = [(152,"Свойства","normal"),(152,"Оставить","main"),
                                (152,"Да, забыть","danger"),(38,"up","step"),(166,"Добавить язык","add"),
                                (186,"Рим  ·  UTC+1","drop")][i-5]
                    self.button(c-w//2,cy,w,t,kind,state)
                elif i==11:
                    self.link(c-width("Вернуть обычное",14)//2,cy,state)
                elif i==12:
                    self.field(c-110,cy,220,"Лунный сад",state)
                elif i==13:
                    h = s.CITY_HIGHLIGHT_H
                    if k in (1,2):
                        self.box(c-110,cy-h//2,220,h,s.CITY_ON if on else s.HOVER,s.CITY_ITEM_R)
                    if on:
                        self.icon("tick",c-89,cy,18,s.CITY_ON_FG)
                    self.text(c-68,cy,"Мадрид",18,s.CITY_ON_FG if on else s.ROW_FG)
                    self.focus(c-110,cy-h//2,220,h,s.CITY_ITEM_R,state,2)
                elif i==14:
                    w = s.PLATE_CLOSE
                    if k in (1,2):
                        self.box(c-w//2,cy-w//2,w,w,s.DANGER_BG if on else s.HOVER,7)
                    self.icon("close",c,cy,s.PLATE_CLOSE_ICON,s.DANGER_FG if on else s.NOTE_FG)
                    self.focus(c-w//2,cy-w//2,w,w,7,state,2)
                elif i==15:
                    self.scroll(c,cy-21,42,6,12,6 if on else 0,state)
                else:
                    self.button(c-s.REMOVE_W//2,cy,s.REMOVE_W,"Убрать","remove",state)


def render():
    EXTRA.mkdir(parents=True,exist_ok=True)
    # Каждый вид строится для шести сочетаний размера и темы. В каталог
    # попадают запрошенные кадры и несколько примеров для разработчика.
    main = {
        ("language",100,False): "01_language.png",
        ("network",100,False): "02_network.png",
        ("screen",100,False): "03_screen.png",
        ("mouse",100,False): "04_mouse.png",
        ("time",100,False): "05_city.png",
        ("language",100,True): "06_language_light.png",
        ("language",90,False): "07_language_90.png",
        ("language",95,False): "details/language_95.png",
        ("form",100,False): "details/network_form.png",
        ("ask",100,False): "details/forget.png",
    }
    for p in (100,95,90):
        for light in (False,True):
            for name in ("language","network","screen","mouse","time","form","ask"):
                c = Canvas(p,light)
                if name in ("form","ask"):
                    c.network(hover=False)
                    getattr(c,name)()
                else:
                    getattr(c,name)()
                    if name=="screen":
                        c.timer()
                    if name=="time":
                        c.city()
                out = main.get((name,p,light))
                if out:
                    c.save(OUT/out)
                    print(out,c.w,c.h,c.extent)
            if p==100:
                c = Canvas(p,light)
                c.states()
                c.pic.point(icons.RGB565).save(EXTRA/("states_light.png" if light else "states.png"))


if __name__=="__main__":
    render()
