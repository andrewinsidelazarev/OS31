"""Погода в оболочке OS31. Макеты по os_weather.h, без сети и записи в os."""
from dataclasses import dataclass, replace
from datetime import date, timedelta
from pathlib import Path
import sys

sys.dont_write_bytecode = True
sys.path.insert(0,str(Path(__file__).resolve().parent))
from render import Canvas, OUT, EXTRA, ROOT, config, icons, rounded, width
from PIL import Image, ImageDraw
import numpy as np

# Номера WEATHER_CLEAR … WEATHER_STORM из abi/weather.h. Дни всегда без фазы.
SKY = ("", "sun", "partly", "cloud", "fog", "drizzle", "rain", "sleet", "snow", "storm")
NIGHT = {1:"moon", 2:"partly_night"}
WORDS = dict(line.split(" ",1) for line in
             (ROOT.parent/"os/modules/shell/words/ru.txt").read_text(encoding="utf-8").splitlines()
             if " " in line and not line.startswith("#"))
NO_PLACE, WAITING, GOOD, SILENT = range(4)
UNKNOWN = 0xffff
TODAY = date(2026,12,27)


@dataclass(frozen=True)
class Report:
    sky: int
    day: bool
    temperature: int
    wind: int
    pressure: int
    rain: int
    received: str
    # Для каждого дня: код неба, минимум, максимум, осадки в десятых мм.
    days: tuple
    start: date = TODAY


@dataclass(frozen=True)
class Weather:
    state: int
    place: str = ""
    source: str = "Open-Meteo"
    report: Report | None = None

    @property
    def stale(self):
        return self.state == SILENT and self.report is not None

    def symbol(self):
        if self.report:
            r = self.report
            return SKY[r.sky] if r.day else NIGHT.get(r.sky,SKY[r.sky])
        return {NO_PLACE:"pin", WAITING:"clock", SILENT:"warning"}[self.state]


# Учебные данные. Оба прогноза начинаются в воскресенье и включают этот день.
DAY = Weather(GOOD,"Тренто","Open-Meteo",
              Report(2,True,5,109,989,0,"13:00",
                     ((2,-2,6,0),(6,2,7,84),(7,-3,3,36),(8,-6,-1,51),(1,-8,2,0),(4,-4,4,0))))
MOON = Weather(GOOD,"Тренто","wttr.in",
               Report(1,False,-2,72,1004,0,"21:00",((1,-3,6,0),(4,-5,2,0),(5,1,5,12))))
CLOUDS = replace(DAY,report=replace(DAY.report,day=False,temperature=1,received="21:00"))
STALE = replace(DAY,state=SILENT,
                report=replace(DAY.report,sky=5,temperature=3,rain=6,received="11:00",
                               days=((5,0,6,12),*DAY.report.days[1:])))
EMPTY = Weather(NO_PLACE)
WAIT = Weather(WAITING,"Тренто")
ERROR = Weather(SILENT,"Тренто")


def degree(v):
    # В атласе есть короткое тире, а отдельного математического минуса нет.
    return ("+" if v>0 else "–" if v<0 else "")+str(abs(v))+"°"


def mm(v):
    return f"{v//10}{WORDS['decimal']}{v%10} {WORDS['unit.rain']}"


def fit(value,n,room):
    if width(value,n)<=room:
        return value
    while value and width(value.rstrip()+"…",n)>room:
        value = value[:-1]
    return value.rstrip()+"…"


