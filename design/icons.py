"""Заливки 24×24 для ОС. Сборка C, проверка штатным конвертером и лист 1:1."""
from pathlib import Path
import math
import os
import re
import runpy
from functools import lru_cache

TEMP = Path(r"E:\zx\cache\tmp\codex_settings")
os.environ["TMP"] = os.environ["TEMP"] = os.environ["TMPDIR"] = str(TEMP)

import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent
OLD = ROOT / "commander"
# Liberation Sans нужен только подписям на листах; в репозитории файла шрифта нет
FONT = Path(os.environ.get("LIBERATION_SANS", r"E:\zx\Tang Nano 20k VDAC\VDAC4-esp32-s31\demo\os2d\fonts\LiberationSans-Regular.ttf"))
OUT = ROOT / "previews"
EXPORT = ROOT / "export"
theme = (OLD / "cmd_theme.h").read_text(encoding="utf-8")
COLORS = {name: (int(d, 16), int(l, 16)) for name, d, l in re.findall(
    r"cmd_argb_(\w+)\[\] = \{ (0x\w+)u, (0x\w+)u \}", theme)}
OPS = ["MOVE", "LINE", "QUAD", "CUBIC", "CLOSE"]
SIZES = (20, 24, 28, 48)


def xy(x, y, r, a):
    return x + r*math.cos(math.radians(a)), y + r*math.sin(math.radians(a))


def arc(x, y, r, a, b, first=True):
    """Делим дугу на углы до 90°. У соседних кубических кривых общая касательная."""
    n = math.ceil(abs(b-a)/90)
    step = (b-a)/n
    h = r*4/3*math.tan(math.radians(step)/4)
    part = [(0, *xy(x, y, r, a))] if first else []
    for i in range(n):
        p, q = a+step*i, a+step*(i+1)
        u, v = xy(x, y, r, p), xy(x, y, r, q)
        part.append((3, *xy(*u, h, p+90), *xy(*v, h, q-90), *v))
    return part


def rect(x, y, w, h, r=0):
    r = min(r, w/2, h/2)
    if not r:
        return [(0,x,y), (1,x+w,y), (1,x+w,y+h), (1,x,y+h), (4,)]
    s = []
    for i, (cx, cy) in enumerate(((x+r,y+r), (x+w-r,y+r), (x+w-r,y+h-r), (x+r,y+h-r))):
        a = i*90+180
        u, v = xy(cx, cy, r, a)
        if not s or math.dist(s[-1][-2:], (u,v)) > .0001:
            s.append((int(bool(s)), u, v))
        s.extend(arc(cx, cy, r, a, a+90, False))
    return s + [(4,)]


def frame(x, y, w, h, r=3, t=2):
    return rect(x,y,w,h,r) + rect(x+t,y+t,w-2*t,h-2*t,max(0,r-t))


def disk(x, y, r):
    return arc(x,y,r,0,360) + [(4,)]


def band(x, y, r, a, b, t=2):
    """Открытая часть кольца с двумя круглыми торцами, обход по часовой."""
    return (arc(x,y,r+t/2,a,b) + arc(*xy(x,y,r,b),t/2,b,b+180,False)
            + arc(x,y,r-t/2,b,a,False) + arc(*xy(x,y,r,a),t/2,a+180,a+360,False) + [(4,)])


def stroke(*points, t=2):
    """Для отрезков с общей вершиной берётся сумма обходов, без дыр на стыках."""
    result = []
    for (x,y),(u,v) in zip(points,points[1:]):
        a = math.degrees(math.atan2(v-y,u-x))
        result += [(0,*xy(x,y,t/2,a-90)), (1,*xy(u,v,t/2,a-90))]
        result += arc(u,v,t/2,a-90,a+90,False)
        result += [(1,*xy(x,y,t/2,a+90))]
        result += arc(x,y,t/2,a+90,a+270,False) + [(4,)]
    return result


def outline(s):
    """Короткая запись силуэта. После M пары без буквы означают прямые."""
    words = iter(s.split())
    path = []
    for token in words:
        if token in ("M","L","Q","C"):
            op = "MLQC".index(token)
            path.append((op, *(float(next(words)) for _ in range((2,2,4,6)[op]))))
        else:
            path.append((1,float(token),float(next(words))))
    return path + [(4,)]


