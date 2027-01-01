"""Просмотр в OS31. Макеты из os_viewer.h, тем и контуров ОС."""
from functools import lru_cache
from pathlib import Path
import random
import sys

sys.dont_write_bytecode = True
sys.path.insert(0,str(Path(__file__).resolve().parent))
from render import Row, LIB, OUT, config, icons, width
from weather import Desk, DAY
from PIL import Image, ImageDraw
import numpy as np

ENCODINGS = ("UTF-8","CP1251","CP866","KOI8-R")
LOG = """Понедельник, 14 сентября

С запада пришёл густой туман. Весь день слышали колокол на бакене, а самого бакена так и не увидели.
К вечеру починили раму на кухне и принесли дрова с пристани.

Вторник, 15 сентября

05:40   Ветер повернул к северу. За ночь туман спустился с гор и лёг на воду.
06:10   Зажёг фонарь на нижней площадке. Протёр стёкла со стороны залива.
06:35   Пришёл почтовый катер. С палубы нам махали сразу трое.

На рассвете

Первым из тумана показался маяк на дальнем берегу. Потом я разглядел крыши посёлка и белую полоску пляжа у самой воды.
В окне на миг блеснуло солнце, будто кто-то подал знак зеркалом.

07:15   Поднялся на маяк с фотоаппаратом. Внизу, у ступенек, спала собака.
07:24   Снял парусник на фоне утреннего неба. С галереи удалось прочесть даже название на борту.
07:50   На причал привезли почту и свежий хлеб.

Письмо из города

Лена просит снять весь маяк от скалы до флюгера. В прошлый раз верхушка осталась за кадром.
Если завтра будет ясно, переплыву залив и попробую снять с другой стороны.

К полудню

У пристани снова тихо. Рыбаки ушли проверять сети, на камнях сушат крылья бакланы.
Вода поднялась до третьей ступеньки. На песке у лодочного сарая остались следы выдры.
Я нашёл под дверью свёрток с надписью «На маяк». Внутри оказались две новые лампы и банка вишнёвого варенья.

Вечер

18:40   Включил верхний огонь. Видимость хорошая.
19:10   Катер вернулся с острова. Завтра заберут плёнку для проявки.
20:00   Вахту принял Николай.""".splitlines()


