"""Программы OS31 и Evo. Исходник атласа и контрольные кадры 1:1."""
import os
import runpy
import sys
from functools import lru_cache

sys.dont_write_bytecode = True
if __name__ == "__main__":
    for key in ("TMP", "TEMP", "TMPDIR"):
        os.environ[key] = "E:/zx/cache/tmp/codex_icons/tmp"

from render import Canvas, ROOT, OUT, width, icons, rounded
from icons import rect, disk, outline, xy
from PIL import Image, ImageDraw
import numpy as np

SIZES = (48, 44, 38, 32, 28, 24, 20, 16)
CATEGORIES = ("games", "media", "pictures", "internet", "documents", "tools", "demo", "other")
NATIVE = ("files", "settings", "console", "music", "viewer", "texts")
NAMES = tuple(prefix+cat for prefix in ("app_", "evo_") for cat in CATEGORIES) + tuple(
    "app_"+app for app in NATIVE) + ("os31_set", "evo_set")
TONES = dict(zip(CATEGORIES+NATIVE+("set",),
                 ("green","pink","yellow","blue","accent","yellow","pink","blue",
                  "yellow","accent","green","pink","blue","accent","accent")))
FILE = ROOT/"export/app_icons.c"


def mark(kind, small):
    # Отрицательный рисунок вокруг (12,12). Подконтуры внутри него
    # возвращают материал корпуса, в том числе при единственной краске.
    if kind == "games":
        pad = outline("M 8 7.5 16 7.5 Q 18 7.5 18.6 10 L 19.6 14.6 "
                      "C 20.2 17.6 17.6 18.3 16 16.8 L 14 15 10 15 8 16.8 "
                      "C 6.4 18.3 3.8 17.6 4.4 14.6 L 5.4 10 Q 6 7.5 8 7.5")
        cross = outline("M 8 9 10 9 10 10.6 11.6 10.6 11.6 12.4 10 12.4 "
                        "10 14 8 14 8 12.4 6.4 12.4 6.4 10.6 8 10.6")
        buttons = disk(15.7,11.4,1.55) if small else disk(14.25,12.25,1)+disk(16.65,10.5,1)
        return pad+cross+buttons
    if kind == "media":
        return sum((rect(x-1.5,12-h/2,3,h,1.35) for x,h in ((7.3,6.6),(12,12),(16.7,9))),[])
    if kind == "pictures":
        return (disk(8.7,9,2.1) +
                outline("M 4.8 16 8.3 12.7 Q 8.9 12 9.6 12.7 L 11 14 "
                        "14.5 9.5 Q 15.3 8.4 16.1 9.6 L 19.2 15.9 Q 19.7 17 18.5 17 "
                        "5.5 17 Q 4 17 4.8 16"))
    if kind == "internet":
        # Меридианы и экватор. На малом размере оставляем один меридиан.
        globe = disk(12,12,6)
        for sx in (-1,1):
            for sy in (-1,1):
                q = (outline("M 1 1 4.2 1 Q 3.6 3.6 1 4.2") if small else
                     outline("M 2.85 .85 4.55 .85 Q 4.1 3.1 2.25 4.05 Q 2.8 2.7 2.85 .85")+
                     outline("M -1.18 .85 1.18 .85 Q 1.05 3.65 0 4.83 Q -1.05 3.65 -1.18 .85")
                     *int(sx==1))
                globe += [(op,*(12+v*(sy if i%2 else sx) for i,v in enumerate(pts))) for op,*pts in q]
        return globe
    if kind == "documents":
        return sum((rect(6,y,w,2.5,1.2) for y,w in ((6.5,12),(10.75,12),(15,8))),[])
    if kind == "tools":
        return outline("M 14.8 6.3 Q 10 5.6 9.5 10.4 L 5.4 14.4 C 3.1 17.2 6.7 20.25 9.1 18 "
                       "L 13.6 14.2 Q 18.6 14 18 8.8 L 15.5 11.1 13.1 10.8 12.6 8.5")
    if kind == "demo":
        return outline("M 12 5.3 Q 14.3 10.2 19.6 12 Q 14.3 13.8 12 18.7 "
                       "Q 9.7 13.8 4.4 12 Q 9.7 10.2 12 5.3")
    if kind == "other":
        return outline("M 12 5.9 18 9 18 15 12 18.1 6 15 6 9")+disk(12,12,2.3)
    if kind == "files":
        return outline("M 5 8 Q 5 7 6 7 L 10 7 12 9 18 9 Q 19 9 19 10 "
                       "L 19 16 Q 19 17 18 17 L 6 17 Q 5 17 5 16")
    if kind == "settings":
        gear = []
        step = 60 if small else 45
        for a in range(0,360,step):
            for d,r in ((-.36,4.7),(-.21,6.2),(.21,6.2),(.36,4.7)):
                gear.append((int(bool(gear)),*xy(12,12,r,a+d*step)))
        return gear+[(4,)]+disk(12,12,2.4)
    if kind == "console":
        return (outline("M 4.5 8.4 6.95 6 13 12 6.95 18 4.5 15.6 8.1 12")+
                rect(11.7,14.3,7.8,3.3,1))
    if kind == "music":
        return outline("M 9 7 18 5.6 18 14 C 18 17.8 12.2 17.7 12.2 14.8 "
                       "Q 12.2 12.2 15.6 12 L 15.6 9 11.4 9.7 11.4 15.5 "
                       "C 11.4 19.4 5.4 19.3 5.4 16.2 Q 5.4 13.7 9 13.4")
    if kind == "viewer":
        return (outline("M 15.1 12.9 18.1 15.9 Q 19.3 17.1 18.1 18.2 Q 17 19.2 15.9 18 "
                        "L 12.9 15 C 6 18 2.8 8.7 8.5 6.4 C 13.1 4.5 17.2 8.4 15.1 12.9")
                +disk(10.6,10.7,2.6))
    if kind == "texts":
        return outline("M 6 6.8 18 6.8 18 10.7 16 10.7 15.6 9.2 13.5 9.2 "
                       "13.5 15.3 15.2 15.6 15.2 17.5 8.8 17.5 8.8 15.6 10.5 15.3 "
                       "10.5 9.2 8.4 9.2 8 10.7 6 10.7")
    assert kind == "set"
    return sum((rect(x,y,5,4.65,1) for x in (6,13) for y in (6.4,13)),[])