def cog():
    # Впадины, короткие скосы и вершины образуют один наружный контур.
    # Малое кольцо в центре отделено от впадин просветом почти в две клетки.
    path = []
    for a in range(0,360,45):
        def p(angle, radius):
            return xy(12,12,radius,angle+a)
        path.extend([(1 if a else 0,*p(-16,8.35)), (1,*p(-12,10.05)),
                     (2,*p(-11,10.9),*p(-6,10.9)), (1,*p(6,10.9)),
                     (2,*p(11,10.9),*p(12,10.05)), (1,*p(16,8.35)),
                     (2,*p(22.5,8.1),*p(29,8.35))])
    return path + [(4,)] + disk(12,12,6.35) + disk(12,12,4.35) + disk(12,12,2.4)


def drawings():
    # У каждой записи первая краска заменяема. Третий параметр части включает
    # нечётную заливку, например для двух вложенных прямоугольников рамки.
    icons = {}

    def add(name, title, *parts):
        icons[name] = title, [(ops, col, bool(opt and opt[0])) for col,ops,*opt in parts]

    add("monitor", "Монитор", ("blue",frame(1,3,22,15),1),
        ("blue",rect(11,17,2,4)+rect(6.5,20,11,2,1)))
    add("keyboard", "Клавиатура", ("accent",frame(1,4,22,16,3),1),
        ("accent",sum((rect(x,y,2,2,.48) for y in (8,11.5) for x in (5,9,13,17)),[])
         +rect(7,15,10,1.8,.9)))
    add("mouse", "Мышь", ("pink",frame(4,1,16,22,8),1), ("pink",rect(10.85,5,2.3,5,1.15)))
    add("bluetooth", "Bluetooth", ("blue",stroke((5.5,6),(18,17),(11,22),(11,2),(18,7),(5.5,18),t=2.15)))
    add("clock", "Часы", ("blue",disk(12,12,10.5)+disk(12,12,8.5),1),
        ("blue",stroke((12,6.6),(12,12),(16,14.4))))
    add("calendar", "Календарь", ("yellow",frame(2,4,20,18),1),
        ("yellow",rect(3,9,18,2)+rect(6,1.5,2,6,1)+rect(16,1.5,2,6,1)
         +rect(6,13,3,2,.45)+rect(6,16.5,3,2,.45)+rect(10.5,13,3,2,.45)
         +rect(10.5,16.5,3,2,.45)), ("red",rect(15,13,3.2,5.5,.75)))
    # Наклон оси отличает земной шар от сетевого диска Commander.
    def tilt(path):
        c, s = math.cos(.39), math.sin(.39)
        return [(op, *(k for x,y in zip(pts[::2],pts[1::2])
                       for k in (12+c*(x-12)-s*(y-12),12+s*(x-12)+c*(y-12))))
                for op,*pts in path]

    meridian = outline("M 12 2 C 19 2 19 22 12 22 C 5 22 5 2 12 2")
    cut = outline("M 12 3.2 C 16.4 3.2 16.4 20.8 12 20.8 C 7.6 20.8 7.6 3.2 12 3.2")
    add("globe","Язык и интернет", ("blue",disk(12,12,10.5)+disk(12,12,8.5),1),
        ("blue",tilt(meridian+cut),1), ("blue",tilt(rect(2.6,11.05,18.8,1.9))))
    shield = outline("M 12 1 Q 16 3.6 21 4.5 21 11 Q 21 18.6 12 23 Q 3 18.6 3 11 3 4.5")
    inset = outline("M 12 3.35 Q 15 5.2 19 6.1 19 11 Q 19 17.1 12 20.7 Q 5 17.1 5 11 5 6.1")
    add("shield","Защита", ("green",shield+inset,1), ("green",stroke((8.5,11.8),(11,14.3),(16,9.3))))
    add("update","Обновление", ("green",stroke((12,2.8),(12,15),t=2.3)
        +stroke((6.7,10),(12,15.3),(17.3,10),t=2.3)
        +outline("M 2 16 C 2 14.6 4 14.6 4 16 4 18 Q 4 19.5 5.5 19.5 18.5 19.5 Q 20 19.5 20 18 20 16 C 20 14.6 22 14.6 22 16 22 18 Q 22 21.5 18.5 21.5 5.5 21.5 Q 2 21.5 2 18")))
    add("apps","Приложения", ("accent",frame(2,2,8.5,8.5,2.4)+frame(2,13.5,8.5,8.5,2.4)
        +frame(13.5,13.5,8.5,8.5,2.4),1), ("pink",rect(13.5,2,8.5,8.5,2.4)))
    add("desktop","Рабочий стол", ("blue",frame(1,3,22,18),1),
        ("blue",rect(2,14,20,2)+rect(5,7,4,4,1)))
    add("gear","Настройки", ("accent",cog(),1))
    add("headphones","Наушники", ("pink",band(12,12,9.5,180,360,2.1)
        +rect(1.45,12,2.1,5)+rect(20.45,12,2.1,5)),
        ("pink",rect(1.45,12,6.5,9,2.65)+rect(16.05,12,6.5,9,2.65)))
    add("phone","Телефон", ("blue",frame(5,1,14,22,3.5),1),
        ("blue",rect(9.5,17.5,5,1.8,.9)+rect(10,2,4,2,1)))
    add("computer","Компьютер", ("soft",frame(1,6,13,12,2.5)+frame(15.5,2,7.5,20,2.2),1),
        ("soft",rect(6.5,17,2,4)+rect(3.5,20,8,2,1)+rect(17,7,4.5,1.8)),
        ("green",disk(19.25,17.2,1.2)))
    tube = outline("M 8 4.8 C 8 0 16 0 16 4.8 16 13 C 20.2 16.5 18 23 12 23 C 6 23 3.8 16.5 8 13")
    inner = outline("M 10 4.8 C 10 2.2 14 2.2 14 4.8 14 14 C 18 16.6 15.6 21 12 21 C 8.4 21 6 16.6 10 14")
    add("thermometer","Температура", ("soft",tube+inner,1),
        ("red",rect(11,8,2,10,1)+disk(12,17.2,2.45)))
    add("battery","Заряд", ("green",frame(1,5,19,14),1),
        ("green",rect(21,9,2,6,1)+rect(5,9,9,6,.9)))
    add("router","Роутер", ("blue",frame(1,11,22,10,2.8),1),
        ("blue",stroke((5,12),(3,3))+stroke((19,12),(21,3))+rect(5,15,5,2,1)),
        ("green",disk(14.5,16,1.15)+disk(18,16,1.15)))
    # Две параллельные дороги связаны узлом в центре. Начало круглое,
    # выход со стрелкой. Участки не заходят в просвет узла.
    add("proxy","Прокси-сервер", ("accent",
        outline("M 4 16 9 16 Q 11 16 11 14 13 14 Q 13 18 9 18 4 18")
        +outline("M 11 10 Q 11 6 15 6 21 6 21 8 15 8 Q 13 8 13 10")
        +disk(4,17,2.7)+stroke((18,3.5),(21.5,7),(18,10.5))),
        ("accent",frame(8,8,8,8,2.3),1))
    folder = outline("M 2 13 2 6 Q 2 3 5 3 9 3 12 6 19 6 Q 22 6 22 9 22 13 Q 22 16 19 16 5 16 Q 2 16 2 13")
    hole = outline("M 4 13 4 6 Q 4 5 5 5 8.2 5 11.2 8 19 8 Q 20 8 20 9 20 13 Q 20 14 19 14 5 14 Q 4 14 4 13")
    add("share","Общие папки", ("yellow",folder+hole,1),
        ("yellow",rect(11,15,2,6)+rect(3,19,18,2,1)+disk(4,20,2)+disk(20,20,2)+disk(12,20,2)))
    add("power","Питание", ("red",band(12,12.7,9,303,597,2.35)+rect(10.8,1,2.4,11,1.2)))
    add("widget","Виджет", ("accent",frame(1,3,22,18),1),
        ("accent",disk(7.5,12,2.65)+rect(12,9,7,2,1)+rect(12,13,5,2,1)))
    # Разрыв кольца оставляет просвет с обеих сторон рычага даже в 20 точках.
    arm = (arc(16,17.4,2.1,-46,170) + [(1,13,13.1)]
           + arc(13.6,13,.6,170,314,False) + [(4,)] + disk(16,17.4,.95))
    add("hdd","Жёсткий диск", ("soft",frame(2.5,1,19,22,3)+arm,1),
        ("blue",band(12,10.2,4.75,106,365)+disk(12,10.2,1.5)))
    return icons