@lru_cache(None)
def lighthouse():
    """Условный файл «Маяк на рассвете.png». Краски рисунка не зависят от темы.
    В ОС вместо этой функции декодер отдаёт готовый прямоугольник."""
    w,h = 1920,1080
    rnd = random.Random(31)
    def point(x,y):
        return round(x*1.5),round(y*1.5)

    def poly(c,*pts):
        draw.polygon([point(*p) for p in pts],"#"+c)

    def line(c,t,*pts):
        draw.line([point(*p) for p in pts],"#"+c,width=round(t*1.5))

    def disc(c,x,y,r):
        draw.ellipse([point(x-r,y-r),point(x+r,y+r)],"#"+c)

    # Солнце, небо и залив. Высоты для рисунка даны на сетке 1280 × 720.
    y,x = np.ogrid[:h,:w]
    stops = [0,190,360,439,440,530,720]
    tones = np.array([(57,108,151),(255,144,106),(255,206,132),(243,176,112),
                      (255,187,115),(69,148,167),(9,53,85)])
    sky = np.stack([np.interp(y/1.5,stops,c) for c in tones.T],axis=-1)
    glow = np.exp(-((x/1.5-862)**2/115000+(y/1.5-286)**2/42000))
    data = np.minimum(sky+glow[:,:,None]*[52,44,21],255)
    pic = Image.fromarray(data.astype("uint8"))
    draw = ImageDraw.Draw(pic)
    disc("fff6c1",862,282,92)
    for a,b,y0 in ((-40,280,111),(60,454,142),(350,683,200),(42,315,226),
                   (1030,1330,97),(934,1220,169),(572,785,280),(837,1277,315)):
        for i in range(10):
            u = rnd.uniform(a,b-60)
            v = rnd.uniform(u+38,b)
            z = y0+rnd.uniform(-10,6)
            poly("ffda9d" if y0>175 else "ffb086",(u-30,z),(v,z-3),
                 (u+(v-u)*.55,z-rnd.uniform(4,11)))
    # Дальние гряды. У ближней к воде кромки — мелкие силуэты елей.
    def ridge(ink,points,base,rough,trees=0):
        xs,ys = zip(*points)
        edge = []
        d = 0
        for u in range(xs[0],xs[-1]+1,2):
            d = d*.88+rnd.uniform(-rough,rough)
            v = np.interp(u,xs,ys)+d
            edge.append((u,v))
            if trees and rnd.random()<.54:
                pine(ink,u,v+3,rnd.uniform(4,trees))
        poly(ink,(xs[0],base),*edge,(xs[-1],base))

    def pine(ink,x,y,h):
        half = h*rnd.uniform(.113,.187)
        shift = rnd.uniform(-.05,.05)*h
        poly(ink,(x-h*.018,y),(x+h*.018,y),(x+shift,y-h))
        for i in range(9):
            top = i*.084
            cx,cy = x+shift*(1-top),y-h*(1-top)
            a = (.18+top)*half
            poly(ink,(cx,cy),(cx-a*rnd.uniform(.86,1.3),cy+.21*h),
                 (cx,cy+.18*h),(cx+a*rnd.uniform(.8,1.2),cy+.225*h))

    ridge("d17e72",[(0,237),(247,305),(440,261),(533,305),(642,269),(793,357),
                    (854,366),(987,327),(1106,259),(1232,204),(1280,222)],440,2.4)
    ridge("9d6574",[(0,179),(213,293),(319,262),(525,326),(648,344),(846,405),
                    (1062,334),(1194,233),(1280,191)],440,2.2)
    ridge("645572",[(0,281),(238,324),(433,339),(554,377),(628,388),(702,427),
                    (829,440),(964,388),(1138,334),(1280,246)],440,1.7)
    ridge("305171",[(0,310),(245,343),(357,360),(608,441)],444,1.1,14)
    for i in range(1540):
        u,v = rnd.uniform(0,1280),rnd.uniform(441,720)
        t = (v-440)/280
        dx = rnd.uniform(3,29)*(t+.48)
        if abs(862-u)<rnd.uniform(0,145-60*t):
            c = rnd.choice(["ffce78","ff9761","fff9bd"])
        else:
            c = rnd.choice(["ffcc8a","ff9869","958099"] if v<489 else
                           ["347997","85bcbb","285772"] if v<601 else
                           ["215476","397798","103b59"])
        line(c,.7+t,(u-dx,v),(u+dx,v))

    ridge("254965",[(876,455),(981,418),(1072,405),(1167,336),(1280,291)],455,1.4,18)
    ridge("173650",[(995,467),(1093,431),(1184,399),(1280,357)],467,1.4,35)
    # Отражение скал и крутой берег с домиком смотрителя.
    ridge("132e48",[(0,353),(145,390),(262,421),(351,427),(394,456),
                    (438,458),(475,503),(545,514),(582,532)],534,2.2)
    for i in range(145):
        v = rnd.uniform(534,647)
        u = rnd.uniform(0,584-3*(v-534))
        line("18334c",rnd.uniform(1,4),(u,v),(u+rnd.uniform(16,87),v))
    for i in range(74):
        u = rnd.uniform(-10,290)
        pine("132e48",u,433,rnd.uniform(42,199)*(1.12-u/400))
    for u,v in ((60,318),(97,272),(198,188)):
        pine("102941",u,450,v)
    poly("11283e",(268,430),(365,415),(410,450),(485,498),(420,478),(365,447))
    poly("c55b46",(305,420),(365,415),(410,450),(433,455),(474,493),(407,458),(360,427))
    poly("904756",(425,470),(474,493),(503,521),(479,500))
    # Маяк: освещённая грань, два пояса, фонарь и ограждение.
    dark = "16263b"
    poly("fbe4ae",(308,417),(323,239),(364,239),(383,417))
    poly("9090a1",(308,417),(323,239),(342,239),(338,417))
    for a,b in ((272,299),(344,373)):
        poly("ce4740",(328,a),(364+(a-239)*.11,a),(364+(b-239)*.11,b),(328,b))
        poly("793747",(323-(a-239)*.085,a),(342,a),(340,b),(323-(b-239)*.085,b))
    for v in (252,307,379):
        line(dark,6,(353,v),(353,v+12))
    poly(dark,(317,243),(310,233),(377,233),(368,243))
    poly(dark,(322,231),(322,199),(366,199),(366,232))
    poly("ffb64f",(327,230),(327,203),(361,203),(361,230))
    disc("fffbc4",344,215,10)
    for u in (333,354):
        line(dark,2,(u,200),(u,230))
    for u in range(309,381,9):
        line(dark,1.5,(u,220),(u,234))
    line(dark,2,(308,220),(380,220))
    poly("b73137",(314,199),(344,179),(373,199))
    poly("692e40",(314,199),(344,179),(334,199))
    line(dark,3,(344,185),(344,166))
    disc(dark,344,166,3)
    poly("f8ce90",(235,421),(235,389),(306,389),(326,365),(348,389),(348,421))
    poly("9b7080",(235,389),(306,389),(306,421),(235,421))
    poly("c84037",(222,389),(246,362),(328,362),(306,389))
    line(dark,4,(301,390),(327,362),(352,390))
    for u in (256,277,319,333):
        line(dark,6,(u,397),(u,408))
    for u in range(160,297,6):
        pine("102941",u,441,rnd.uniform(30,75))
    # Парус и стая в просвете между башней и солнцем.
    poly("fff0b5",(706,512),(739,450),(739,511))
    poly("fc9764",(743,464),(760,511),(743,511))
    poly(dark,(700,516),(764,516),(751,524),(711,524))
    for u,v,r in ((565,160,20),(623,182,14),(648,133,10),(686,160,8),(583,199,8)):
        poly("362d45",(u-r,v-r*.36),(u-r*.36,v-r*.32),(u,v),(u+r*.39,v-r*.46),
             (u+r,v-r*.55),(u+r*.4,v-r*.28),(u,v+r*.26),(u-r*.39,v-r*.13))
    ridge("0b2238",[(0,498),(185,565),(302,624),(414,640),(600,720)],720,3,68)
    ridge("0b2238",[(961,720),(1055,662),(1144,645),(1280,581)],720,3,68)
    for u,v,t in ((13,652,335),(111,665,253),(162,668,163),(1195,711,190),(1266,694,282)):
        pine("0b2238",u,v,t)
    return pic