def drawing(name, small):
    branch,kind = name.split("_")
    evo = branch == "evo"
    # Снизу у машины отдельные группы клавиш. У окна сверху строка
    # заголовка с круглым просветом на месте кнопки закрытия.
    if evo:
        body = outline("M 7.1 1.5 16.9 1.5 Q 19.2 1.5 19.7 3.9 L 21.9 15.9 "
                       "Q 22.2 17.5 20.6 17.5 L 3.4 17.5 Q 1.8 17.5 2.1 15.9 "
                       "L 4.3 3.9 Q 4.8 1.5 7.1 1.5")
        rail = rect(1.5,19,4,3.5,1)+rect(7,19,10,3.5,1)+rect(18.5,19,4,3.5,1)
    else:
        body = outline("M 1.5 6.5 22.5 6.5 22.5 19 Q 22.5 22.5 19 22.5 "
                       "L 5 22.5 Q 1.5 22.5 1.5 19")
        rail = outline("M 1.5 5 Q 1.5 1.5 5 1.5 L 19 1.5 Q 22.5 1.5 22.5 5")
        rail += disk(18.8,3.3,1.1)
    dy = -2.5 if evo else 2.5
    # Подгонка площади просвета под ~80 клеток без изменения наружных границ.
    scale = dict(games=.89,internet=.963,documents=1.016,files=.8,other=.925,music=.929,set=.93,
                 settings=1.005,viewer=1.045,texts=1.075,console=1.046,
                 tools=1.025,demo=1.036).get(kind,1)
    if kind == "tools":
        dy -= .5
    sign = [(op,*(12+(v-12)*scale+(dy if i%2 else 0) for i,v in enumerate(pts)))
            for op,*pts in mark(kind,small)]
    return [(body+sign,TONES[kind]),(rail,"soft")]