def save(name, lines):
    (EXPORT / name).write_text("\n".join(lines)+"\n", encoding="utf-8", newline="\n")


def number(x):
    return str(round(float(x), 5))+"f"


def export(icons):
    # Если комплект лежит отдельно, достаточно двух файлов os_icons.*.
    # При совместной сборке используем прямо определения Commander.
    base = (OLD/"cmd_icons.h").read_text(encoding="utf-8")
    types = base[base.index("#include <stdint.h>"):base.index("} cmd_icon_t;")+13].strip()
    h = ['''/* Создано icons.py. Заливки идут по порядку. Масштаб равен размеру / grid.
 * В совместной сборке добавьте каталог Commander/ui_design/export в путь заголовков. */
#ifndef OS_ICONS_H
#define OS_ICONS_H

#if defined(__has_include)
#  if __has_include("cmd_icons.h")
#    include "cmd_icons.h"
#  endif
#endif
#ifndef CMD_ICONS_H''', types, "#endif\n", "typedef enum {"]
    c = ['/* Создано icons.py. Все подконтуры одной части заполняются вместе. */',
         '#include "os_icons.h"\n']
    rows = []
    for idx,(key,(title,parts)) in enumerate(icons.items()):
        h.append(f"    OS_ICON_{key.upper()} = {idx},  /* {title} */")
        body = []
        for j,(ops,col,odd) in enumerate(parts):
            path = f"path_{key}_{j}"
            c.append("static const cmd_icon_cmd_t "+path+"[] = {")
            for cmd,*pts in ops:
                assert len(pts) == [2,2,4,6,0][cmd]
                assert all(0 <= round(x,5) <= 24 for x in pts), (key,cmd,pts)
                coords = ", ".join(map(number,pts+[0]*(6-len(pts))))
                c.append(f"    {{ CMD_PATH_{OPS[cmd]}, {coords} }},")
            c.append("};")
            a,b = COLORS[col]
            tint = int(col == parts[0][1])
            rule = "EVEN_ODD" if odd else "NONZERO"
            body.append(f"    {{ {path}, {len(ops)}, CMD_FILL_{rule}, {tint}, 0x{a:08X}u, 0x{b:08X}u }},")
        c.extend(["static const cmd_icon_part_t parts_"+key+"[] = {", *body, "};\n"])
        rows.append(f"    [OS_ICON_{key.upper()}] = {{ parts_{key}, {len(parts)}, 24 }},")
    save("os_icons.h",h+["    OS_ICON_COUNT", "} os_icon_id_t;\n",
                         "extern const cmd_icon_t os_icons[OS_ICON_COUNT];\n", "#endif /* OS_ICONS_H */"])
    save("os_icons.c",c+["const cmd_icon_t os_icons[OS_ICON_COUNT] = {",*rows,"};"])