def filename(name,room,n):
    """Сначала сокращаем основу, сохраняя расширение и последние цифры."""
    if width(name,n)<=room:
        return name
    stem,dot,ext = name.rpartition(".")
    tail = dot+ext if stem and len(ext)<=8 else ""
    if width("…"+tail,n)>room:
        tail = ""
    if tail:
        serial = stem[len(stem.rstrip("0123456789")):]
        if serial and width(stem[:2]+"…"+serial+tail,n)<=room:
            tail = serial+tail
    prefix = ""
    for ch in name:
        if width(prefix+ch+"…"+tail,n)>room:
            break
        prefix += ch
    return prefix.rstrip()+"…"+tail


def contain(w,h,iw,ih):
    """Вписать без увеличения. Округление до ближайшей точки."""
    if iw<=w and ih<=h:
        return iw,ih
    if w*ih<=h*iw:
        return w,max(1,(ih*w+iw//2)//iw)
    return max(1,(iw*h+ih//2)//ih),h


class Viewer(Desk):
    def __init__(self,percent=100,light=False,size=None):
        super().__init__(percent,light)
        s = self.v = config(percent,"os_viewer.h","OS_VIEWER_")
        for key in ("W","H","FOCUS","FOCUS_OUT","FOCUS_LINE","SHADOW","SHADOW_DY",
                    "LINE_14","LINE_16","LINE_18","LINE_24","FIELD_H","FIELD_PAD","FIELD_R",
                    "FIELD_BG","FIELD_FG","FIELD_EDGE","SEARCH_ICON","SEARCH_CX","SEARCH_TEXT",
                    "PLACEHOLDER","CARET_W","CARET_H","CARET","KEY_H","KEY_PAD","KEY_R",
                    "KEY_GAP","KEY_LABEL","KEY_BG","KEY_FG","KEY_EDGE"):
            assert getattr(s,key)==getattr(self.s,key),key
        assert s.KEY_FONT==self.s.FONT_SMALL and s.NOTE==self.s.NOTE_FG
        assert s.FRAME_W==2*self.s.FRAME and s.FRAME_H==self.s.FRAME+self.s.FRAME_TOP
        self.w,self.h = size or (s.W,s.H)
        assert s.MIN_W<=self.w<=self.aw-s.FRAME_W
        assert s.MIN_H<=self.h<=self.ah-self.s.TASK_H-s.FRAME_H
        self.compact = self.w<s.COMPACT_W

    def frame(self):
        """Пример первого окна. В ОС панель и рамку строят оболочка и экран."""
        s = self.s
        end,y = self.strip("panel","07:24")
        self.widget("panel",end-self.wx.PANEL_W,y,DAY)
        self.box(154,y,176,40,s.TASK_ACTIVE,9)
        self.icon("viewer",174,y+20,24)
        self.text(192,y+20,"Просмотр")
        self.box(232,y+37,20,3,s.FOCUS,1)
        w,h = self.w+self.v.FRAME_W,self.h+self.v.FRAME_H
        x,y = (self.aw-w)//2,(self.ah-s.TASK_H-h)//2
        alpha = s.FRAME_ALPHA_LIGHT if self.light else s.FRAME_ALPHA_DARK
        self.shadow(x,y,w,h,s.FRAME_R,s.FRAME_SHADOW,alpha)
        self.box(x,y,w,h,s.FRAME_BG,s.FRAME_R)
        bar = s.FRAME_BAR_LIGHT if self.light else s.FRAME_BAR_DARK
        self.box(x,y,w,s.FRAME_TOP-2,bar,s.FRAME_R)
        self.box(x,y+s.FRAME_R,w,s.FRAME_TOP-2-s.FRAME_R,bar)
        self.box(x,y,w,h,None,s.FRAME_R,s.FRAME_EDGE)
        self.text(x+s.FRAME_TITLE_X,y+15,"Просмотр")
        self.icon("close",x+w-6-s.FRAME_CLOSE//2,y+16,16,s.NOTE_FG)
        self.ox,self.oy = x+s.FRAME,y+s.FRAME_TOP
        self.box(0,0,self.w,self.h,self.v.CANVAS)

    def tool(self,x,cy,w,key,label="",state="",on=False,plain=False,main=False,n=None,*,content_dx=0):
        s = self.v
        n = n or s.ICON
        y = cy-s.BUTTON_H//2
        area = x,y,w,s.BUTTON_H
        assert 0<=x<x+w<=self.w and 0<=y<y+s.BUTTON_H<=self.h
        body,ink,edge = (None if plain else s.BUTTON_BG),s.BUTTON_FG,None
        if on:
            body,ink = s.BUTTON_BG,s.FOCUS
        if state=="hover":
            body,edge = s.HOVER,s.EDGE
        if main or state=="press":
            body,ink,edge = s.PRESS,s.PRESS_FG,None
        if main and state=="press":
            body,ink,edge = s.FIELD_BG,s.PRESS,s.PRESS
        if state=="off":
            body,ink = s.FIELD_BG,s.DISABLED
        self.box(*area,body,s.BUTTON_R,edge,s.FOCUS_LINE if state=="press" else s.RULE)
        if main and state=="hover":
            t = s.HOVER_INSET
            self.box(x+t,y+t,w-2*t,s.BUTTON_H-2*t,None,s.BUTTON_R-t,ink,s.FOCUS_LINE)
        if on and state!="press":
            self.box(x+(w-s.MARK_W)//2,y+s.BUTTON_H-s.MARK_H-s.MARK_BOTTOM,
                     s.MARK_W,s.MARK_H,s.FOCUS,1)
        self.focus(*area,s.BUTTON_R,state)
        drop = key=="encoding"
        total = n+(s.ICON_GAP+width(label,s.BODY) if label else 0)
        if drop:
            total += s.CODE_ARROW+s.ICON_GAP
        a = x+(w-total)//2+content_dx
        assert a>=x+6,(key,label,w,total)
        self.icon(key,a+n//2,cy,n,ink)
        if label:
            self.text(a+n+s.ICON_GAP,cy,label,s.BODY,ink)
        if drop:
            self.icon("down",a+total-s.CODE_ARROW//2,cy,s.CODE_ARROW,ink)

    def file(self,cy,end,name,meta=None):
        s = self.v
        start = s.PAD+s.FILE_ICON+s.FILE_GAP
        room = end-start
        self.icon("picture" if meta else "text",s.PAD+s.FILE_ICON//2,cy,s.FILE_ICON,
                  None if meta else s.DOCUMENT)
        self.text(start,cy-(s.META_DY if meta else 0),filename(name,room,s.LABEL),
                  s.LABEL,s.FG,limit=room)
        if meta:
            self.text(start,cy+s.META_DY,meta,s.BODY,s.TEXT,limit=room)

    def bar(self,y,name,meta,index,count,full,state):
        s,w = self.v,self.w
        short = self.compact
        if full:
            self.shadow(0,y,w,s.BAR_H,s.FLOAT_R,s.SHADOW_BLUR,s.SHADOW_ALPHA)
            self.translucent(0,y,w,s.BAR_H,s.FLOAT_R,s.FLOAT,s.FLOAT_ALPHA)
            self.box(0,y,w,s.BAR_H,None,s.FLOAT_R,s.EDGE)
        else:
            self.box(0,y,w,self.h-y,s.BAR)
            self.box(0,y,w,s.RULE,s.LINE)
        cy = y+s.FILE_H+s.ACTIONS_H//2 if short else y+s.BAR_H//2
        last = w-s.PAD
        number = f"{index} из {count}"
        gap = max(s.COUNT_W,width(number,s.LABEL)+2*s.COUNT_PAD)
        nav = 2*s.CELL+gap
        need = s.PAD if short else s.PAD+s.FILE_ICON+s.FILE_GAP+width(meta,s.BODY)+s.GROUP_GAP
        screen = last-(s.CELL if short else s.FULL_W)
        wall = screen-s.GAP-s.WALL_W
        if wall-s.GROUP_GAP-nav<need:
            screen = last-s.CELL
            wall = screen-s.GAP-s.CELL
        a = s.PAD if short else min(max(need,(w-nav)//2),wall-s.GROUP_GAP-nav)
        assert a+nav<=wall-s.GROUP_GAP
        self.file(y+s.FILE_H//2 if short else cy,last if short else a-s.GROUP_GAP,name,meta)
        self.tool(a,cy,s.CELL,"prev",state="off" if index==1 else "",n=s.NAV_ICON)
        self.text(a+nav//2,cy,number,s.LABEL,s.FG,"c",gap)
        self.tool(a+s.CELL+gap,cy,s.CELL,"next",state="off" if index==count else state,n=s.NAV_ICON)
        wall_w = screen-s.GAP-wall
        self.tool(wall,cy,wall_w,"desktop","Сделать обоями" if wall_w==s.WALL_W else "")
        self.tool(screen,cy,last-screen,"window" if full else "fullscreen","F11" if last-screen==s.FULL_W else "")

    def picture(self,full=False,show=True,small=False,state=""):
        s = self.v
        if full:
            w,h = self.aw,self.ah
            self.box(0,0,w,h,s.CANVAS)
        else:
            self.frame()
            w,h = self.w,self.h-(s.FILE_H+s.ACTIONS_H if self.compact else s.BAR_H)
        if small:
            image = Image.new("RGBA",(192,192))
            # Это один и тот же файл при любом фоне.
            icons.icon(image,LIB,"partly",96,96,176,True,icons.COLORS["yellow"][0])
            name,weight,index,count = "Солнце за облаком.png","18 КБ",1,12
        else:
            image = lighthouse()
            name,weight,index,count = "Маяк на рассвете.png","2,4 МБ",3,12
        iw,ih = image.size
        u,v = contain(w,h,iw,ih)
        x,y = self.ox+(w-u)//2,self.oy+(h-v)//2
        if (u,v)!=image.size:
            image = image.resize((u,v),Image.Resampling.LANCZOS)
        self.pic.paste(image,(x,y),image if small else None)
        if not full:
            self.bar(h,name,f"{iw} × {ih}   ·   {weight}",index,count,False,state)
        elif show:
            # Полоса берёт штатную ширину для этого экрана и после узкого окна.
            self.w,self.h,self.compact = s.W,s.BAR_H,False
            self.ox,self.oy = (w-s.W)//2,h-s.FLOAT_BOTTOM-s.BAR_H
            self.bar(0,name,f"{iw} × {ih}   ·   {weight}",index,count,True,state)

    def header(self,name,code,wrap,large,find,menu):
        s = self.v
        self.box(0,0,self.w,s.HEAD_H,s.BAR)
        self.box(0,s.HEAD_H-s.RULE,self.w,s.RULE,s.LINE)
        end = self.w-s.PAD
        for key,label,w,on in (("search","Поиск",s.FIND_W,find),
                               ("encoding",code,s.CODE_W,menu),
                               ("letters","Крупно",s.LETTERS_W,large),
                               ("wrap","Перенос",s.WRAP_W,wrap)):
            if self.compact and key!="encoding":
                label,w = "",s.CELL
            end -= w
            self.tool(end,s.HEAD_H//2,w,key,label,on=on,plain=key!="encoding")
            if key=="encoding":
                anchor = (end,(s.HEAD_H-s.BUTTON_H)//2,w,s.BUTTON_H)
            end -= s.GAP
        self.file(s.HEAD_H//2,end+s.GAP-s.GROUP_GAP,name)
        return anchor

    def search_row(self,query,current,count):
        s = self.v
        y = s.HEAD_H
        cy = y+s.SEARCH_H//2
        self.box(0,y,self.w,s.SEARCH_H,s.BAR)
        self.box(0,y+s.SEARCH_H-s.RULE,self.w,s.RULE,s.LINE)
        x = self.w-s.PAD
        for key,label,w in (("close","",s.CELL),("down","Дальше",s.FORWARD_W),("up","Назад",s.BACK_W)):
            if self.compact:
                label,w = "",s.CELL
            x -= w
            close = key=="close"
            self.tool(x,cy,w,key,label,"" if close or count else "off",plain=close)
            x -= s.GAP
        result = f"{current} из {count}" if count else "Ничего не найдено" if query else ""
        space = max(s.RESULT_W,width(result,s.BODY)+s.GAP)
        self.text(x-space//2,cy,result,s.BODY,s.FOCUS if count else s.TEXT,"c",space)
        room = x-space-s.PAD
        value = query
        while width(value,s.LABEL)>room-s.SEARCH_TEXT-s.FIELD_PAD-s.CARET_W-2:
            value = value[1:]
        hint = "Найти" if self.compact else "Найти в тексте"
        assert room>s.SEARCH_TEXT+s.FIELD_PAD+s.CARET_W+2
        self.field(s.PAD,cy,room,value if query else hint,"focus",
                   search=True,placeholder=not query)
        return y+s.SEARCH_H

    def footer(self,line,total,find,partial,menu):
        s = self.v
        y = self.h-s.FOOT_H
        cy = y+s.FOOT_H//2
        self.box(0,y,self.w,s.FOOT_H,s.BAR)
        self.box(0,y,self.w,s.RULE,s.LINE)
        status = f"Строка {line} из {total}"
        end = self.w-s.PAD
        if partial and not self.compact:
            status += " прочитанных"
        start = s.PAD+self.text(s.PAD,cy,status,s.LABEL,s.FG)+s.GROUP_GAP
        if partial:
            message = next(msg for msg in ("Файл слишком большой. Показано только начало.",
                                           "Показано только начало файла","Только начало")
                           if width(msg,s.BODY)+s.NOTICE_ICON+s.NOTICE_GAP<=end-start)
            n = self.text(end,cy,message,s.BODY,s.TEXT,"r",end-start-s.NOTICE_ICON-s.NOTICE_GAP)
            self.icon("warning",end-n-s.NOTICE_GAP-s.NOTICE_ICON//2,cy,s.NOTICE_ICON,s.WARNING)
            return
        if menu:
            keys = [("Esc","Отмена"),("Enter","Выбрать"),("↑ ↓","Кодировка")]
        elif find is not None:
            keys = [("Esc","Закрыть поиск")]
            if find:
                keys += [("Enter","Дальше"),("Shift+Enter","Назад")]
        else:
            keys = [("Ctrl+F","Поиск"),("PgUp  PgDn","По странице"),("↑ ↓","По строке")]
        for k,title in keys:
            length = width(k,s.KEY_FONT)+2*s.KEY_PAD+s.KEY_LABEL+width(title,s.KEY_FONT)
            if end-length<start:
                break
            end = self.key(end,cy,k,title)

    def scroll_bar(self,x,y,h,visible,total,first,horizontal=False):
        s = self.v
        if total<=visible:
            return
        def piece(offset,size,col):
            w = s.SCROLL_W
            area = (x+offset,y-w//2,size,w) if horizontal else (x-w//2,y+offset,w,size)
            self.box(*area,col,w//2)
        grip = min(h,max(s.SCROLL_MIN_H,(h*visible+total//2)//total))
        top = ((h-grip)*first+(total-visible)//2)//(total-visible)
        assert 0<=top<=h-grip
        piece(0,h,s.SCROLL_BASE)
        piece(top,grip,s.SCROLL_GRIP)

    def paragraph(self,x,cy,text,n,marks,current):
        """Сначала подложки, потом текст. Границы считаем от общего начала строки."""
        s = self.v
        height = getattr(s,f"LINE_{n}")
        pos = 0
        for begin,end,index in marks:
            a = x+width(text[:begin],n)
            b = x+width(text[:end],n)
            if begin and text[begin-1]==" ":
                a -= s.HIT_PAD
            if end<len(text) and text[end]==" ":
                b += s.HIT_PAD
            chosen = index==current
            self.box(a,cy-height//2,b-a,height,s.CURRENT_BG if chosen else s.HIT_BG,s.HIT_R)
            if not chosen:
                self.box(a,cy+height//2-s.HIT_LINE,b-a,s.HIT_LINE,s.HIT_MARK)
            else:
                self.text(x+width(text[:pos],n),cy,text[pos:begin],n,s.FG)
                self.text(x+width(text[:begin],n),cy,text[begin:end],n,s.CURRENT_FG)
                pos = end
        self.text(x+width(text[:pos],n),cy,text[pos:],n,s.FG)

    def document(self,lines=LOG,first=6,name="Журнал смотрителя.txt",wrap=True,large=False,
                 code="UTF-8",menu=None,query=None,current=1,partial=False,offset=0):
        self.frame()
        s = self.v
        lines = [row.expandtabs(s.TAB_SPACES) for row in lines]
        n,step = (s.TITLE,s.STEP_LARGE) if large else (s.LABEL,s.STEP)
        gutter = max(s.GUTTER_MIN,width(str(len(lines)),s.BODY)+2*s.GUTTER_PAD)
        left = gutter+s.TEXT_LEFT
        room = self.w-left-s.TEXT_RIGHT
        anchor = self.header(name,code,wrap,large,query is not None,menu is not None)
        rows,hits = layout(lines,n,room,wrap,query)
        y = s.HEAD_H if query is None else self.search_row(query,current,len(hits))
        h = self.h-y-s.FOOT_H
        self.box(0,y,self.w,h,s.PAPER)
        self.box(0,y,gutter,h,s.BAR)
        self.box(gutter-s.RULE,y,s.RULE,h,s.LINE)
        longest = max(width(row,n) for row in lines)
        overflow = not wrap and longest>room
        if overflow:
            h -= s.SCROLL_HIT
            offset = min(offset,longest-room)
        visible = (h-2*s.TEXT_PAD_Y)//step
        assert visible>0
        start = next(i for i,item in enumerate(rows) if item[0]==first)
        if hits:
            target,pos,finish = hits[current-1]
            j = next(i for i,(line,a,b) in enumerate(rows) if line==target and a<=pos<=b)
            if not start<=j<start+visible:
                start = max(0,j-visible//2)
            if overflow:
                row = lines[target-1]
                u,v = width(row[:pos],n),width(row[:finish],n)
                if u<offset or v>offset+room:
                    offset = max(0,min(u,longest-room))
        if overflow:
            self.scroll_bar(left,y+h+s.SCROLL_RIGHT,room,room,longest,offset,True)
        start = max(0,min(start,len(rows)-visible))
        self.footer(rows[start][0],len(lines),len(hits) if query is not None else None,partial,menu)
        self.scroll_bar(self.w-s.SCROLL_RIGHT,y+s.SCROLL_GAP,h-2*s.SCROLL_GAP,
                        visible,len(rows),start)
        top = y+(h-visible*step)//2
        for i,(number,a,b) in enumerate(rows[start:start+visible]):
            cy = top+i*step+step//2
            row = lines[number-1]
            if not a:
                self.text(gutter-s.GUTTER_PAD,cy,str(number),s.BODY,s.NOTE,"r",gutter-s.GUTTER_PAD)
            if not wrap:
                while a<b and width(row[:a],n)<offset:
                    a += 1
                while b>a and width(row[:b],n)>offset+room:
                    b -= 1
            x = left if wrap else left+width(row[:a],n)-offset
            if b<=a:
                continue
            marks = [(max(a,u)-a,min(b,v)-a,j) for j,(k,u,v) in enumerate(hits,1)
                     if number==k and a<v and b>u]
            assert x+width(row[a:b],n)<=left+room+1
            self.paragraph(x,cy,row[a:b],n,marks,current)
        if menu:
            self.list(anchor,[Row(label,now=label==code) for label in ENCODINGS],
                      hot=ENCODINGS.index(menu))

    def message(self,kind,name):
        self.frame()
        s = self.v
        error = kind=="error"
        x,y = self.w//2,self.h//2
        symbol,title,tint = {
            "loading":("clock","Читаем файл…",s.FOCUS),
            "empty":("text","Файл пуст",s.DOCUMENT),
            "error":("warning","Не удалось прочитать файл",s.ALERT)
        }[kind]
        origin = y-s.ERROR_SHIFT if error else y
        self.icon(symbol,x,origin+s.STATE_ICON_DY,s.STATE_ICON,tint)
        room = min(self.w-2*s.PAD,s.STATE_NAME_W)
        self.text(x,origin+s.STATE_TITLE_DY,title,s.TITLE,s.FG,"c",room)
        self.text(x,origin+s.STATE_NAME_DY,filename(name,room,s.LABEL),s.LABEL,s.TEXT,"c",room)
        if error:
            self.text(x,y+s.ERROR_DETAIL_DY,"Проверьте, подключён ли диск и цел ли файл.",
                      s.LABEL,s.TEXT,"c",room)
            self.tool(x-s.RETRY_W//2,y+s.RETRY_DY,s.RETRY_W,"restart","Повторить","focus",main=True)


def layout(lines,n,room,wrap,query):
    """У отрезков и совпадений одни координаты в строке файла, до переноса."""
    rows,hits = [],[]
    for number,row in enumerate(lines,1):
        if query:
            pos = 0
            while (a:=row.lower().find(query.lower(),pos))>=0:
                pos = a+len(query)
                hits.append((number,a,pos))
        a = 0
        while wrap and width(row[a:],n)>room:
            b = a+1
            while b<len(row) and width(row[a:b+1],n)<=room:
                b += 1
            gap = row.rfind(" ",a+1,b+1)
            if gap>a:
                b = gap
            rows.append((number,a,b))
            a = b
            if row[a]==" ":
                a += 1
        rows.append((number,a,len(row)))
    return rows,hits


def check_limits():
    """Проверка мест, где меняется компоновка, и крайних размеров данных."""
    assert contain(800,450,17,21)==(17,21)
    assert contain(800,450,1,10000)==(1,450)
    assert contain(800,450,10000,1)==(800,1)
    assert contain(800,450,1920,1080)==(800,450)
    assert filename("Заметки.txt",180,18)=="Заметки.txt"
    name = "Записи за несколько лет с острова у маяка 2026.txt"
    assert filename(name,180,18).endswith("…2026.txt")
    lines = ["", "Ш"*160, "Свет маяка", "Корабль\tс парусом"]
    rows,hits = layout([row.expandtabs(4) for row in lines],18,114,True,"МАЯК")
    assert hits==[(3,5,9)] and len(rows)>len(lines)
    for percent in (100,95,90):
        rule = config(percent,"os_viewer.h","OS_VIEWER_")
        for size in (None,(rule.MIN_W,rule.MIN_H)):
            c = Viewer(percent,False,size)
            c.picture(full=True,small=True)
            if size is None:
                wide = c.pic.tobytes()
            else:
                assert c.pic.tobytes()==wide
        for w in (rule.MIN_W,rule.COMPACT_W-1,rule.COMPACT_W):
            c = Viewer(percent,True,(w,rule.MIN_H))
            c.frame()
            h = rule.FILE_H+rule.ACTIONS_H if c.compact else rule.BAR_H
            c.bar(c.h-h,name,"4294967295 × 4294967295   ·   999,9 МБ",4294967295,4294967295,False,"")
            c.footer(4294967295,4294967295,None,True,False)
            c.search_row("Очень длинная строка с пробелами и числами 1234567890",4294967295,4294967295)
            c.search_row("",0,0)
            for enc in ENCODINGS:
                c = Viewer(percent,False,(w,rule.MIN_H))
                c.document(lines,1,name,large=True,code=enc,menu="KOI8-R")
            c = Viewer(percent,False,(w,rule.MIN_H))
            c.document(lines,1,name,wrap=False,query="корабль",partial=True)
            c = Viewer(percent,False,(w,rule.MIN_H))
            c.message("error",name)


def render():
    OUT.mkdir(exist_ok=True)
    check_limits()
    # Многократно повторяющиеся записи нужны для проверки бегунка и счётчика.
    log = ["Дневник наблюдений   ·   Северная бухта",""]
    weather = (("северный",4,12,"В заливе слабое волнение. Дальний берег виден хорошо."),
               ("северо-западный",6,13,"Над мысом облачно. У берега поднялась волна."),
               ("западный",5,15,"На воде солнечные блики. В устье реки показались утки."),
               ("западный",2,14,"Облака ушли за перевал. В бухте тихо."))
    for i in range(1024):
        wind,speed,temp,note = weather[i%len(weather)]
        log.extend((f"Наблюдение № {i+1}   ·   {(6+i*2)%24:02}:00",
                    f"Ветер {wind}, {speed} м/с. Температура воздуха +{temp} °C.",note,""))
    for percent in (100,95,90):
        for light in (False,True):
            suffix = ("_light" if light else "")+("" if percent==100 else f"_{percent}")
            def sample(kind,method,*args,size=None,**kwargs):
                c = Viewer(percent,light,size)
                getattr(c,method)(*args,**kwargs)
                if percent==100 or kind in ("picture","text"):
                    file = OUT/f"viewer_{kind}{suffix}.png"
                    c.save(file)
                    print(file.name)
            sample("picture","picture",state="focus" if percent==90 else "")
            sample("fullscreen","picture",full=True,state="hover")
            if not light:
                sample("clean","picture",full=True,show=False)
            sample("small","picture",size=(520,380),small=True)
            sample("text","document",large=percent==90)
            sample("search","document",query="маяк",current=2)
            sample("encoding","document",menu="CP1251")
            sample("not_found","document",query="капитан")
            sample("narrow","document",first=12,size=(600,432),query="маяк",
                   name="Журнал смотрителя северного маяка за сентябрь 2026.txt")
            sample("partial","document",log,1,"Наблюдения.log",partial=True)
            sample("nowrap","document",wrap=False,first=21)
            sample("error","message","error","Маяк на рассвете.png")
            sample("loading","message","loading","Журнал смотрителя.txt")
            sample("empty","message","empty","Заметки.txt")


if __name__=="__main__":
    render()