def export():
    lines = ['/* Создано app_icons.py. Сетка 24. Все части допускают перекраску. */',
             '#include "os_icons.h"', '']
    table, paths = [], {}
    for small in (False,True):
        for name in NAMES:
            if small and not name.endswith(("games","settings","internet")):
                continue
            key = name+("_small" if small else "")
            parts = []
            for j,(ops,tone) in enumerate(drawing(name,small)):
                # Одинаковые пути планки и клавиш храним в C один раз.
                shape = tuple(ops)
                if shape not in paths:
                    paths[shape] = f"path_{key}_{j}"
                    lines.append("static const cmd_icon_cmd_t "+paths[shape]+"[] = {")
                    for op,*v in ops:
                        assert all(0<=round(a,5)<=24 for a in v)
                        coords = ", ".join(map(icons.number,v+[0]*(6-len(v))))
                        lines.append(f"    {{ CMD_PATH_{icons.OPS[op]}, {coords} }},")
                    lines.append("};")
                d,l = icons.COLORS[tone]
                parts.append(f"    {{ {paths[shape]}, {len(ops)}, CMD_FILL_EVEN_ODD, 1, 0x{d:08X}u, 0x{l:08X}u }},")
            lines.extend(["static const cmd_icon_part_t parts_"+key+"[] = {", *parts, "};",""])
            table.append(f"    {{ parts_{key}, {len(parts)}, 24 }},")
    lines.extend(["const cmd_icon_t app_icons[] = {", *table, "};",""])
    FILE.write_text("\n".join(lines),encoding="utf8",newline="\n")
    library.cache_clear()


@lru_cache(None)
def library():
    read = runpy.run_path(str(ROOT.parent/"os/tools/icons.py"))["read"]
    data = read(FILE.read_text(encoding="utf8"))
    assert set(NAMES)<=data.keys()
    for parts in data.values():
        assert 1<=len(parts)<=7 and all(tint and len(path)<=4096 for path,_,_,_,tint in parts)
    return data


def variant(name,n):
    return name+"_small" if n<=20 and name+"_small" in library() else name


def program(c,name,cx,cy,n,tint=None):
    key = variant(name,n)
    icons.icon(c.pic,library(),key,cx+c.ox,cy+c.oy,n,c.light,tint)


def sheet(light):
    c = Canvas(light=light)
    c.pic = Image.new("RGB",(1280,1524),c.color("bg"))
    c.pen = ImageDraw.Draw(c.pic)
    c.text(32,38,"Программы",24)
    for i,caption in enumerate(("Диск подключён","Диск извлечён")):
        x = 262+510*i
        c.text(x-24,38,caption,18,"accent")
        for j,n in enumerate(SIZES):
            c.text(x+60*j,80,str(n),14,"dim","c")
    cy = 132
    for i,name in enumerate(NAMES):
        if i in (8,16,22):
            cy += 18
        if i in (0,8,16,22):
            c.box(16,cy-28,1248,56*{0:8,8:8,16:6,22:2}[i],"panel",14,"line")
        c.text(36,cy,name,16,"ink")
        for j,n in enumerate(SIZES):
            for dx,tint in ((0,None),(510,"muted")):
                program(c,name,262+60*j+dx,cy,n,tint)
        cy += 56
    c.pic.point(icons.RGB565).save(OUT/("app_icons"+("_light" if light else "")+".png"))


def desktop(c, programs=True):
    theme = "light" if c.light else "dark"
    with Image.open(ROOT/"wallpapers"/f"zx_s31_ether_{theme}.png") as wallpaper:
        c.pic.paste(wallpaper.resize((1280,720),Image.Resampling.LANCZOS).crop((0,0,1280,668)))
    if not programs:
        return
    entries = (("sd","Карта Evo"),("chip","Диск ОС"),("hdd","Диск Nemo"),
               ("folder","Проекты"),("folder","Записи"),
               ("app_texts","Тексты"),("evo_games","Цивилизация"),
               ("app_music","Музыка"),("evo_tools","Архивы"),
               ("app_games","Змейка"),("evo_demo","Север"))
    for i,(ic,label) in enumerate(entries):
        x,y = (80,48+107*i) if i<5 else (234,48+107*(i-5))
        if i<5:
            c.icon(ic,x,y,44)
        else:
            c.pic.paste(c.color("bg"),(x-22,y-22),rounded(44,44,10,0).point(
                [round(v*.77) for v in range(256)]))
            program(c,ic,x,y,44)
        w = width(label)+16
        c.pic.paste(c.color("bg"),(x-w//2,y+26),rounded(w,24,8,0).point(
            [round(v*.77) for v in range(256)]))
        c.text(x,y+38,label,16,"ink","c")