def load():
    """Проверяем экспорт через read() и весь набор через load(). Файлы ОС не создаём."""
    src = ROOT.parent/"os/tools/icons.py"
    converter = runpy.run_path(str(src))
    reader = converter["load"]
    text = (EXPORT/"os_icons.c").read_text(encoding="utf-8")
    if "read" in converter:
        parsed = reader()
        own = converter["read"](text)
    else:
        # Старый конвертер знает только cmd_icons.c. Даём ему в памяти
        # две таблицы подряд, сохраняя исходные стрелки right и down.
        class Tables:
            def __truediv__(self, path):
                assert path == "cmd_icons.c"
                return self

            def read_text(self, encoding):
                return (OLD/"cmd_icons.c").read_text(encoding=encoding)+"\n"+text

        before = reader()
        reader.__globals__["DESIGN"] = Tables()
        parsed = reader()
        assert before.items() <= parsed.items()
        own = {name:parts for name,parts in parsed.items() if name not in before}
    original = drawings()
    assert own.keys() == original.keys() and len(original) == 23 and own.items() <= parsed.items()
    for key,(_,parts) in original.items():
        assert 1 <= len(parsed[key]) == len(parts) <= 3
        for (nums,holes,d,l,tint),(ops,col,rule) in zip(parsed[key],parts):
            assert len(nums) <= 4096 and (holes,d,l,tint) == (rule,*COLORS[col],col==parts[0][1])
            assert nums == [n for op,*pts in ops if op != 4 for n in
                            [op, *(round(round(x,5)*64) for x in pts)]]
    return parsed