class Desk(Canvas):
    def __init__(self,percent=100,light=False):
        super().__init__(percent,light)
        s = self.wx = config(percent,"os_weather.h","OS_WEATHER_")
        # Общие приёмы Настроек: текст, рамка фокуса, основная кнопка и тень.
        for key in ("LINE_16","LINE_18","LINE_24","FOCUS","FOCUS_LINE","FOCUS_OUT",
                    "BUTTON_H","BUTTON_R","HOVER_INSET","SHADOW","SHADOW_DY","MAIN_FG"):
            assert getattr(s,key)==getattr(self.s,key),key
        assert s.CHOOSE==self.s.MAIN_BG and s.BODY==self.s.FONT_CONTROL

    def translucent(self,x,y,w,h,r,color,alpha):
        mask = rounded(w,h,r,0).point([round(i*alpha/255) for i in range(256)])
        self.pic.paste(self.color(color),(x+self.ox,y+self.oy),mask)

    def glass(self,x,y,w,h):
        s = self.wx
        self.translucent(x,y,w,h,s.FREE_R,s.GLASS,s.GLASS_ALPHA)

    def tile(self,data):
        s = self.wx
        bottom = data.place or "Погода"
        if data.report:
            top = degree(data.report.temperature)
        elif data.state==NO_PLACE:
            top,bottom = "Погода",WORDS["weather.choose"]
        else:
            top = "Ждём…" if data.state==WAITING else "Нет ответа"
        extra = s.FREE_ALERT_GAP+s.FREE_ALERT if data.stale else 0
        text = max(width(top,s.TITLE)+extra,width(bottom,s.LABEL))
        w = min(s.FREE_MAX_W,max(s.FREE_MIN_W,s.FREE_TEXT_X+text+s.FREE_PAD))
        return w,top,bottom,extra

    def widget(self,kind,x,y,data,opened=False):
        s = self.wx
        icon = data.symbol()
        r = data.report
        if kind=="free":
            w,top,bottom,extra = self.tile(data)
            self.glass(x,y,w,s.FREE_H)
            if opened:
                self.box(x,y,w,s.FREE_H,None,s.FREE_R,s.MARK,s.FOCUS_LINE)
            self.icon(icon,x+s.FREE_CX,y+s.FREE_H//2,s.FREE_ICON)
            a,b = x+s.FREE_TEXT_X,x+w-s.FREE_PAD
            cy = y+s.FREE_TOP_CY
            if data.stale:
                self.icon("warning",b-s.FREE_ALERT//2,cy,s.FREE_ALERT)
            end = b-extra
            self.text(end,cy,top,s.TITLE,s.FG,"r",end-a)
            self.text(b,y+s.FREE_BOTTOM_CY,fit(bottom,s.LABEL,b-a),s.LABEL,s.FG,"r",b-a)
            return
        w,h,n,f,gap,alert,radius = (getattr(s,kind.upper()+"_"+key)
                                   for key in ("W","CELL","ICON","FONT","GAP","ALERT","R"))
        if opened:
            self.box(x,y,w,h,s.OPEN,radius)
            self.box(x+(w-s.MARK_W)//2,y+h-s.MARK_BOTTOM-s.MARK_H,s.MARK_W,s.MARK_H,s.MARK,1)
        label = degree(r.temperature) if r else "Ждём…" if data.state==WAITING else "Погода"
        length = n+gap+width(label,f)+(gap+alert if data.stale else 0)
        assert length<=w-gap,(kind,label,length,w)
        left,cy = x+(w-length)//2,y+h//2
        self.icon(icon,left+n//2,cy,n)
        self.text(left+n+gap,cy,label,f,s.FG)
        if data.stale:
            self.icon("warning",left+length-alert//2,cy,alert)

    def height(self,data):
        s = self.wx
        if data.report is None:
            return s.EMPTY_H
        n = len(data.report.days)
        assert n<=s.DAYS_MAX
        return (s.DAYS_Y+n*s.STEP if n else s.FACT_Y+s.FACT_H)+s.FOOT_H

    def gear(self,state):
        s = self.wx
        d = s.GEAR_CELL
        area = s.GEAR_CX-d//2,s.GEAR_CY-d//2,d,d
        if state=="hover":
            self.box(*area,s.HOVER,s.GEAR_R)
        self.icon("gear",s.GEAR_CX,s.GEAR_CY,s.GEAR_ICON,s.FOCUS if state else s.GEAR)
        self.focus(*area,s.GEAR_R,state)
        return area[0]-s.GEAR_GAP

    def current(self,data,end):
        s,r = self.wx,data.report
        self.icon(data.symbol(),s.NOW_CX,s.NOW_CY,s.NOW_ICON)
        room = end-s.NOW_X
        self.text(s.NOW_X,s.PLACE_CY,fit(data.place or "Погода",s.TITLE,room),s.TITLE,s.FG,limit=room)
        label = degree(r.temperature)[:-1]+" °C"
        used = self.text(s.NOW_X,s.TEMP_CY,label,s.TITLE,s.TEMP)
        x = s.NOW_X+used+s.SKY_GAP
        self.text(x,s.TEMP_CY,WORDS[f"sky.{r.sky}"],s.LABEL,s.FG,limit=s.W-s.PAD-x)

        self.box(s.INSET,s.FACT_Y,s.W-2*s.INSET,s.FACT_H,s.FACT_BG,s.FACT_R)
        wind = (r.wind+18)//36
        pressure = "—" if r.pressure==UNKNOWN else f"{(r.pressure*1000+666)//1333} мм рт. ст."
        items = (("wind","Ветер",f"{wind} м/с",s.WIND_END),
                 ("pressure","Давление",pressure,s.PRESSURE_END),
                 ("drop","Осадки за час",mm(r.rain),s.W-s.INSET))
        a = s.INSET
        for icon,title,value,b in items:
            if a!=s.INSET:
                self.box(a,s.FACT_Y+s.FACT_LINE_PAD,s.RULE,s.FACT_H-2*s.FACT_LINE_PAD,s.LINE)
            mid,room = (a+b)//2,b-a-2*s.FACT_PAD
            length = s.FACT_ICON+s.FACT_GAP+width(title,s.BODY)
            assert length<=room
            x = mid-length//2
            self.icon(icon,x+s.FACT_ICON//2,s.FACT_TITLE_CY,s.FACT_ICON,s.FACT_INK)
            self.text(x+s.FACT_ICON+s.FACT_GAP,s.FACT_TITLE_CY,title,s.BODY,s.TEXT)
            self.text(mid,s.FACT_VALUE_CY,value,s.LABEL,s.FG,"c",room)
            a = b

    def days(self,r):
        s = self.wx
        left,right = s.PAD,s.W-s.PAD
        self.text(left,s.COLUMNS_CY,"Прогноз",s.LABEL,s.FG,limit=s.DAY_W)
        self.text(s.RAIN_CX,s.COLUMNS_CY,"Осадки",s.BODY,s.TEXT,"c",s.RAIN_W)
        for x,title in ((s.LOW_RIGHT,"Мин."),(right,"Макс.")):
            self.text(x,s.COLUMNS_CY,title,s.BODY,s.TEXT,"r",s.DEGREE_W)
        lo = min(day[1] for day in r.days)
        hi = max(day[2] for day in r.days)
        h = s.SCALE_H
        span = hi-lo
        def at(t):
            travel = s.SCALE_W-h
            return s.SCALE_X+(((t-lo)*travel+span//2)//span if span else travel//2)
        for i,(code,low,high,rain) in enumerate(r.days):
            dt = r.start+timedelta(days=i)
            dow = dt.weekday()
            y = s.DAYS_Y+i*s.STEP
            cy = y+s.STEP//2
            if i:
                self.box(left,y,right-left,s.RULE,s.LINE)
            if dt==TODAY:
                self.text(left,cy,"Сегодня",s.LABEL,s.TODAY,limit=s.DAY_W)
            else:
                self.text(left,cy,WORDS[f"d{dow+1}"],s.LABEL,s.WEEKEND if dow>=5 else s.FG,
                          limit=s.DATE_X-left)
                self.text(s.DATE_X,cy,f"{dt.day:02}.{dt.month:02}",s.LABEL,s.TEXT,
                          limit=left+s.DAY_W-s.DATE_X)
            self.icon(SKY[code],s.DAY_CX,cy,s.DAY_ICON)
            self.text(s.RAIN_CX,cy,mm(rain) if rain else "0 мм",s.BODY,s.RAIN if rain else s.NOTE,"c",s.RAIN_W)
            self.text(s.LOW_RIGHT,cy,degree(low),s.LABEL,s.TEXT,"r",s.DEGREE_W)
            self.text(right,cy,degree(high),s.LABEL,s.FG,"r",s.DEGREE_W)
            a,b = at(low),at(high)+h
            assert s.SCALE_X<=a<b<=s.SCALE_X+s.SCALE_W
            self.box(s.SCALE_X,cy-h//2,s.SCALE_W,h,s.TRACK,h//2)
            self.box(a,cy-h//2,b-a,h,s.RANGE,h//2)

    def footer(self,data,y,state):
        s = self.wx
        cy = y+s.FOOT_CY
        if data.report is None or data.report.days:
            self.box(s.PAD,y,s.W-2*s.PAD,s.RULE,s.LINE)
        x = s.W-s.PAD-s.REFRESH_W
        source = data.source
        if data.report and data.report.received:
            source = "  ·  ".join(filter(None,(source,data.report.received)))
        room = x-s.FOOT_GAP-s.PAD
        if data.stale:
            self.text(s.PAD,cy-s.FOOT_DY,"Служба не ответила",s.LABEL,s.ALERT,limit=room)
        self.text(s.PAD,cy+(s.FOOT_DY if data.stale else 0),fit(source,s.BODY,room),s.BODY,s.TEXT,limit=room)
        if data.state==WAITING:
            return
        area = x,cy-s.BUTTON_H//2,s.REFRESH_W,s.BUTTON_H
        hot = state=="hover"
        self.box(*area,s.HOVER if hot else s.BUTTON_BG,s.BUTTON_R,s.BUTTON_EDGE if hot else None)
        self.focus(*area,s.BUTTON_R,state)
        label = WORDS["weather.refresh"]
        offset = s.REFRESH_ICON+s.REFRESH_GAP
        start = x+(s.REFRESH_W-offset-width(label,s.BODY))//2
        self.icon("restart",start+s.REFRESH_ICON//2,cy,s.REFRESH_ICON,s.BUTTON_FG)
        self.text(start+offset,cy,label,s.BODY,s.BUTTON_FG,limit=s.REFRESH_W-offset)

    def plate(self,x,y,data,button="",gear=""):
        s = self.wx
        h = self.height(data)
        assert 0<=x<=self.pic.width-s.W and 0<=y<=self.pic.height-h
        self.ox,self.oy = x,y
        self.shadow(0,0,s.W,h,s.R,s.SHADOW_BLUR,s.SHADOW_ALPHA)
        self.box(0,0,s.W,h,s.PLATE_BG,s.R,s.PLATE_EDGE)
        end = self.gear(gear)
        if data.report:
            self.current(data,end)
            if data.report.days:
                self.days(data.report)
        else:
            title = data.place or "Погода"
            note = {NO_PLACE:"Место не выбрано",WAITING:"Ждём прогноз…",SILENT:"Служба не ответила"}[data.state]
            room = end-s.EMPTY_X
            self.icon(data.symbol(),s.EMPTY_CX,s.EMPTY_CY,s.EMPTY_ICON)
            self.text(s.EMPTY_X,s.EMPTY_TITLE_CY,fit(title,s.TITLE,room),s.TITLE,s.FG,limit=room)
            self.text(s.EMPTY_X,s.EMPTY_NOTE_CY,note,s.LABEL,s.ALERT if data.state==SILENT else s.TEXT,
                      limit=s.W-s.EMPTY_X-s.PAD)
        if data.state==NO_PLACE:
            self.button(s.PAD,s.CHOOSE_CY,s.W-2*s.PAD,WORDS["weather.choose"],"main",button)
        else:
            self.footer(data,h-s.FOOT_H,button)
        self.ox = self.oy = 0

    def wallpaper(self,x,y,w,h):
        """Образец обоев «Горизонт». Только для подложки рабочего стола."""
        top,edge = ((0xBDD7FF,0xFFE2BE) if self.light else (0x10285A,0xF9BC74))
        a,b = np.array(self.color(top)),np.array(self.color(edge))
        horizon = h*13//20
        row = np.arange(h)[:,None,None]
        t = np.minimum(row/horizon,(h-row)/(h-horizon))
        # Упорядоченное растрирование готовых обоев в RGB565. Интерфейс
        # рисуется уже поверх них и в это преобразование не попадает.
        order = np.array([[0,8,2,10],[12,4,14,6],[3,11,1,9],[15,7,13,5]])
        threshold = (np.tile(order,((h+3)//4,(w+3)//4))[:h,:w,None]+.5)/16
        levels = np.array([31,63,31])
        colors = np.floor((a+t*(b-a))*levels/255+threshold)
        wall = Image.fromarray(np.rint(colors*255/levels).astype("uint8"))
        self.pic.paste(wall,(x,y))

    def desktop_icons(self,kind):
        # Ориентиры из схем оболочки. В свободной схеме у подписи своя подложка.
        x = self.aw-80 if kind=="bar" else 80
        y = 44+(self.wx.BAR_H if kind=="bar" else 0)
        self.icon("sd",x,y,44)
        if kind=="free":
            w = width("Карта Evo")+14
            self.translucent(x-w//2,y+25,w,23,8,"bg",0xA8)
        self.text(x,y+36,"Карта Evo",16,"ink","c")
        if kind=="panel":
            return
        dock = ("menu","folder") if kind=="free" else ("folder","code","game","gear")
        w = len(dock)*60+8
        x,y = (16,self.ah-84) if kind=="free" else ((self.aw-w)//2,self.ah-76)
        self.translucent(x,y,w,68,16,"head",0xE8)
        self.box(x,y,w,68,None,16,"line")
        for i,k in enumerate(dock):
            cx = x+34+i*60
            if k=="menu":
                self.box(cx-28,y+6,56,56,"lift",13)
            self.icon(k,cx,y+34,36,{"menu":"ink","code":"blue"}.get(k))

    def tray(self,right,cy,small=False):
        s = self.wx
        gap = s.CELL_GAP
        side,n = (s.BAR_CELL,s.BAR_ICON) if small else (s.PANEL_CELL,s.PANEL_ICON)
        for k in ("sound","wifi3","bluetooth"):
            self.icon(k,right-side//2,cy,n,"soft" if k=="sound" else None)
            right -= side+gap
        w = max(side,width("RU")+14)
        self.text(right-w//2,cy,"RU",16,"ink","c")
        return right-w

    def strip(self,kind,now):
        s = self.wx
        small = kind=="bar"
        if small:
            y,h,pad,side,n = 0,s.BAR_H,s.BAR_PAD_Y,s.BAR_CELL,s.BAR_ICON
        else:
            y,h,pad,side,n = self.ah-s.PANEL_H,s.PANEL_H,s.PANEL_PAD_Y,s.PANEL_CELL,s.PANEL_ICON
        assert h==side+2*pad
        cy = y+h//2
        self.box(0,y,self.aw,h,s.PANEL_BG)
        self.box(0,y+h-1 if small else y,self.aw,s.RULE,s.LINE)
        self.box(s.PAD_X,y+pad,side,side,"lift",side//5+2)
        self.icon("menu",s.PAD_X+side//2,cy,n,"ink")
        right = self.aw-s.PAD_X
        if small:
            date_label = "вс, 27 декабря"
            self.text(right-10,cy,now,16,"ink","r")
            left = right-10-width(now)-12
            self.text(left,cy,date_label,16,"soft","r")
            left -= width(date_label)+10
        else:
            self.icon("folder",78,cy,24)
            self.icon("code",122,cy,24,"blue")
            date_label = "27.12.2026"
            left = right-max(width(now,18),width(date_label,14))-20
            self.text((left+right)//2,cy-8,now,18,"ink","c")
            self.text((left+right)//2,cy+9,date_label,14,"dim","c")
        end = self.tray(left-s.CELL_GAP,cy,small)-s.CELL_GAP
        return end,y+pad

    def stack(self,now,tile_w):
        s = self.wx
        right = self.aw-s.FREE_MARGIN
        date_label = "воскресенье, 27 декабря 2026"
        clock = max(width(now,24),width(date_label,18))+24
        top = s.FREE_MARGIN
        self.glass(right-clock,top,clock,68)
        self.text(right-12,top+21,now,24,"ink","r")
        self.text(right-12,top+51,date_label,18,"soft","r")
        y = top+68+s.FREE_GAP
        tray_y = y+s.FREE_H+s.FREE_GAP
        tray_w = 2*s.PAD_X+3*(s.PANEL_CELL+s.CELL_GAP)+max(s.PANEL_CELL,width("RU")+14)
        self.glass(right-tray_w,tray_y,tray_w,s.PANEL_H)
        assert self.tray(right-s.PAD_X,tray_y+s.PANEL_H//2)==right-tray_w+s.PAD_X
        return right,y,right-max(clock,tile_w,tray_w)

    def scene(self,kind,data,opened=True):
        s = self.wx
        now = "21:04" if data.report and not data.report.day else "13:04"
        h = self.height(data)
        if kind=="free":
            self.wallpaper(0,0,self.aw,self.ah)
        self.desktop_icons(kind)
        if kind=="free":
            tile_w = self.tile(data)[0]
            right,y,left = self.stack(now,tile_w)
            x = right-tile_w
            px,py = left-s.SIDE_GAP-s.W,y
        else:
            right,y = self.strip(kind,now)
            x = right-(s.PANEL_W if kind=="panel" else s.BAR_W)
            px = right-s.W
            py = self.ah-s.PANEL_H-s.PANEL_GAP_Y-h if kind=="panel" else s.BAR_H+s.PANEL_GAP_Y
        self.widget(kind,x,y,data,opened)
        if opened:
            gap = s.SCREEN_GAP
            px = min(max(gap,px),self.aw-gap-s.W)
            py = min(max(gap,py),self.ah-gap-h)
            if kind=="free":
                assert px+s.W+s.SIDE_GAP<=left
            elif kind=="bar":
                assert py+h<=self.ah-76
            else:
                assert py+h<=self.ah-s.PANEL_H
            self.plate(px,py,data)
        return x,y,px,py,h

    def states(self):
        """Плиты, а над каждой — три вида одного и того же виджета в покое."""
        s = self.wx
        storm = Weather(GOOD,"Верона","wttr.in",
                        Report(9,True,10,212,1003,23,"13:00",((9,6,12,164),(6,3,9,47),(2,2,8,0))))
        night = replace(MOON,place="Санкт-Петербург",
                        report=replace(MOON.report,sky=2,temperature=-12,pressure=UNKNOWN,
                                       days=((2,-14,-8,0),(8,-12,-12,56),(4,-18,-9,0))))
        saved = replace(STALE,source="wttr.in",
                        report=replace(STALE.report,sky=7,temperature=0,received="26.12, 23:00",day=False,
                                       start=TODAY-timedelta(days=1),days=((7,-2,3,49),(5,0,6,12),(1,-1,8,0))))
        examples = (("День",storm),("Ночь",night),("Сохранился прежний прогноз",saved),
                    ("Место не выбрано",EMPTY),("Первый запрос",WAIT),("Служба не ответила",ERROR))
        pad = 28
        row2 = 196+self.height(storm)+48
        w,h = 3*s.W+4*pad,row2+110+s.EMPTY_H+pad
        self.pic = Image.new("RGB",(w,h),self.color("bg"))
        self.pen = ImageDraw.Draw(self.pic)
        self.icon("partly",pad+16,34,32)
        self.text(pad+46,34,"Погода",24)
        self.text(pad+154,35,"Панель, полоса и плитка на обоях",18,s.TEXT)
        self.text(w-pad,35,("Светлая" if self.light else "Тёмная")+" тема    ·    1 : 1",16,s.TEXT,"r")
        for i,(label,data) in enumerate(examples):
            x = pad+i%3*(s.W+pad)
            y = 86 if i<3 else row2
            self.text(x,y,label,18,s.TODAY)
            cy = y+57
            self.box(x,cy-s.PANEL_H//2,s.PANEL_W,s.PANEL_H,s.PANEL_BG)
            self.widget("panel",x,cy-s.PANEL_CELL//2,data)
            u = x+s.PANEL_W+12
            self.box(u,cy-s.BAR_H//2,s.BAR_W,s.BAR_H,s.PANEL_BG)
            self.widget("bar",u,cy-s.BAR_CELL//2,data)
            a = u+s.BAR_W+12
            b = x+s.W
            wall = self.color(0xEEDCCC if self.light else 0x636076)
            self.pic.paste(wall,(a,cy-40,b,cy+40))
            tx = b-12-self.tile(data)[0]
            assert tx>=a+4
            self.widget("free",tx,cy-s.FREE_H//2,data)
            self.plate(x,y+110,data,button={2:"focus",3:"focus",5:"hover"}.get(i,""),
                       gear={1:"hover",4:"focus"}.get(i,""))


def sky_sheet():
    """Старые и новые силуэты рядом, во всех размерах погоды."""
    dark,light = Desk(),Desk(light=True)
    s = dark.wx
    sizes = (s.BAR_ICON,s.PANEL_ICON,s.DAY_ICON,s.FREE_ICON,s.NOW_ICON)
    rows = [(WORDS[f"sky.{k}"],SKY[k]) for k in range(1,len(SKY))]
    rows += [(WORDS[f"sky.{k}"]+" ночью",name) for k,name in NIGHT.items()]
    pitch = 82
    w,h = 1160,124+pitch*len(rows)+20
    pic = Image.new("RGB",(w,h),dark.color("bg"))
    for c in (dark,light):
        c.pic,c.pen = pic,ImageDraw.Draw(pic)
    dark.icon("partly",38,34,32)
    dark.text(68,34,"Погода",24)
    dark.text(188,35,"Значки неба",18,"soft")
    dark.text(w-24,35,"Сетка 24 × 24    ·    Масштаб 1 : 1",16,"dim","r")
    dark.box(20,68,320,h-88,"head")
    dark.text(38,96,"Небо",18,"soft")
    for i,(label,key) in enumerate(rows):
        y = 124+i*pitch
        dark.box(20,y,320,1,"line")
        dark.text(38,y+29,label,18,limit=284)
        dark.text(38,y+54,key,16,"dim")
    for c,x,title in ((dark,340,"Тёмная тема"),(light,740,"Светлая тема")):
        c.box(x,68,400,h-88,"pop")
        c.text(x+200,85,title,18,"accent","c")
        for i,(_,key) in enumerate(rows):
            y = 124+i*pitch
            c.box(x,y,400,1,"line")
            for j,n in enumerate(sizes):
                cx = x+40+80*j
                if not i:
                    c.text(cx,109,str(n),16,"dim","c")
                c.icon(key,cx,y+pitch//2,n)
    pic.point(icons.RGB565).save(EXTRA/"weather_sky.png")


def check_limits():
    # Длинное имя, крайние значения полей службы и шкала из одного числа.
    for day in (False,True):
        for code in range(1,len(SKY)):
            r = Report(code,day,99,65534,UNKNOWN,65534,"23:59",
                       ((code,-128,127,65534),)*6)
            data = Weather(SILENT,"Петропавловск-Камчатский","Open-Meteo",r)
            c = Desk(90,True)
            c.scene("free",data)
            c.widget("panel",20,260,data)
            c.widget("bar",20,320,data)
    for count in range(7):
        c = Desk(90)
        r = replace(DAY.report,days=((3,0,0,0),)*count)
        c.scene("bar",replace(DAY,report=r))


def render():
    EXTRA.mkdir(parents=True,exist_ok=True)
    check_limits()
    sky_sheet()
    for percent in (100,95,90):
        for light in (False,True):
            folder = OUT if percent==100 else EXTRA
            suffix = ("_light" if light else "")+("" if percent==100 else f"_{percent}")
            for kind,data in (("panel",DAY),("bar",MOON),("free",CLOUDS)):
                c = Desk(percent,light)
                bounds = c.scene(kind,data)
                file = folder/f"weather_{kind}{suffix}.png"
                c.save(file)
                print(file.name,*bounds)
            c = Desk(percent,light)
            c.states()
            c.pic.point(icons.RGB565).save(folder/f"weather_states{suffix}.png")
            if percent==100:
                c = Desk(percent,light)
                c.scene("free",DAY,opened=False)
                c.save(EXTRA/f"weather_free_closed{suffix}.png")


if __name__=="__main__":
    render()