def panes(c):
    items = (("folder","Исходники",""),("folder","Рисунки",""),
             ("evo_games","Цивилизация","Evo · TRD"),("app_games","Змейка","OS31"),
             ("app_internet","Радио","OS31"),("evo_demo","Север","Evo · SPG"),
             ("evo_pictures","Палитра","Evo · SCL"),("app_other","Каталог","OS31"),
             ("floppy","Копия.trd","640 КБ"),("tape","Запись.tap","48 КБ"),
             ("text","Описание.txt","3 КБ"),("picture","Маяк.png","52 КБ"))
    for side,x in enumerate((204,664)):
        c.box(x,50,448,504,"panel",12,"line")
        c.icon("view" if side else "list",x+26,65,18,"soft")
        c.text(x+48,65,"Плитки" if side else "Имя",14,"soft")
        if not side:
            c.text(x+428,65,"Система / Размер",14,"dim","r")
        for y in (80,524):
            c.box(x+4,y,440,1,"line")
        c.text(x+20,538,f"всего: {len(items)}",14,"dim")
        for i,(ic,name,detail) in enumerate(items):
            if side:
                cx,cy,n = x+80+144*(i%3),115+108*(i//3),48
                c.text(cx,cy+40,name,16,"ink","c",138)
            else:
                cx,cy,n = x+26,104+36*i,22
                c.text(x+48,cy,name)
                if detail:
                    c.text(x+428,cy,detail,16,"dim","r")
            if ic in NAMES:
                program(c,ic,cx,cy,n)
            else:
                c.icon(ic,cx,cy,n)


def check_sheet(light):
    # Проверка реальных пикселей PNG, в том числе приглушённых частей.
    stats = {"app":[],"evo":[]}
    with Image.open(OUT/("app_icons"+("_light" if light else "")+".png")) as pic:
        for i,name in enumerate(NAMES):
            y = 132+56*i+18*sum(i>=j for j in (8,16,22))
            for j,n in enumerate(SIZES):
                margin = (3,2,2,2,1,1,1,1)[j]
                for dx in (0,510):
                    x = 262+60*j+dx
                    l,t = x-n//2,y-n//2
                    region = np.asarray(pic.crop((l,t,l+n,t+n)),int)
                    yy,xx = np.where(abs(region-pic.getpixel((l-3,y))).max(2)>=32)
                    pads = (xx.min(),n-1-xx.max(),yy.min(),n-1-yy.max())
                    assert pads==(margin,)*4,(name,n,light,dx,pads)
                key = variant(name,n)
                area = sum(np.asarray(icons.coverage(tuple(p),odd,n)).mean()/2.55
                           for p,odd,*_ in library()[key])
                stats["evo" if name.startswith("evo_") else "app"].append(area)
    for branch,values in stats.items():
        assert max(values)-min(values)<1
        print(f"{branch}: {min(values):.2f}–{max(values):.2f} %")


def render():
    export()
    from start import Start, check_image

    class Launcher(Start):
        def shell(self,files,lang="EN"):
            super().shell(files,lang)
            if not files:
                desktop(self,False)

    for light in (False,True):
        sheet(light)
        check_sheet(light)
        for tag in ("desk","start","files","library"):
            c = Launcher(light=light)
            if tag=="desk":
                c.shell(False)
                desktop(c)
            elif tag=="files":
                c.files(split=panes)
            else:
                c.start(library=tag=="library")
            path = OUT/("app_icons_"+tag+("_light" if light else "")+".png")
            c.save(path)
            if tag in ("start","library"):
                check_image(path,"start_categories" if tag=="start" else "start_library")
            print(path.name)


if __name__=="__main__":
    sys.modules["app_icons"] = sys.modules[__name__]
    render()