def flatten(nums, size):
    """Как на стороне ОС, округляем вершины из 1/64 клетки до 1/16 точки."""
    p = iter(nums)
    pts = []
    for op in p:
        q = [(((next(p)*size+48)//96)/16,((next(p)*size+48)//96)/16)
             for _ in range((1,1,2,3)[op])]
        if op == 0:
            if pts:
                yield pts
            pts = q
        elif op == 1:
            pts += q
        else:
            start = [pts[-1],*q]
            for i in range(1,17):
                v = start
                t = i/16
                while len(v)>1:
                    v = [(x+t*(u-x),y+t*(w-y)) for (x,y),(u,w) in zip(v,v[1:])]
                pts.append(v[0])
    if pts:
        yield pts


@lru_cache(None)
def coverage(numbers, odd, size):
    # Покрытие пикселя по 12×12 пробам. Для каждого ребра меняем число
    # пересечений в соответствующих строках. Горизонтальные рёбра пропускаем.
    n = 12
    side = size*n
    diffs = np.zeros((side,side+1),np.int16)
    for poly in flatten(numbers,size):
        for (x,y),(u,v) in zip(poly,poly[1:]+poly[:1]):
            if y == v:
                continue
            ix = np.arange(math.ceil(n*min(y,v)-.5),math.ceil(n*max(y,v)-.5))
            xx = np.ceil(n*x+(ix+.5-n*y)*(u-x)/(v-y)-.5).astype(int)
            diffs[ix,xx] += 1 if y < v else -1
    val = diffs.cumsum(axis=1)[:,:side]
    mask = val % 2 if odd else val != 0
    data = np.rint(mask.reshape(size,n,size,n).mean(axis=(1,3))*255).astype("uint8")
    assert data.max() > 0
    return Image.fromarray(data)


def rgb(key, light):
    v = COLORS[key][light] if isinstance(key,str) else key
    return v>>16 & 255, v>>8 & 255, v & 255


def channel(bits):
    # Округление на записи в RGB565. На чтении копируем старшие биты вниз.
    value = (np.arange(256)*((1<<bits)-1)+127)//255
    return ((value<<(8-bits)) | (value>>(bits*2-8))).tolist()


RGB565 = channel(5)+channel(6)+channel(5)


def icon(pic, library, key, cx, cy, n, light, tint=None):
    for nums,holes,d,l,can_tint in library[key]:
        mask = coverage(tuple(nums),holes,n)
        col = tint if tint is not None and can_tint else (d,l)[light]
        pic.paste(rgb(col,light),(cx-n//2,cy-n//2),mask)


@lru_cache(None)
def font(size):
    assert size in (14,16,18,24)
    return ImageFont.truetype(str(FONT),size,layout_engine=ImageFont.Layout.BASIC)


def sheet(icons, library):
    # По одной строке на знак, одинаковый порядок столбцов в обеих темах.
    w, h = 752, 66
    keys = list(icons)
    mid = len(keys)//2
    columns = (keys[:mid],keys[mid:])
    pic = Image.new("RGB",(2*w+60,144+len(columns[1])*h),rgb("bg",0))
    draw = ImageDraw.Draw(pic)
    def label(x,y,s,c="ink",n=16,light=0,anchor="ls"):
        draw.text((x,y),s,font=font(n),fill=rgb(c,light),anchor=anchor)
    icon(pic,library,"gear",37,33,28,0)
    label(64,41,"Настройки",n=24)
    label(214,40,f"Значки ОС   /   {len(icons)}","dim",18)
    label(pic.width-20,39,"Сетка 24 × 24     ·     Масштаб 1 : 1","soft",16,anchor="rs")
    for group,column in enumerate(columns):
        x = 20 + group*(w+20)
        bottom = 124+len(column)*h-1
        for dx,width,c,light,title in [(0,208,"head",0,"Значок"),(208,272,"panel",0,"Тёмная тема"),
                                       (480,272,"panel",1,"Светлая тема")]:
            draw.rounded_rectangle((x+dx,68,x+dx+width-1,bottom),14,rgb(c,light))
            draw.rectangle((x+max(dx,14),68,x+min(dx+width,w-14)-1,bottom),rgb(c,light))
            label(x+dx+18,94,title,"accent" if dx else "soft",18,light)
            if dx:
                for k,s in enumerate(SIZES):
                    label(x+dx+34+k*66,116,str(s),"dim",14,light,"ms")
        for i,key in enumerate(column):
            y = 124+i*h
            for light in (0,1):
                u = x+208+light*272
                draw.line((x if not light else u,y,u+271,y),rgb("line",light))
                for k,s in enumerate(SIZES):
                    icon(pic,library,key,u+34+66*k,y+h//2,s,light)
            label(x+18,y+28,key,n=18)
            label(x+18,y+50,icons[key][0],"dim")
    pic.point(RGB565).save(OUT/"icons.png")


if __name__ == "__main__":
    EXPORT.mkdir(exist_ok=True)
    OUT.mkdir(exist_ok=True)
    variants = drawings()
    export(variants)
    data = load()
    sheet(variants,data)
    print("Значков:",len(variants),"частей:",sum(len(data[k]) for k in variants),
          "максимум чисел:",max(len(p[0]) for k in variants for p in data[k]),
          "команд:",sum(len(p[0]) for _,parts in variants.values() for p in parts))
