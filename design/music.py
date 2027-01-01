"""Музыка в OS31. Макеты из os_music.h, общих контуров и атласа ОС."""
from dataclasses import dataclass, replace
from functools import lru_cache
from pathlib import Path
import math
import os
import random
import sys

sys.dont_write_bytecode = True
sys.path.insert(0,str(Path(__file__).resolve().parent))
os.environ.setdefault("TMPDIR",r"E:\zx\cache\tmp\codex_normalizer")
from viewer import Viewer, filename
from weather import DAY, fit
from render import Row, Canvas, OUT, config, icons, rounded, width
from PIL import Image, ImageDraw, ImageFont
import numpy as np


@dataclass(frozen=True)
class Song:
    title: str
    artist: str
    album: str
    fmt: str
    length: int | None
    cover: int = 0
    channels: int = 0
    elapsed: int = 83
    part: int = 0
    parts: int = 0


SEA = Song("Море после шести","Тихая орбита","На краю волны  /  2026",
           "MP3 · 320 кбит/с · 44,1 кГц · стерео",225)
TRACKS = {
    "song": SEA,
    "flac": Song("Семь пролётов","Нора Лето","Небо из бумаги  /  2025",
                 "FLAC · 24 бита · 96 кГц · стерео",278,1,elapsed=188),
    "tracker": Song("Медный спутник","Порт 47","Сигналы  /  1998",
                    "XM · 14 каналов · 31 инструмент",308,-1,14),
    "ay": Song("Звёздный паром","Контур 8","Восемь островов  /  1994",
               "PT3 · AY · 3 канала",174,-1,3),
    "turbo": Song("Двойной прилив","Контур 8","Восемь островов  /  1994",
                  "PT3 · TurboSound · 6 каналов",180,-1,6),
    "fm": Song("Дверь в июль","Фаза 9","Рельсы  /  2003",
               "TFC · TurboSound FM · 6 каналов",281,-1,6),
    "mod": Song("Улица маяков","Обратный ветер","Линия берега  /  1993",
                "MOD · 4 канала",201,-1,4,elapsed=18),
    "midi": Song("Фонари на дне","Кларисса Даль","Чертёж сада  /  2009",
                 "MIDI · 16 каналов",203,-1,16),
    "unknown": Song("Частота дождя","Радио «Глубина»","","MP3 · 192 кбит/с · 48 кГц · стерео",
                    None,2,elapsed=3843),
    "subsong": Song("Третий причал","Лунная почта","Карманный порт  /  1991",
                    "SID",137,-1,3,44,3,16),
    "long": Song("Последний трамвай с побережья уходит на рассвете",
                 "Электрический оркестр северного порта и станции «Причал»",
                 "Расписание движения прибрежных поездов  /  2024",SEA.fmt,4075,3,elapsed=3604),
    "filename": Song("north_pier_night_session_take_0042.xm","","",
                     "XM · 32 канала · 24 инструмента",267,-1,32),
    "empty": Song("","","","",None,-1,elapsed=0),
}
# Номера записей независимы от файла. Один и тот же трек может повториться.
QUEUE = [
    ("Вода в иллюминаторе","Тихая орбита",198), ("На краю волны","Тихая орбита",247),
    (SEA.title,SEA.artist,SEA.length), ("Семь пролётов","Нора Лето",278),
    ("Улица маяков","Обратный ветер",201), ("Медный спутник","Порт 47",308),
    ("Тени на песке","Нора Лето",229), ("Отлив в 05:12","Тихая орбита",155),
    ("station_07.pt3","",None), ("Море после шести","Тихая орбита",225),
    ("Кедровый мост","Вектор мая",193), ("Звёздный паром","Контур 8",174),
]
ROUTES = {"system":("dac","ЦАП VDAC4"), "dac":("dac","ЦАП VDAC4"),
          "bt":("headphones","Волна BT-07"), "ay":("evo_card","AY · Evo"),
          "fm":("evo_card","TurboSound FM · Evo"), "turbo":("evo_card","TurboSound · Evo"),
          "midi":("evo_card","MIDI (SAM2695) · Evo"), "gs":("evo_card","General Sound · Evo")}

# Пояснения относятся к нынешней песне. Список найденных карт и выбор независимы.
FM_ONLY = "Играет только музыку AY и FM"
GS_ONLY = "Играет только MOD на 4 канала"


def clock(seconds):
    if seconds is None:
        return "—"
    hour,part = divmod(seconds,3600)
    minute,second = divmod(part,60)
    return (f"{hour}:{minute:02}" if hour else str(minute))+f":{second:02}"


@lru_cache(None)
def artwork(index):
    """Вымышленные обложки. Только в макете, как маяк в viewer.py.
    Для ОС этот квадрат уже готов у декодера в нужном размере."""
    n = 768
    rng = random.Random(331+index)
    palettes = [
        ("102842","478B90","FFC78B","FFB15D","FFF4B1","0B2639","48C4AD"),
        ("291F51","A95978","FFCA92","FF905E","FFE0AC","301E47","EF8B78"),
        ("0A1843","515EA6","73D2DB","F5CEA4","FFF7C6","091F45","7195D9"),
        ("311832","B2414E","FF9550","FBBE62","FFF1A4","401C38","F27942"),
        ("153844","449A89","DFE7A8","FDF2AB","F5FFD9","192F42","7ADCA5"),
        ("362052","8465A7","F7AAC3","FC8D8E","FFD7A1","282253","AB8ED9")]
    night,air,haze,orange,lemon,deep,foam = ["#"+x for x in palettes[index%6]]
    def rgb(c):
        return np.frombuffer(bytes.fromhex(c[1:]),dtype="uint8")
    def blend(c,d,f):
        return tuple(np.rint(rgb(c)*(1-f)+rgb(d)*f).astype(int))
    y,x = np.ogrid[:n,:n]
    sx,sy = (507,277) if not index else (404,320)
    sky = np.stack([np.interp(y,[0,280,452,768],v) for v in
                    np.stack(list(map(rgb,(night,air,haze,deep)))).T],axis=-1)
    halo = np.exp(-((x-sx)**2+(y-sy)**2)/54000)[:,:,None]
    p = Image.fromarray((sky*(1-.74*halo)+rgb(orange)*.74*halo).astype('uint8'))
    d = ImageDraw.Draw(p)
    for i in range(120):
        u,v = rng.randrange(n),rng.randrange(8,358)
        if not index and u<348 and v<215:
            continue
        r = rng.choice([1,1,1,2])
        d.ellipse((u-r,v-r,u+r,v+r),blend(air,lemon,rng.random()))
    if index%3==1:
        for i in range(13):
            r = 295-i*17
            d.rectangle((sx-r,sy-r,sx+r,sy+r),outline=lemon,width=3)
    else:
        for r in (182,189,217):
            d.ellipse((sx-r,sy-r,sx+r,sy+r),outline=blend(haze,air,.36),width=2)
    for r in range(156,0,-1):
        d.ellipse((sx-r,sy-r,sx+r,sy+r),blend(lemon,orange,(r/156)**2))
    for j in range(25):
        a,b = rng.randrange(-160,n),rng.randrange(290,412)
        d.line((a,b,a+rng.randrange(35,230),b),blend(lemon,haze,.6),rng.randrange(1,5))
    # Две дальние гряды, множество печатных линий на каждом гребне и киль.
    for j in range(2):
        pts = [(u,410+j*44+int(37*math.sin(u*.009+4*j-1)+14*math.cos(u*.022+j)))
               for u in range(n)]
        d.polygon([(0,n),*pts,(n,n)],blend(air,deep,.2+j*.25))
    for i in range(6):
        def wave(u,t):
            return (400+60*i+4*t+55*math.sin(u*.0068+index+i*.48-.014*t)
                    +20*math.cos(u*.0102+1.6+i*.35+.025*t))
        if i==2 and not index:
            u,v = 280,round(wave(280,0))+5
            d.polygon([(u-37,v-9),(u+40,v-9),(u+25,v+13),(u-21,v+13)],night)
            d.polygon([(u-38,v-16),(u+5,v-103),(u+5,v-16)],lemon)
            d.polygon([(u+10,v-78),(u+36,v-16),(u+10,v-16)],"#FF7642")
        body = blend(air,deep,.4+i*.12)
        d.polygon([(0,n)]+[(u,wave(u,0)) for u in range(-2,n+3,2)]+[(n,n)],body)
        for t in range(21):
            color = blend(foam,deep,.14+t*.04) if t else (lemon if i==0 else foam)
            d.line([(u,wave(u,t)) for u in range(-2,n+3,2)],color,4 if t==0 else 2)
    if not index:
        for u,v,r in ((273,285,22),(328,278,12),(301,317,15),(224,331,10)):
            d.polygon([(u-r,v-7),(u-6,v-6),(u,v-1),(u+7,v-9),(u+r,v-10),
                       (u+7,v-5),(u,v+4),(u-7,v-3)],deep)
        # Типографика относится к файлу, не к интерфейсу.
        def print_line(text,y,step,size):
            f = ImageFont.truetype(str(icons.FONT),size)
            x = 49
            for ch in text:
                d.text((x,y),ch,font=f,anchor="ls",fill="#FFF9D9")
                x += round(f.getlength(ch))+step
        print_line("НА КРАЮ",102,5,49)
        print_line("ВОЛНЫ",161,5,49)
        print_line("ТИХАЯ ОРБИТА",721,6,24)
    noise = np.random.default_rng(42).normal(0,5,(n,n,1))
    return Image.fromarray(np.clip(np.asarray(p)+noise,0,255).astype("uint8"))


@lru_cache(None)
def cover(index,side):
    return artwork(index).resize((side,side),Image.Resampling.LANCZOS)


def settings(percent,light):
    s = config(percent,"os_music.h","OS_MUSIC_")
    for key,tone in (("INK","ink"),("CAPTION","dim"),("SIGNAL","green"),
                     ("WAIT","yellow"),("ERROR","red"),("RIM","line")):
        assert getattr(s,key+"_LIGHT")==icons.COLORS[tone][1]
    for key,value in list(vars(s).items()):
        if key.endswith("_LIGHT" if light else "_DARK"):
            setattr(s,key.rsplit("_",1)[0],value)
    return s


def network_control_cy(s,cy):
    """Центр значка и переключателя двухстрочных пунктов «Папки Windows» и FTP."""
    return cy+s.NETWORK_CONTROL_DY


def bar_widths(s,player,level=True):
    cells = 3 if level else 2
    room = player-4*s.PAD-cells*s.CELL-s.PERCENT_W-s.ICON_GAP
    if level:
        room -= s.SOUND_GAP
    route = min(s.ROUTE_W,room-s.VOL_MIN)
    volume = min(s.VOL_W,room-route)
    assert volume>=s.VOL_MIN and route>=2*s.ROUTE_PAD+s.ICON+s.ICON_GAP+s.ARROW
    return route,volume


def geometry(s,w,h,panel):
    """Все величины до добавления рамки ОС. Справа список либо он заменяет песню."""
    split = panel and w>=s.SPLIT_W
    side = min(s.SIDE_MAX,s.SIDE_BASE+w//s.SIDE_DIV) if split else (w if panel else 0)
    deck = h-s.FOOT_H-s.BAR_H
    player = w-side if split else w
    block = min(player,s.STAGE_MAX)
    tight = block<s.TIGHT_W
    pad = (player-block)//2+(s.STAGE_PAD_SMALL if tight else s.STAGE_PAD)
    gap = s.COVER_GAP_SMALL if tight else s.COVER_GAP
    reserve = s.META_W_SMALL if tight else s.META_W
    art = min(s.COVER_MAX,max(s.COVER_MIN,s.COVER_MAX-(s.DECK_REF-deck)*2//3),
              player-2*pad-gap-reserve)//2*2
    height = max(s.META_MIN,art)
    y = (deck-s.TRANSPORT_H-height)//2
    assert y>=0 and art>=s.COVER_MIN
    return side,deck,player,pad,gap,art,height,y


# Старые цвета и координаты нужны только для левой половины листа «Было / Стало».
BEFORE = dict(STAGE=0xFFFFFFFF,GLOW=0xFFEDF6F7,METER=0xFF4BB4A4,
              WAIT_BG=0xFFFFF3DC,ERROR_BG=0xFFFFEBEE,
              STATUS_ICON_DY=0,KEY_LR_DY=0,NUMBER_DY=0,DROPDOWN_DX=0,
              PAIR_PLAY_DX=0,PAIR_LIST_DX=0,PAIR_TRASH_DX=0,PAIR_SHUFFLE_DX=0,PAIR_PLUS_DX=0)


def pixels565(colors):
    """Фаза Байера от (0,0) приготовленного изображения. Выход уже в сетке RGB565."""
    bayer = np.array([[0,8,2,10],[12,4,14,6],[3,11,1,9],[15,7,13,5]])
    y,x = np.ogrid[:colors.shape[0],:colors.shape[1]]
    n = np.array([31,63,31])
    q = np.floor(colors*n/255+bayer[y%4,x%4,None]/16).astype(np.uint8)
    return Image.fromarray((q << [3,2,3] | q >> [2,4,2]).astype(np.uint8))


def mix(a,b,t):
    # t — скалярное поле, a и b — тройки цветов или изображения.
    return a+(b-a)*t[...,None]


@lru_cache(12)
def stage_pixels(w,h):
    s = settings(100,True)
    y,x = np.ogrid[:h,:w]
    x,y = x*s.LIGHTING_W/w,y*s.LIGHTING_H/h
    t = np.hypot((x-s.LIGHTING_X)/s.LIGHTING_RX,(y-s.LIGHTING_Y)/s.LIGHTING_RY).clip(0,1)
    u = ((y-s.FLOOR_START)/s.FLOOR_SPAN).clip(0,1)**2
    glow,edge,floor = (np.array(icons.rgb(c,True)) for c in (s.GLOW,s.STAGE,s.STAGE_FLOOR))
    return pixels565(mix(mix(glow,edge,t),floor,u))


@lru_cache(8)
def record_pixels(side):
    """Конверт и пластинка в конечном разрешении. Формула приведена в os_music.h."""
    s = settings(100,True)
    def rgb(c):
        return np.array(icons.rgb(c,True))
    j,i = np.ogrid[:side,:side]
    scale = s.RECORD_REF/side
    x,y = (i+.5)*scale-s.RECORD_REF/2,(j+.5)*scale-s.RECORD_REF/2
    pic = mix(rgb(s.SLEEVE_TOP),rgb(s.SLEEVE_END),j/side)
    def circle(r,c,dy=0,blur=0):
        nonlocal pic
        dist = np.hypot(x,y-dy)-r
        mask = (.5-dist/(2*blur)).clip(0,1)**2 if blur else (.5-dist).clip(0,1)
        pic = mix(pic,rgb(c),mask*((c>>24)/255))
    circle(s.RECORD_R,s.RECORD_SHADE,s.RECORD_SHADE_DY,s.RECORD_SHADE_BLUR)
    circle(s.RECORD_R,s.RECORD_SIDE,s.RECORD_SIDE_DY)
    d = np.hypot(x,y)
    a = abs(np.cos(np.arctan2(y,x)+s.RECORD_ANGLE_100TH/100))
    v = .10+.48*a**9+.18*a**75+.07*np.sin(3*d)+.04*np.sin(.8*d)
    v[d<s.RECORD_CORE_R] *= .5
    v = np.where(d>s.RECORD_EDGE_R,.2+.6*(-y/s.RECORD_R).clip(0,1),v)
    pic = np.where((d<=s.RECORD_R)[...,None],mix(rgb(s.RECORD_BASE),rgb(s.RECORD_SHINE),v.clip(0,1)),pic)
    circle(s.RING_OUT_R,s.RING_OUT)
    circle(s.RING_LIGHT_R,s.RING_LIGHT)
    circle(s.RING_IN_R,s.RING_IN)
    circle(s.LABEL_R,s.LABEL_LIP)
    circle(s.LABEL_R,s.LABEL_FACE,s.LABEL_DY)
    circle(s.HOLE_SHADE_R,s.HOLE_SHADE)
    circle(s.HOLE_R,s.HOLE,s.HOLE_DY)
    return pixels565(pic)


@lru_cache(128)
def soft_mask(w,h,r,blur,alpha):
    """Маска одного BOX. Радиус размытия ограничивает и размер отпечатка."""
    if not blur:
        return rounded(w,h,r,0).point([round(a*alpha/255) for a in range(256)])
    y,x = np.ogrid[-blur:h+blur,-blur:w+blur]
    u,v = abs(x+.5-w/2)-w/2+r,abs(y+.5-h/2)-h/2+r
    dist = np.hypot(u.clip(0),v.clip(0))-r
    coverage = (.5-dist/(2*blur)).clip(0,1)**2
    return Image.fromarray(np.rint(coverage*alpha).astype(np.uint8))


class Music(Viewer):
    def __init__(self,percent=100,light=False,size=None,lang="ru",before=False):
        super().__init__(percent,light,size)
        v = settings(percent,light)
        # Проверяем параметры унаследованных tool, key, field, choice, scroll_bar.
        for key in vars(v).keys() & vars(self.v).keys():
            if key not in ("MIN_H","BAR_H","SEARCH_H","STATE_ICON","CURRENT_FG","RETRY_W","SCROLL_HIT"):
                assert getattr(self.v,key)==getattr(v,key),key
        for key in ("H","R","INSET","GAP","INNER_R","BG","EDGE","FG","ON","ON_FG"):
            assert getattr(v,"TAB_"+key)==getattr(self.s,"CHOICE_"+key)
        self.before = light and before
        self.depth = light and not before
        if light and before:
            vars(v).update(BEFORE)
        if self.depth:
            # Локальная палитра этого экземпляра. Второе действие лежит прямо на полосе.
            self.s.ADD_BG = v.OUTPUT_BG
        self.v = v
        assert self.w>=v.MIN_W and self.h>=v.MIN_H
        self.lang = lang

    def tr(self,ru,en,it):
        return {"ru":ru,"en":en,"it":it}[self.lang]

    def frame(self):
        """Образец оболочки для сравнения с первым окном «Просмотра»."""
        s = self.s
        self.ox = self.oy = 0
        title = self.tr("Музыка","Music","Musica")
        end,y = self.strip("panel","07:24")
        self.widget("panel",end-self.wx.PANEL_W,y,DAY)
        self.box(154,y,176,40,s.TASK_ACTIVE,9)
        self.icon("music_app",174,y+20,24)
        self.text(192,y+20,title)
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
        self.text(x+s.FRAME_TITLE_X,y+15,title)
        self.icon("close",x+w-6-s.FRAME_CLOSE//2,y+16,16,s.NOTE_FG)
        self.ox,self.oy = x+s.FRAME,y+s.FRAME_TOP

    def label(self,x,y,value,room,n,col,file=False):
        short = filename(value,room,n) if file else fit(value,n,room)
        return self.text(x,y,short,n,col,limit=room)

    def paste(self,picture,x,y,r=0):
        w,h = picture.size
        assert 0<=x<x+w<=self.w and 0<=y<y+h<=self.h
        self.pic.paste(picture,(x+self.ox,y+self.oy),rounded(w,h,r,0) if r else None)

    def layer(self,x,y,w,h,color,r,blur=0):
        mask = soft_mask(w,h,r,blur,color>>24)
        self.pic.paste(self.color(color),(self.ox+x-blur,self.oy+y-blur),mask)

    def jacket(self,x,y,d):
        s = self.v
        b,r = s.COVER_OUT,s.COVER_OUT_R
        self.layer(x-b,y+s.COVER_SHADE_DY,d+2*b,d+s.COVER_SHADE_DH,s.COVER_SHADE,r,s.COVER_SHADE_BLUR)
        self.layer(x-b,y+s.COVER_CONTACT_DY,d+2*b,d+2*b,s.COVER_CONTACT,r,s.COVER_CONTACT_BLUR)
        self.box(x-b,y+s.COVER_SIDE_DY,d+2*b,d+2*b,s.COVER_SIDE,r)
        self.box(x-b,y-b,d+2*b,d+s.COVER_RIM_DH,s.COVER_RIM,r)
        b = s.COVER_LIP_OUT
        self.box(x-b,y-b,d+2*b,d+s.COVER_LIP_DH,s.COVER_LIP,s.COVER_LIP_R)

    def background(self,cx,cy):
        if self.depth:
            self.paste(stage_pixels(self.player,self.deck),0,0)
            self.layer(0,0,self.player,1,self.v.STAGE_LIP,0)
            return
        s = self.v
        y,x = np.ogrid[:self.deck,:self.player]
        # Одна неподвижная подложка. Полутон привязан к началу клиента.
        bayer = np.array([[0,8,2,10],[12,4,14,6],[3,11,1,9],[15,7,13,5]])
        fade = np.maximum(0,1-((x-cx)/s.GLOW_RX)**2-((y-cy)/s.GLOW_RY)**2)
        rgb = []
        for a,b,n in zip(self.color(s.STAGE),self.color(s.GLOW),(31,63,31)):
            q = np.floor((a+(b-a)*fade)*n/255+bayer[y%4,x%4]/16)
            rgb.append(np.rint(q*255/n))
        self.paste(Image.fromarray(np.stack(rgb,axis=-1).astype("uint8")),0,0)

    def record(self,x,y,d):
        if self.depth:
            self.paste(record_pixels(d),x,y,self.v.COVER_R)
            tag = self.song.fmt.split(" ")[0]
            if tag:
                self.text(x+12,y+15,tag,self.v.KEY_FONT,self.v.CAPTION)
            return
        s = self.v
        self.box(x,y,d,d,s.SLEEVE,s.COVER_R)
        cx,cy = x+d//2,y+d//2
        def disc(r,body=None,line=None):
            self.box(cx-r,cy-r,r*2,r*2,body,r,line)
        r = d*s.DISC_PERCENT//100
        disc(r,s.DISC,s.GROOVE)
        for k in range(1,s.RINGS+1):
            disc(r-k*d//s.RING_DIV,line=s.GROOVE)
        disc(d//7,line=s.GROOVE)
        disc(d//10,s.SIGNAL)
        disc(d//30,s.DISC)
        tag = self.song.fmt.split(" ")[0]
        if tag:
            self.text(x+12,y+15,tag,s.KEY_FONT,s.CAPTION)

    def meter(self,x,bottom,room,h):
        s,t = self.v,self.song
        w = room
        n = t.channels or s.BANDS
        assert s.CHANNELS_MIN<=n<=s.CHANNELS_MAX if t.channels else s.BANDS<=n<=s.BANDS_MAX
        label = self.tr("Уровни каналов","Channel levels","Livelli dei canali") if t.channels else self.tr("Спектр","Spectrum","Spettro")
        note = str(n) if t.channels else self.tr("40 Гц – 20 кГц","40 Hz – 20 kHz","40 Hz – 20 kHz")
        y = bottom-h-s.METER_LABEL_DY
        self.text(x,y,label,s.KEY_FONT,s.CAPTION,limit=w-width(note,s.KEY_FONT)-s.GAP)
        self.text(x+w,y,note,s.KEY_FONT,s.CAPTION,"r")
        if self.depth:
            dx = x-s.METER_PAD_X
            dy = bottom-h-s.METER_PAD_TOP
            dw = w+2*s.METER_PAD_X
            dh = h+s.METER_PAD_TOP+s.METER_PAD_BOTTOM
            r = s.METER_WELL_R
            self.layer(dx,dy+s.METER_LIP_DY,dw,dh,s.METER_LIP,r)
            self.box(dx,dy,dw,dh,s.METER_EDGE,r)
            self.box(dx+1,dy+1,dw-2,dh-2,s.METER_RECESS,r-1)
            inset = s.METER_FLOOR_DY
            self.box(dx+1,dy+inset,dw-2,dh-inset-1,s.METER_FLOOR,r-1)
            # Единый цвет вплоть до верхнего края области обновления.
            self.box(x,bottom-h,w,h,s.METER_FLOOR)
        else:
            self.box(x,bottom,w,s.RULE,s.LINE)
        idle = self.state in ("paused","ended")
        gap = s.CHANNEL_GAP if n<=8 else s.BAND_GAP
        # Условные снимки уровней. В каждом столбце только тело и отметка пика.
        bands = [23,36,52,41,67,86,74,57,38,44,55,43,35,52,72,61,
                 56,34,41,49,46,57,63,43,34,25,37,29,25,17,13,7]
        levels = [76,39,62,54,23,36,82,57,38,68,49,55,26,43,69,32]
        for i in range(n):
            a = x+i*(w+gap)//n
            b = x+(i+1)*(w+gap)//n-gap
            v = levels[i%16] if t.channels else bands[i]
            body = v*(h-2*s.PEAK_H)//100
            peak = min(h,body+s.PEAK_H+2+i*7%5)
            assert x<=a<b<=x+w and peak<=h
            if idle:
                self.box(a,bottom-s.PEAK_H,b-a,s.PEAK_H,s.GROOVE)
            else:
                self.box(a,bottom-body,b-a,body,s.METER)
                self.box(a,bottom-peak,b-a,s.PEAK_H,s.METER_PEAK if self.depth else s.SIGNAL)

    def parts(self,x,cy,room):
        s,t = self.v,self.song
        label = f"{t.fmt} · песня {t.part} из {t.parts}"
        r = x+room
        for i,k in enumerate(("right","left")):
            r -= s.PART_W
            if self.depth:
                self.cap(r,cy-s.PART_H//2,s.PART_W,s.PART_H)
            else:
                self.box(r,cy-s.PART_H//2,s.PART_W,s.PART_H,s.BUTTON_BG,s.PART_R)
            self.icon(k,r+s.PART_W//2,cy,s.PART_ICON,s.FG)
            r -= s.ICON_GAP
        self.label(x,cy,label,r-x,s.BODY,s.INK)

    def message(self,x,y,w,h,r,state):
        s = self.v
        edge,body = {
            "playing":(s.STATUS_LIVE_EDGE,s.STATUS_LIVE_FACE),
            "paused":(s.STATUS_WAIT_EDGE,s.WAIT_BG),
            "loading":(s.STATUS_WAIT_EDGE,s.WAIT_BG),
            "error":(s.STATUS_ERROR_EDGE,s.ERROR_BG)
        }.get(state,(s.STATUS_IDLE_EDGE,s.STATUS_IDLE_FACE))
        self.layer(x,y+s.STATUS_LIP_DY,w,h,s.STATUS_LIP,r)
        self.box(x,y,w,h,edge,r)
        self.box(x+1,y+1,w-2,h-2,body,r-1)

    def info(self,x,y,room,height):
        s,t,state = self.v,self.song,self.state
        small = height<s.META_SHORT_H
        def at(k):
            return y+getattr(s,k+"_CY"+("_SMALL" if small else ""))
        status,key,color = {
            "playing":(self.tr("ИГРАЕТ","PLAYING","IN RIPRODUZIONE"),"bars",s.SIGNAL),
            "paused":("ПАУЗА","pause",s.WAIT),
            "loading":("ЧИТАЮ ФАЙЛ","clock",s.WAIT),
            "error":("ОШИБКА","warning",s.ERROR),
            "empty":("НЕТ ПЕСНИ","music",s.CAPTION),
            "ended":("ПЕСНЯ ЗАКОНЧИЛАСЬ","tick",s.CAPTION)
        }[state]
        cy = y+s.STATE_CY
        if self.depth:
            span = s.STATE_ICON+s.STATE_GAP+width(status,s.KEY_FONT)+2*s.STATUS_PAD
            self.message(x-s.STATUS_PAD,cy-s.STATUS_TOP,span,s.STATUS_H,s.STATUS_R,state)
        self.icon(key,x+s.STATE_ICON//2,cy+s.STATUS_ICON_DY,s.STATE_ICON,color)
        a = x+s.STATE_ICON+s.STATE_GAP
        end = x+room
        if state!="empty":
            count = self.tr(f"{self.current+1} из {len(self.queue)}",f"{self.current+1} of {len(self.queue)}",
                            f"{self.current+1} di {len(self.queue)}")
            end -= self.text(end,cy,count,s.KEY_FONT,s.CAPTION,"r")+s.GAP
        self.text(a,cy,status,s.KEY_FONT,color,limit=end-a)
        if state=="empty":
            self.text(x,at("NAME"),"Выберите песню",s.TITLE,s.INK,limit=room)
            self.text(x,at("ARTIST")+4,"Откройте её в «Файлах»",s.BODY,s.CAPTION,limit=room)
            self.text(x,at("ALBUM")+6,"или перетащите сюда.",s.BODY,s.CAPTION,limit=room)
            self.tool(x,y+height-24,202,"list","Библиотека","focus",main=True)
            return
        self.label(x,at("NAME"),t.title,room,s.TITLE,s.INK,not t.artist)
        self.label(x,at("ARTIST"),t.artist,room,s.LABEL,s.SIGNAL)
        self.label(x,at("ALBUM"),t.album,room,s.BODY,s.CAPTION)
        if t.parts:
            self.parts(x,at("FORMAT"),room)
        else:
            self.label(x,at("FORMAT"),t.fmt,room,s.BODY,s.INK)
        bottom = y+height
        if state in ("loading","error"):
            error = state=="error"
            cy = bottom-s.NOTICE_H//2
            if self.depth:
                self.message(x,bottom-s.NOTICE_H,room,s.NOTICE_H,s.NOTICE_R,state)
                stripe = s.NOTICE_ERROR_MARK if error else s.NOTICE_WAIT_MARK
                self.box(x,cy-s.NOTICE_MARK_H//2,s.STRIPE,s.NOTICE_MARK_H,stripe,s.NOTICE_MARK_R)
            else:
                self.box(x,bottom-s.NOTICE_H,room,s.NOTICE_H,s.ERROR_BG if error else s.WAIT_BG,s.NOTICE_R)
                self.box(x,cy-16,s.STRIPE,32,color,1)
            message = self.error if error else "Читаю с карты SD…"
            space = room-2*s.PAD-s.CELL
            n = s.BODY if width(message,s.BODY)<=space else s.KEY_FONT
            self.text(x+s.PAD,cy,message,n,color,limit=space)
            if error:
                self.tool(x+room-s.CELL-6,cy,s.CELL,"restart",plain=True)
        else:
            self.meter(x,bottom,room,s.METER_H_SMALL if small else s.METER_H)

    def cap(self,x,y,w,h,state="",kind="normal",on=False):
        """Слои внутри прежней ячейки. Значки и текст всегда остаются на месте."""
        s = self.v
        play = kind=="play"
        r = s.PLAY_R if play else s.KEYCAP_R
        t = s.CAP_INSET
        if state=="focus":
            b = s.FOCUS_OUT
            self.box(x-b,y-b,w+2*b,h+2*b,s.CAP_LIGHT,r+b,s.CAP_FOCUS,s.FOCUS_LINE)
        if state=="off":
            self.box(x,y,w,h,s.OFF_EDGE,r)
            self.box(x+t,y+t,w-2*t,h-2*t,s.OFF_FACE,r-t)
            return
        if state=="press":
            edge,well,face = ((s.PLAY_DOWN_EDGE,s.PLAY_DOWN_WELL,s.PLAY_DOWN_FACE)
                              if play else (s.DOWN_EDGE,s.DOWN_WELL,s.DOWN_FACE))
            self.box(x,y,w,h,edge,r)
            self.box(x+t,y+s.CAP_FACE_DY,w-2*t,h+s.CAP_LIGHT_DH,well,r-t)
            self.box(x+t,y+s.CAP_DOWN_DY,w-2*t,h+s.CAP_FACE_DH,face,r-t)
            return
        shadow,edge,light,face = s.CAP_SHADE,s.CAP_EDGE,s.CAP_LIGHT,s.CAP_FACE
        if play:
            shadow,edge,light,face = s.PLAY_SHADE,s.PLAY_EDGE,s.PLAY_LIGHT,s.PLAY_FACE
        elif kind=="main":
            shadow,edge,light,face = None,s.MAIN_EDGE,s.MAIN_LIGHT,s.MAIN_FACE
        elif on:
            edge,face = s.ON_EDGE,s.ON_FACE
        elif kind=="soft":
            shadow,edge,face = s.SOFT_SHADE,s.SOFT_EDGE,s.SOFT_FACE
        hot = state=="hover"
        if hot:
            shadow,light = s.HOT_SHADE,s.CAP_LIGHT
            edge,face = (s.PLAY_HOT_EDGE,s.PLAY_HOT_FACE) if play else (s.HOT_EDGE,s.HOT_FACE)
        if shadow:
            self.layer(x+s.CAP_SHADE_DX,y+s.CAP_SHADE_DY,w+s.CAP_SHADE_DW,h+s.CAP_SHADE_DH,
                       shadow,r,s.CAP_SHADE_BLUR)
        self.box(x,y,w,h,edge,r)
        self.box(x+t,y+t,w-2*t,h+s.CAP_LIGHT_DH,light,r-t)
        self.box(x+t,y+s.CAP_FACE_DY,w-2*t,h+s.CAP_FACE_DH,face,r-t)
        if play:
            b = s.PLAY_GLEAM_INSET
            self.layer(x+b,y+b,w-2*b,h//s.PLAY_GLEAM_DIV,
                       s.PLAY_HOT_GLEAM if hot else s.PLAY_GLEAM,s.PLAY_GLEAM_R)
            if not hot:
                self.layer(x+s.PLAY_LIP_X,y+s.PLAY_LIP_Y,w-2*s.PLAY_LIP_X,s.PLAY_LIP_H,
                           s.PLAY_LIP,s.PLAY_LIP_R)
        if on:
            self.box(x+(w-s.MARK_W)//2,y+h-s.CAP_MARK_BOTTOM,s.MARK_W,s.MARK_H,s.ON_MARK,1)

    def mode_button(self,x,cy,key,state,on):
        s = self.v
        y = cy-s.BUTTON_H//2
        area = x,y,s.CELL,s.BUTTON_H
        edge,face,ink = s.MODE_EDGE,s.MODE_BASE,s.MODE_INK
        if state=="off":
            edge,face,ink = s.MODE_OFF_EDGE,s.MODE_OFF,s.MODE_OFF_INK
        elif on:
            face = s.MODE_HOT_ON if state=="hover" else s.MODE_DOWN_ON if state=="press" else s.MODE_ON
            edge,ink = None,s.MODE_ON_INK
        elif state in ("hover","press"):
            edge = s.FOCUS
            face = s.MODE_HOT if state=="hover" else s.MODE_DOWN
        self.box(*area,face,s.MODE_R,edge,s.MODE_BORDER)
        self.focus(*area,s.MODE_R,state)
        dx = s.SOUND_DX if key=="sound" else 0
        self.icon(key,x+s.CELL//2+dx,cy,s.ICON,ink)

    def tool(self,x,cy,w,key,label="",state="",on=False,plain=False,main=False,n=None):
        s = self.v
        if not self.before and not label and key in ("shuffle","repeat","repeat_one","level","sound","mute","list"):
            assert w==s.CELL
            return self.mode_button(x,cy,key,state,on)
        dx = getattr(s,"PAIR_"+key.upper()+"_DX",0) if label else 0
        if not self.depth:
            return super().tool(x,cy,w,key,label,state,on,plain,main,n,content_dx=dx)
        if key=="restart":
            x += (w-s.RETRY_W)//2
            w = s.RETRY_W
        if on or not plain or key=="restart" or state in ("focus","hover","press"):
            kind = "main" if main else "normal"
            if state!="off" or not label:
                self.cap(x,cy-s.BUTTON_H//2,w,s.BUTTON_H,state,kind,on)
        ink = s.DISABLED if state=="off" else s.PRESS_FG if main else s.FOCUS if on else s.BUTTON_FG
        n = n or s.ICON
        total = n+(s.ICON_GAP+width(label,s.BODY) if label else 0)
        a = x+(w-total)//2+dx
        assert a>=x+6,(key,label,w,total)
        self.icon(key,a+n//2,cy,n,ink)
        if label:
            self.text(a+n+s.ICON_GAP,cy,label,s.BODY,ink)

    def launch(self,cx,cy,playing,state):
        s = self.v
        area = cx-s.PLAY_W//2,cy-s.PLAY_H//2,s.PLAY_W,s.PLAY_H
        enabled = state!="off"
        if self.depth:
            self.cap(*area,state,"play")
        else:
            self.box(*area,s.SIGNAL if enabled else s.FIELD_BG,s.PLAY_R)
        self.icon("pause" if playing else "play",cx,cy,s.PLAY_ICON,
                  s.PLAY_FG if enabled else s.DISABLED)
        if not self.depth:
            self.focus(*area,s.PLAY_R,state)

    def inset_rail(self,a,cy,track,fraction,color,state):
        s = self.v
        b,r = s.RAIL_OUT,s.RAIL_EDGE_R
        self.box(a-b,cy-s.RAIL_TOP,track+2*b,s.RAIL_LIP_H,s.RAIL_LIP,r)
        self.box(a-b,cy-s.RAIL_TOP,track+2*b,s.RAIL_EDGE_H,s.RAIL_EDGE,r)
        self.box(a,cy+s.RAIL_FLOOR_DY,track,s.RAIL_FACE_H,s.RAIL_FLOOR,s.RAIL_FACE_R)
        if fraction is None:
            return
        assert 0<=fraction<=1
        length = round(track*fraction)
        vol = color in (s.VOLUME,s.DISABLED)
        edge,face = (s.VOL_EDGE,s.VOL_FACE) if vol else (s.TIME_EDGE,s.TIME_FACE)
        if color==s.WAIT:
            edge,face = s.LOAD_EDGE,s.LOAD_FACE
        elif color==s.DISABLED:
            edge,face = s.CAPTION,s.DISABLED
        if length:
            self.box(a,cy-s.TRACK//2,length,s.TRACK,edge,min(length,s.TRACK)//2)
            self.box(a,cy+s.RAIL_FLOOR_DY,length,s.RAIL_FACE_H,face,min(length//2,s.RAIL_FACE_R))
        if state=="off":
            return
        cx = a+length
        g,k,f = s.GRIP_EDGE_R,s.GRIP_RING_R,s.GRIP_FACE_R
        if state=="press":
            dy = s.GRIP_DRAG_DY
            self.box(cx-g,cy-g,2*g,2*g,s.VOL_DRAG_EDGE if vol else s.TIME_DRAG_EDGE,g)
            self.box(cx-k,cy-k+dy,2*k,2*k-dy,s.GRIP_DRAG_RING,k-dy)
            self.box(cx-f,cy-f+dy,2*f,2*f,s.VOL_DRAG_FACE if vol else s.TIME_DRAG_FACE,f)
            return
        if state=="hover":
            r = s.GRIP_HALO_R
            self.layer(cx-r,cy-r,2*r,2*r,s.VOL_HALO if vol else s.TIME_HALO,r)
            face = s.VOL_HOT_FACE if vol else s.TIME_HOT_FACE
        self.layer(cx-g,cy-g+s.GRIP_SHADE_DY,2*g,2*g,s.GRIP_SHADE,g,s.GRIP_SHADE_BLUR)
        self.box(cx-g,cy-g,2*g,2*g,edge,g)
        self.box(cx-k,cy-k,2*k,2*k,s.GRIP_RING,k)
        self.box(cx-f,cy-f,2*f,2*f,face,f)
        self.layer(cx+s.GRIP_LIP_DX,cy+s.GRIP_LIP_DY,s.GRIP_LIP_W,s.GRIP_LIP_H,s.GRIP_LIP,s.GRIP_LIP_R)

    def rail(self,x,cy,w,fraction,color,state=""):
        s = self.v
        g = s.GRIP
        track = w-g
        a = x+g//2
        self.focus(x,cy-s.HIT_H//2,w,s.HIT_H,s.BUTTON_R,state)
        if self.depth:
            return self.inset_rail(a,cy,track,fraction,color,state)
        self.box(a,cy-s.TRACK//2,track,s.TRACK,s.TRACK_BG,s.TRACK//2)
        if fraction is None:
            return
        assert 0<=fraction<=1
        length = round(track*fraction)
        if length:
            self.box(a,cy-s.TRACK//2,length,s.TRACK,color,min(length,s.TRACK)//2)
        if state=="off":
            return
        cx = a+length
        if state=="hover":
            d = g+2*self.s.HOVER_OUT
            self.box(cx-d//2,cy-d//2,d,d,s.HOVER,d//2)
        self.box(cx-g//2,cy-g//2,g,g,color,g//2)
        if state=="press":
            d = s.PRESS_DOT
            self.box(cx-d//2,cy-d//2,d,d,s.PLAY_FG,d//2)

    def transport(self,pad,bottom):
        s,t,state = self.v,self.song,self.state
        cx = self.player//2
        cy = self.deck-(s.CONTROL_BOTTOM_SMALL if self.deck<s.DECK_SHORT else s.CONTROL_BOTTOM)
        y = (bottom+cy-s.PLAY_H//2+s.TIME_DY)//2
        assert y-s.TIME_DY-bottom>=14 and cy-y>=s.PLAY_H//2+s.HIT_H//2
        enabled = state not in ("empty","loading","error")
        off = "" if enabled else "off"
        elapsed = t.length if state=="ended" else t.elapsed
        show_time = enabled or (self.depth and state=="error")
        fraction = elapsed/t.length if show_time and t.length else None
        ink = s.SIGNAL
        if state=="loading":
            fraction,ink = .45,s.WAIT
            self.text(pad,y-s.TIME_DY,"45 %",s.LABEL,ink)
        elif state!="empty":
            self.text(pad,y-s.TIME_DY,clock(elapsed),s.LABEL,s.INK)
            if t.length:
                self.text(self.player-pad,y-s.TIME_DY,clock(t.length),s.LABEL,s.CAPTION,"r")
        rail_state = "" if show_time else off
        self.rail(pad,y,self.player-2*pad,fraction,ink,"press" if self.seek else rail_state)
        for sign,key in ((-1,"prev"),(1,"next")):
            self.tool(cx+sign*s.SKIP_DX-s.CELL//2,cy,s.CELL,key,
                      state="off" if state=="empty" else "",n=s.NAV_ICON)
        self.tool(cx-s.MODE_DX-s.CELL//2,cy,s.CELL,"shuffle",state=off,on=self.shuffle,plain=True)
        self.tool(cx+s.MODE_DX-s.CELL//2,cy,s.CELL,"repeat_one" if self.repeat==2 else "repeat",
                  state=off,on=self.repeat>0,plain=True)
        self.launch(cx,cy,state=="playing","focus" if state=="paused" else off)
        if self.seek:
            self.seek_pos = pad+s.GRIP//2+round(fraction*(self.player-2*pad-s.GRIP)),y

    def stage(self):
        x,y,d = self.pad,self.top,self.art
        ay = y+(self.block_h-d)//2
        self.background(x+d//2,ay+d//2)
        s = self.v
        b = s.COVER_EDGE
        x += s.COVER_SHIFT
        if self.depth:
            self.jacket(x,ay,d)
        else:
            self.box(x-b,ay-b,d+2*b,d+2*b,s.RIM,s.COVER_R+b)
        if self.song.cover<0:
            self.record(x,ay,d)
        else:
            self.paste(cover(self.song.cover,d),x,ay,s.COVER_R)
        start = self.pad+d+self.gap
        self.info(start,y,self.player-self.pad-start,self.block_h)
        self.transport(self.pad,y+self.block_h)


    def dropdown(self,x,cy,w,icon,label,active=False):
        s = self.v
        y = cy-s.BUTTON_H//2
        if self.depth:
            self.cap(x,y,w,s.BUTTON_H,on=active)
        else:
            self.box(x,y,w,s.BUTTON_H,s.BUTTON_BG,s.BUTTON_R)
        a,b = x+s.ROUTE_PAD,x+w-s.ROUTE_PAD
        if icon:
            self.icon(icon,a+s.ICON//2,cy,s.ICON,s.FOCUS if active else s.FG)
            a += s.ICON+s.ICON_GAP
        self.icon("up" if active else "down",b-s.ARROW//2+s.DROPDOWN_DX,cy,s.ARROW,s.FG)
        room = b-a-s.ARROW-s.ICON_GAP
        if not icon or room>=s.ROUTE_TEXT_MIN:
            self.label(a,cy,label,room,s.BODY,s.FG)
        if active and not self.depth:
            self.box(x+(w-s.MARK_W)//2,y+s.BUTTON_H-s.MARK_H-s.MARK_BOTTOM,
                     s.MARK_W,s.MARK_H,s.FOCUS,1)

    def output_strip(self,y,h):
        s = self.v
        self.box(0,y,self.w,h,s.OUTPUT_BG)
        self.box(0,y,self.w,s.RULE,s.OUTPUT_LINE)
        self.box(0,y+s.OUTPUT_LIP_DY,self.w,s.RULE,s.OUTPUT_LIP)

    def normalizer(self,x,cy,enabled,state=""):
        s = self.v
        self.tool(x,cy,s.CELL,"level",state=state,on=enabled,plain=True)
        if enabled:
            return self.tr("Нормализатор включён · N","Normalizer on · N","Normalizzatore attivo · N")
        return self.tr("Нормализатор выключен · N","Normalizer off · N","Normalizzatore disattivato · N")

    def bar(self):
        s = self.v
        y = self.deck
        cy = y+s.BAR_H//2
        if self.depth:
            self.output_strip(y,s.BAR_H)
        else:
            self.box(0,y,self.w,s.BAR_H,s.BAR)
            self.box(0,y,self.w,s.RULE,s.LINE)
        r = self.player-s.PAD
        self.tool(r-s.CELL,cy,s.CELL,"list",on=bool(self.side),plain=True)
        r -= s.CELL+s.PAD
        icon,label = ROUTES[self.route]
        if self.route=="system":
            label = self.tr("ЦАП VDAC4 · как в ОС","VDAC4 DAC · System","DAC VDAC4 · Sistema")
        elif self.route=="dac":
            label = self.tr("ЦАП VDAC4","VDAC4 DAC","DAC VDAC4")
        # Решает фактический выход, в том числе при заранее выбранных картах.
        level = not self.before and (self.state=="empty" or icon!="evo_card")
        w,vol = bar_widths(s,self.player,level)
        room = w-2*(s.ROUTE_PAD+s.ICON_GAP)-s.ICON-s.ARROW
        if self.route in ("system","dac") and width(label,s.BODY)>room:
            label = self.tr("ЦАП VDAC4","VDAC4 DAC","DAC VDAC4")
            if width(label,s.BODY)>room:
                label = "VDAC4"
        if icon=="evo_card" and width(label,s.BODY)>room:
            label = label.removesuffix(" · Evo")
        self.output_field = (s.PAD,cy-s.BUTTON_H//2,w,s.BUTTON_H)
        self.dropdown(s.PAD,cy,w,icon,label,self.popup in ("output","evo_output","detect","offline"))
        x = r-s.PERCENT_W-s.ICON_GAP-vol
        sound = x-s.CELL
        if not self.before:
            sound -= s.SOUND_GAP
        self.level_tip = None
        if level:
            left = (s.PAD+w+sound-s.CELL)//2
            center = self.player//2-s.CELL//2
            if not self.side and s.PAD+w+s.LEVEL_GAP <= center <= sound-s.CELL-s.LEVEL_GAP:
                left = center
            assert left>=s.PAD+w+s.PAD//2
            hint = self.normalizer(left,cy,self.normalize,self.level_state)
            self.level_tip = left+s.CELL//2,cy-s.BUTTON_H//2,hint
        self.tool(sound,cy,s.CELL,"mute" if self.mute else "sound",on=self.mute,plain=True)
        self.rail(x,cy,vol,.72,s.DISABLED if self.mute else s.VOLUME)
        self.text(r,cy+s.NUMBER_DY,"72 %",s.BODY,s.NOTE if self.mute else s.FG,"r",s.PERCENT_W)

    def row_box(self,cy,current=False,focus=False,hover=False,selected=False):
        s = self.v
        x = self.w-self.side+s.ROW_PAD
        y = cy-s.ROW_H//2
        w = self.side-s.ROW_PAD-s.ROW_RIGHT
        if self.depth:
            if current or selected or hover:
                if current:
                    edge,face = s.LIST_LIVE_EDGE,s.LIST_LIVE_FACE
                elif selected:
                    edge,face = s.LIST_SEL_EDGE,s.LIST_SEL_FACE
                else:
                    edge,face = s.LIST_HOT_EDGE,s.LIST_HOT_FACE
                self.box(x,y,w,s.ROW_H,edge,s.LIST_R)
                self.box(x+1,y+1,w-2,s.ROW_H-2,face,s.LIST_R-1)
            if current:
                self.box(x,cy-s.LIST_MARK_H//2,s.STRIPE,s.LIST_MARK_H,s.LIST_LIVE_MARK,s.LIST_MARK_R)
            if focus:
                b = s.FOCUS_LINE
                self.box(x-b,y-b,w+2*b,s.ROW_H+2*b,None,s.LIST_R+b,s.CAP_FOCUS,b)
        else:
            if current or hover:
                self.box(x,y,w,s.ROW_H,s.CURRENT if current else s.HOVER,s.ROW_R)
            if current:
                self.box(x,cy-14,s.STRIPE,28,s.CURRENT_FG,1)
            if focus:
                self.focus(x,y,w,s.ROW_H,s.ROW_R,"focus",s.FOCUS_LINE)
        return x,x+w-s.ROW_END

    def queue_row(self,i,cy,row,*,hover=False,selected=None):
        s = self.v
        title,artist,seconds = row
        current = i==self.current
        missing = self.missing and i in (1,5)
        focused = i==self.selection
        x,r = self.row_box(cy,current,focused,hover or (self.drag and i==3),
                           focused if selected is None else selected)
        tone = s.DISABLED if missing else s.CURRENT_FG if current else s.FG
        note = s.DISABLED if missing else s.NOTE
        cell = x+s.ROW_CX
        if current:
            symbol = {"playing":"bars","paused":"pause","loading":"clock",
                      "error":"warning","ended":"tick"}[self.state]
            self.icon(symbol,cell,cy,s.ROW_ICON,s.ALERT if self.state=="error" else tone)
        elif missing:
            self.icon("warning",cell,cy,s.ROW_ICON,s.DISABLED)
            artist = "Диск вынули" if i==1 else "Такой формат ОС не знает"
        else:
            self.text(cell,cy+s.NUMBER_DY,f"{i+1:02}",s.KEY_FONT,note,"c",s.ROW_TEXT)
        time = "…" if self.missing and i==4 else clock(seconds)
        r -= self.text(r,cy+s.NUMBER_DY,time,s.BODY,tone if current else note,"r")+s.GAP
        a = x+s.ROW_TEXT
        self.label(a,cy-s.ROW_DY if artist else cy,title,r-a,s.BODY,tone,not artist)
        if artist:
            self.label(a,cy+s.ROW_DY,artist,r-a,s.KEY_FONT,note)
        if focused:
            self.action_y = cy
        if self.drag and i==1:
            self.box(x,cy+s.ROW_STEP//2-s.INSERT_H//2,self.w-x-s.ROW_RIGHT,s.INSERT_H,s.INSERT)
            self.box(x-2,cy+s.ROW_STEP//2-3,6,6,s.INSERT,3)
            self.drop_at = x+s.ROW_TEXT+174,cy+s.ROW_STEP//2

    def library_row(self,i,cy,row):
        s = self.v
        title,detail,art = row
        x,r = self.row_box(cy,focus=self.selection==i,selected=self.selection==i)
        if art=="folder":
            self.icon("folder",x+s.ROW_CX,cy,28)
        else:
            self.paste(cover(art,s.THUMB),x+s.ROW_CX-s.THUMB//2,cy-s.THUMB//2,s.THUMB_R)
        a = x+s.LIB_TEXT
        r += s.ROW_END-(s.ROW_CX-s.THUMB//2)
        for icon in ("plus","play"):
            r -= s.LIB_CELL
            px = r+s.LIB_CELL//2
            hover = self.popup=="tip" and i==1 and icon=="plus"
            if hover:
                if self.depth:
                    self.cap(r,cy-s.LIB_CELL//2,s.LIB_CELL,s.LIB_CELL,"hover")
                else:
                    self.box(r,cy-s.LIB_CELL//2,s.LIB_CELL,s.LIB_CELL,s.HOVER,s.BUTTON_R,s.EDGE)
                self.tip_xy = px,cy-s.LIB_CELL//2
            if icon=="plus":
                self.box(px-7,cy-1,14,2,s.FOCUS,1)
                self.box(px-1,cy-7,2,14,s.FOCUS,1)
            else:
                self.icon(icon,px,cy,s.LIB_ICON,s.CURRENT_FG)
        self.label(a,cy-s.ROW_DY,title,r-a-s.ICON_GAP,s.BODY,s.FG)
        self.label(a,cy+s.ROW_DY,detail,r-a-s.ICON_GAP,s.KEY_FONT,s.NOTE)

    def library(self,left):
        s = self.v
        search = self.tab=="search"
        query = "Море" if search else self.tr("Поиск по названию","Search by title","Cerca per titolo")
        self.field(left+s.PAD,s.TABS_H+s.SEARCH_H//2,self.side-2*s.PAD,query,
                   "focus" if search else "",search=True,placeholder=not search,clear=search)
        if self.depth and search:
            # В ОС рамка языка — часть общей функции поля при нескольких раскладках.
            cx = self.w-s.PAD-s.LANG_RIGHT-s.LANG_W//2
            cy = s.TABS_H+s.SEARCH_H//2
            self.box(cx-s.LANG_W//2,cy-s.LANG_H//2,s.LANG_W,s.LANG_H,None,s.LANG_R,s.FIELD_EDGE)
            self.text(cx,cy,"RU",s.KEY_FONT,s.TEXT,"c")
        cy = s.TABS_H+s.SEARCH_H+s.FILTER_H//2
        kind = {"songs":self.tr("Песни","Songs","Brani"),"search":"Песни",
                "albums":self.tr("Альбомы","Albums","Album"),"artists":"Исполнители",
                "folders":"Папки"}[self.tab]
        self.filter_field = (left+s.PAD,cy-s.BUTTON_H//2,s.FILTER_W,s.BUTTON_H)
        self.dropdown(left+s.PAD,cy,s.FILTER_W,None,kind,self.popup=="filter")
        caption = self.tr("Ищу музыку… 214","Scanning… 214","Cerco musica… 214")
        if search:
            caption = "Найдено 5"
        if self.tab in ("albums","artists","folders"):
            caption = {"albums":"24","artists":"36","folders":"11"}[self.tab]
        self.text(self.w-s.PAD,cy,caption,s.KEY_FONT,s.NOTE,"r",
                  self.side-2*s.PAD-s.FILTER_W-s.ICON_GAP)
        if self.tab=="albums":
            return [("Восемь островов","Контур 8 · 1994",4),("Карманный порт","Лунная почта · 1991",2),
                    ("На краю волны","Тихая орбита · 2026",0),("Небо из бумаги","Нора Лето · 2025",1),
                    ("Рельсы","Фаза 9 · 2003",3),("Сигналы","Порт 47 · 1998",5)],24
        if self.tab=="artists":
            return [("Контур 8","12 песен",4),("Лунная почта","9 песен",2),
                    ("Нора Лето","14 песен",1),("Тихая орбита","28 песен",0),
                    ("Фаза 9","8 песен",3),("Фонари на дне","7 песен",5)],36
        if self.tab=="folders":
            return [(name,path,"folder") for name,path in [
                ("Альбомы","D:/Звук · 42 песни"),("Демо","B:/ZX · 7 песен"),
                ("Избранное","SD:/ · 63 песни"),("Модули","USB:/Архив · 26 песен"),
                ("Новые записи","D:/ · 9 песен"),("Эфир","D:/Звук · 8 песен")]],11
        if search:
            return [("Море после шести","Тихая орбита",0),("Море фонарей","Лунная почта",2),
                    ("Синее море во дворе","Нора Лето",1),("Мореход","Порт 47",5),
                    ("Там, где море","Фаза 9",3)],5
        return [("Берег на двоих","Нора Лето",1),("Вода в иллюминаторе","Тихая орбита",0),
                ("Дверь в июль","Фаза 9",3),("Звёздный паром","Контур 8",4),
                ("Карта течений","Лунная почта",2),("Кедровый мост","Вектор мая",5),
                ("Медный спутник","Порт 47",5),("Море после шести","Тихая орбита",0)],214

    def list_tools(self,left,y,library):
        s = self.v
        cy = (y+(self.deck if self.side==self.w else self.h-s.FOOT_H))//2
        if library:
            a = self.tr("Играть всё","Play all","Riproduci tutto")
            b = self.tr("Всё в очередь","Queue all","Aggiungi tutto")
        else:
            a = self.tr("Перемешать","Shuffle queue","Mescola coda")
            b = self.tr("Очистить","Clear","Svuota")
        w = (self.side-2*s.PAD-s.GAP)//2
        off = "off" if self.state=="empty" and not library else ""
        x = left+s.PAD
        self.tool(x,cy,w,"play" if library else "shuffle",a,off)
        x += w+s.GAP
        if library:
            self.button(x,cy,w,b,kind="add",content_dx=s.PAIR_PLUS_DX)
        else:
            self.tool(x,cy,w,"trash",b,off,plain=True)

    def tabs(self,left,titles,active):
        s = self.v
        self.box(left,0,self.side,s.TABS_H,s.TABS_PAPER)
        self.box(left,s.TABS_H-1,self.side,s.RULE,s.TABS_LINE)
        self.layer(left,s.TABS_H,self.side,s.TABS_SHADE_H,s.TABS_SHADE,0)
        if left:
            self.box(left,0,s.RULE,self.deck,s.TABS_LINE)
            self.box(self.w-s.RULE,0,s.RULE,self.deck,s.TABS_LINE)
            self.box(left,self.deck,s.RULE,s.BAR_H,s.OUTPUT_SPLIT)
        x,cy,w,h = left+s.PAD,s.TABS_H//2,self.side-2*s.PAD,s.TAB_H
        y,r,t,g = cy-h//2,s.TAB_R,s.TAB_INSET,s.TAB_GAP
        self.box(x,y+s.TABS_LIP_DY,w,h,s.TABS_LIP,r)
        self.box(x,y,w,h,s.TABS_EDGE,r)
        self.box(x+1,y+1,w-2,h-2,s.TABS_RECESS,r-1)
        b = s.TABS_FLOOR_DY
        self.box(x+1,y+b,w-2,h-b-1,s.TABS_FLOOR,r-2)
        for i,label in enumerate(titles):
            a = x+t+(w-2*t+g)*i//2
            end = x+t+(w-2*t+g)*(i+1)//2-g
            if i==active:
                self.cap(a,y+t,end-a,h-2*t)
                self.box((a+end-s.MARK_W)//2,y+h-t-s.TABS_MARK_BOTTOM,s.MARK_W,s.MARK_H,s.ON_MARK,1)
            self.text((a+end)//2,cy,label,s.BODY,s.TAB_ON_FG if i==active else s.TAB_FG,"c",end-a-8)

    def panel(self):
        s,t = self.v,self.song
        left = self.w-self.side
        library = self.tab!="queue"
        end = self.deck-s.LIST_BAR_H if left==0 else self.deck
        self.box(left,0,self.side,end,s.PAPER)
        count = 0 if self.state=="empty" else len(self.queue)
        titles = [self.tr("Очередь","Queue","Coda")+f" · {count}",self.tr("Библиотека","Library","Raccolta")]
        if self.depth:
            self.tabs(left,titles,int(library))
        else:
            self.box(left,0,self.side,s.TABS_H,s.BAR)
            self.box(left,s.TABS_H-1,self.side,s.RULE,s.LINE)
            if left:
                self.box(left,0,s.RULE,self.h-s.FOOT_H,s.LINE)
            self.choice(self.w-s.PAD,s.TABS_H//2,self.side-2*s.PAD,titles,int(library))
        top = s.TABS_H
        if library:
            rows,total = self.library(left)
            top += s.SEARCH_H+s.FILTER_H
        else:
            rows,total = list(self.queue),count
            rows[self.current] = t.title,t.artist,t.length
            if self.missing:
                rows[5] = "valley_03.xyz","",None
        visible = min(total,(end-top)//s.ROW_STEP)
        first = min(self.first,total-visible)
        if total:
            assert visible>0
            self.scroll_bar(self.w-s.SCROLL_RIGHT+s.SCROLL_W//2,top+s.SCROLL_GAP,end-top-2*s.SCROLL_GAP,
                            visible,total,first)
            slack = end-top-visible*s.ROW_STEP
            y = top+(slack//2 if visible<total else min(slack//2,6))
            for j in range(visible):
                i = j+first
                cy = y+j*s.ROW_STEP+s.ROW_STEP//2
                if self.depth and j+1<visible:
                    plain = library or (self.current not in (i,i+1) and not (self.drag and i==1))
                    if plain and self.selection not in (i,i+1):
                        start = left+s.ROW_PAD+(s.LIB_TEXT if library else s.ROW_TEXT)
                        span = self.w-s.ROW_RIGHT-s.LIST_RULE_END-start
                        self.box(start,cy+s.ROW_STEP//2,span,s.RULE,s.LIB_RULE if library else s.LIST_RULE)
                if library:
                    self.library_row(i,cy,rows[i])
                else:
                    self.queue_row(i,cy,rows[i])
        else:
            cx,cy = left+self.side//2,(top+end)//2
            self.icon("list",cx,cy-24,36,s.DISABLED)
            self.text(cx,cy+18,"В очереди пока нет песен",s.LABEL,s.NOTE,"c",self.side)
        if left==0:
            if self.depth:
                self.output_strip(end,s.LIST_BAR_H)
            else:
                self.box(0,end,self.w,s.LIST_BAR_H,s.BAR)
                self.box(0,end,self.w,s.RULE,s.LINE)
        self.list_tools(left,end,library)


    def key(self,r,cy,label,explain):
        s = self.v
        x = r-self.text(r,cy,explain,s.KEY_FONT,s.NOTE,"r")-s.KEY_LABEL
        w = width(label,s.KEY_FONT)+2*s.KEY_PAD
        y = cy-s.KEY_H//2
        if self.depth:
            self.box(x-w,y,w,s.KEY_H,s.KEYCAP_EDGE,s.KEYCAP_HINT_R)
            self.box(x-w+1,y+1,w-2,s.KEY_H+s.KEYCAP_HINT_DH,s.KEYCAP_PAPER,s.KEYCAP_HINT_R-1)
        else:
            self.box(x-w,y,w,s.KEY_H,s.KEY_BG,s.KEY_R,s.KEY_EDGE)
        dy = s.KEY_LR_DY if label=="← →" else 0
        self.text(x-w//2,cy+dy,label,s.KEY_FONT,s.KEY_FG,"c")
        return x-w-s.KEY_GAP

    def hints(self):
        s = self.v
        y = self.h-s.FOOT_H
        cy = y+s.FOOT_H//2
        self.box(0,y,self.w,s.FOOT_H,s.FOOT_PAPER if self.depth else s.BAR)
        self.box(0,y,self.w,s.RULE,s.OUTPUT_LINE if self.depth else s.LINE)
        help_label = self.tr("Все клавиши","All keys","Tutti i tasti")
        self.tool(self.w-s.HELP_W-s.PAD,cy,s.HELP_W,"keyboard",help_label,plain=True)
        if self.popup in ("output","evo_output","detect","offline","context","filter"):
            pairs = [("↑ ↓","Строка"),("Enter","Выбрать"),("Esc","Отмена")]
        elif self.tab and self.tab!="queue":
            pairs = [("Ctrl+F",self.tr("Поиск","Search","Cerca")),
                     ("Tab",self.tr("Очередь","Queue","Coda")),
                     ("Enter",self.tr("Играть","Play","Riproduci")),
                     ("L",self.tr("Список","List","Elenco")),("Esc",self.tr("Закрыть","Close","Chiudi"))]
        elif self.selection is not None or self.side==self.w:
            pairs = [("Enter","Играть"),("Ctrl+↑ ↓","Переставить"),("Delete","Убрать"),
                     ("Tab","Библиотека"),("L","Скрыть"),("O","Куда играть")]
        elif self.state=="empty":
            pairs = [("Ctrl+F","Найти песню"),("Tab","Библиотека"),("L","Список"),("Esc","Закрыть")]
        else:
            action = {"paused":"Играть","ended":"Сначала"}.get(self.state,self.tr("Пауза","Pause","Pausa"))
            pairs = [] if self.state in ("loading","error") else [(self.tr("Пробел","Space","Spazio"),action)]
            if self.song.parts:
                pairs += [("[ ]","Песня в файле")]
            if self.song.length and self.state not in ("loading","error"):
                pairs += [("← →",self.tr("10 секунд","10 seconds","10 secondi"))]
            pairs += [("L",self.tr("Список","List","Elenco")),("O",self.tr("Куда играть","Output","Uscita")),
                      ("Tab",self.tr("Библиотека","Library","Raccolta")),
                      ("↑ ↓",self.tr("Громкость","Volume","Volume")),("M",self.tr("Без звука","Mute","Muto"))]
        x = s.PAD
        for key,label in pairs:
            length = width(key,s.KEY_FONT)+2*s.KEY_PAD+s.KEY_LABEL+width(label,s.KEY_FONT)
            if x+length>self.w-s.PAD-s.HELP_W-s.GAP:
                break
            self.key(x+length,cy,key,label)
            x += length+s.KEY_GAP

    def help_keys(self):
        s = self.v
        groups = [
            [("Пробел","Играть / пауза"),("← →","На 10 секунд"),("PgUp PgDn","Смена файла"),
             ("[ ]","Песня в файле"),("↑ ↓","Громкость"),("M","Без звука"),
             ("R","Повтор"),("S","Вперемешку"),("O","Куда играть")],
            [("L","Скрыть / показать"),("Tab","Смена вкладки"),("Ctrl+F","Найти песню"),
             ("↑ ↓","Строка списка"),("Enter","Играть выбранную"),("Delete","Убрать из очереди"),
             ("Ctrl+↑ ↓","Переставить"),("ПКМ","Меню действий"),("Esc","Закрыть")]]
        if self.level_tip:
            groups[0].append(("N","Нормализатор"))
        w = min(self.w-2*s.PAD,s.HELP_POP_W)
        step = min(s.HELP_STEP,(self.h-2*s.POPUP_INSET-88)//len(groups[0]))
        h = 88+len(groups[0])*step
        x,y,r = Canvas.plate(self,"Все клавиши","keyboard",h,w=w)
        for column,group in enumerate(groups):
            a = x+(r-x)//2*column
            for i,(key,label) in enumerate(group):
                cy = y+84+i*step
                length = width(key,s.KEY_FONT)+2*s.KEY_PAD+s.KEY_LABEL+width(label,s.KEY_FONT)
                assert length+s.GAP<=(r-x)//2,(key,label,length,(r-x)//2)
                self.key(a+length,cy,key,label)

    def outputs(self):
        rows = [("system","Как во всей ОС (ЦАП VDAC4)",""),
                ("dac","ЦАП VDAC4",""),("bt","Волна BT-07 · Bluetooth",""),("bt2","Лира · Bluetooth","")]
        if self.cards:
            rows.append(("","Карты в Evo",""))
            for key,note in self.cards:
                rows.append((key,ROUTES[key][1].removesuffix(" · Evo"),note))
        elif self.popup=="detect":
            rows += [("","Ищу карты в Evo…","")]
        items = []
        for key,label,note in rows:
            if not key:
                items.append(Row(label,head=True,apart=True))
                continue
            icon = "computer" if key=="system" else "headphones" if key=="bt2" else ROUTES[key][0]
            items.append(Row(label,icon,note=note,now=self.route==key or key in self.preset))
        hot = next(i for i,row in enumerate(rows) if row[0]==self.output_focus)
        self.list(self.output_field,items,"Куда играть",hot)

    def tip(self,cx,y,text):
        s = self.v
        w,h = width(text,s.KEY_FONT)+2*s.FIELD_PAD,s.PART_H
        x = max(s.PAD,min(cx-w//2,self.w-s.PAD-w))
        y -= h+s.TIP_GAP
        if self.depth:
            r = s.BUTTON_R
            self.layer(x,y+s.TIP_SHADE_DY,w,h,s.TIP_SHADE,r,s.TIP_SHADE_BLUR)
            self.layer(x,y+s.TIP_CONTACT_DY,w,h,s.TIP_CONTACT,r,s.TIP_CONTACT_BLUR)
            b = s.TIP_OUT
            self.box(x-b,y-b,w+2*b,h+2*b,s.TIP_EDGE,r+b)
            self.box(x,y,w,h,s.TIP_PAPER,r)
        else:
            self.box(x,y,w,h,s.FLOAT,s.BUTTON_R,s.EDGE)
        self.text(x+w//2,y+h//2,text,s.KEY_FONT,s.FG,"c")

    def scene(self,track="song",state="playing",tab="queue",route="system",popup="",
              missing=False,selection=None,repeat=0,shuffle=False,mute=False,
              first=0,seek=False,drag=False,error="Файл испорчен",queue=QUEUE,current=2,
              cards=(),preset=(),output_focus="bt",normalize=True,level_state=""):
        self.normalize,self.level_state = normalize,level_state
        self.song = TRACKS[track]
        self.queue = queue
        self.cards,self.preset,self.output_focus = cards,preset,output_focus
        if self.lang!="ru":
            self.song = replace(self.song,fmt=self.tr("","MP3 · 320 kbps · 44.1 kHz · Stereo",
                                                     "MP3 · 320 kbit/s · 44,1 kHz · stereo"))
        self.tab,self.state,self.route,self.popup = tab,state,route,popup
        self.selection,self.missing,self.first = selection,missing,first
        self.repeat,self.shuffle,self.mute,self.seek,self.drag = repeat,shuffle,mute,seek,drag
        self.error = error
        self.current = len(queue)-1 if state=="ended" else current
        if state=="ended":
            self.first = self.current
        (self.side,self.deck,self.player,self.pad,self.gap,self.art,self.block_h,
         self.top) = geometry(self.v,self.w,self.h,bool(tab))
        self.frame()
        if self.side!=self.w:
            self.stage()
        self.bar()
        if self.side:
            self.panel()
        self.hints()
        # Только собственные подсказки и справка ограничены клиентом.
        local = popup in ("help","level","tip")
        if local:
            before = self.pic.copy()
        if popup in ("output","evo_output","detect","offline"):
            self.outputs()
        elif popup=="filter":
            names = ("Песни","Исполнители","Альбомы","Папки")
            self.list(self.filter_field,[Row(name,now=i==0) for i,name in enumerate(names)],hot=2)
        elif popup=="context":
            self.menu((self.w-self.side+126,self.action_y),self.queue[self.selection][0],
                      "music_app",[Row("Играть","play","Enter"),Row("Выше","up","Ctrl+↑"),
                      Row("Ниже","down","Ctrl+↓"),
                      Row("Убрать из очереди","trash","Delete",apart=True,danger=True)],hot=1)
        elif popup=="help":
            self.help_keys()
        elif popup=="level" and self.level_tip:
            self.tip(*self.level_tip)
            self.pointer(self.level_tip[0]+10,self.level_tip[1]+24,24,0)
        elif popup=="tip":
            self.tip(*self.tip_xy,"Добавить в очередь")
            self.pointer(self.tip_xy[0]+12,self.tip_xy[1]+32,24,0)
        elif seek:
            self.tip(*self.seek_pos,clock(self.song.elapsed))
            self.pointer(self.seek_pos[0]+10,self.seek_pos[1]+12,24,0)
        elif drag:
            self.pointer(self.drop_at[0]+8,self.drop_at[1]+10,24,0)
        if local:
            rect = (self.ox,self.oy,self.ox+self.w,self.oy+self.h)
            before.paste(self.pic.crop(rect),rect)
            self.pic = before
            self.pen = ImageDraw.Draw(self.pic)


def check_limits():
    """Проверяем целыми координатами подвижную границу и узкие места раскладки."""
    assert clock(83)=="1:23" and clock(3843)=="1:04:03"
    for pct in (100,95,90):
        s = settings(pct,False)
        day = settings(pct,True)
        assert bar_widths(s,440)==(84,96) and bar_widths(s,720)==(276,160)
        assert bar_widths(s,440,False)==(136,96) and bar_widths(s,720,False)==(276,160)
        for player in range(440,1281):
            route,vol = bar_widths(s,player)
            assert route+vol+260<=player and route>=84 and vol>=96
            route,vol = bar_widths(s,player,False)
            assert route==min(276,player-208-96) and vol==min(160,player-208-route)
        assert s.PAD==s.ROW_PAD==s.ROW_RIGHT==s.ROW_END==s.SCROLL_HIT==day.LIST_RULE_END==16
        assert s.SCROLL_RIGHT*2==s.ROW_RIGHT+s.SCROLL_W
        assert s.ROW_CX-s.THUMB//2==5
        assert s.COVER_SHIFT==s.COVER_EDGE==3
        assert day.COVER_OUT-day.COVER_SHIFT==day.METER_PAD_X
        assert day.METER_PAD_TOP==day.METER_PAD_BOTTOM==4
        assert s.STATUS_ICON_DY==day.STATUS_ICON_DY==day.STATUS_H//2-day.STATUS_TOP
        assert day.STATUS_H==28==2*day.STATUS_R
        assert network_control_cy(s,0)==network_control_cy(day,0)==2
        for w in range(s.MIN_W,1280-s.FRAME_W+1):
            for h in (s.MIN_H,s.H,628):
                side,deck,player,pad,gap,d,block,y = geometry(s,w,h,True)
                assert (side==w)==(w<s.SPLIT_W)
                assert player-2*pad-gap-d>=s.META_W_SMALL
                assert d==block and d%2==0 and s.COVER_MIN<=d<=s.COVER_MAX
                assert y+block+s.TRANSPORT_H<=deck
                assert min(side-2*s.PAD-s.FILTER_W-s.ICON_GAP,player)>=width("Ищу музыку… 214",14)
        side,deck,player,pad,gap,d,block,y = geometry(s,s.W,s.H,True)
        assert (side,player,d,y)=={100:(400,720,272,40),95:(384,672,248,34),90:(368,624,224,28)}[pct]
    for w in (s.MIN_W,s.TIGHT_W-1,s.TIGHT_W,s.SPLIT_W-1,s.SPLIT_W):
        for lang in ("ru","en","it"):
            win = Music(90,True,(w,s.MIN_H),lang)
            win.scene(tab="songs")
        win = Music(90,False,(w,s.MIN_H))
        win.scene(tab="",track="subsong")
        win.scene(tab="",state="error",error="Такой формат ОС не знает")
        win.scene(tab="queue",popup="output",cards=(("fm",FM_ONLY),("gs",GS_ONLY)),
                  preset=("gs",),output_focus="gs")
    Music(size=(s.MIN_W,s.MIN_H)).scene(popup="help",tab="")


def samples():
    for pct in (100,95,90):
        yield "song",pct,{},{}
        yield "library",pct,{},dict(tab="songs")
    for name in ("search","albums","artists","folders"):
        yield name,100,{},dict(tab=name)
    for name in ("tracker","ay","turbo","fm","midi","subsong","long","unknown","filename","flac"):
        route = name if name in ROUTES else "bt" if name=="flac" else "system"
        yield name,100,{},dict(track=name,route=route,repeat=2 if name=="subsong" else 0)
    for status in ("paused","loading","error","empty","ended"):
        yield status,100,{},dict(state=status,track="empty" if status=="empty" else "song",
                                  mute=status=="paused",shuffle=status=="paused",repeat=int(status=="paused"))
    yield "output",100,{},dict(popup="output",cards=(("fm",FM_ONLY),("gs",GS_ONLY)),
                               preset=("gs",),output_focus="gs")
    yield "evo_output",100,{},dict(track="ay",route="ay",popup="evo_output",
                                   cards=(("ay",""),("gs",GS_ONLY)),output_focus="gs")
    # Две соседние песни из одной очереди. Меняется только звучащая карта.
    mixed = QUEUE.copy()
    fm = TRACKS["fm"]
    mixed[3] = fm.title,fm.artist,fm.length
    yield "evo_output_fm",100,{},dict(track="fm",route="fm",popup="evo_output",queue=mixed,current=3,
                                      cards=(("fm",""),("gs",GS_ONLY)),preset=("gs",),output_focus="gs")
    yield "evo_output_mod",100,{},dict(track="mod",route="gs",popup="evo_output",queue=mixed,current=4,
                                       cards=(("fm",FM_ONLY),("gs","")),preset=("fm",),output_focus="gs")
    for name in ("detect","offline","help"):
        yield name,100,{},dict(popup=name)
    yield "missing",100,{},dict(missing=True,selection=3)
    yield "queue",100,{},dict(selection=7,first=2)
    yield "drag",100,{},dict(drag=True)
    yield "context",100,{},dict(selection=3,popup="context")
    yield "filter",100,{},dict(tab="songs",popup="filter")
    yield "tip",100,{},dict(tab="albums",popup="tip")
    yield "seek",100,{},dict(seek=True)
    yield "hidden",100,{},dict(tab="")
    for tab in ("","queue","songs"):
        yield "narrow"+("_"+tab if tab else ""),100,dict(size=(520,460)),dict(tab=tab)
    yield "english",95,dict(lang="en"),dict(route="dac")
    yield "italian",90,dict(lang="it"),dict(tab="songs",route="bt")


def overview():
    """Подборка клиентских областей. Полный кадр в PNG рядом."""
    rows = (("song","song_light"),("ay","tracker_light"),("output","albums_light"))
    w,h,g = 728,390,12
    sheet = Image.new("RGB",(2*w+3*g,len(rows)*h+(len(rows)+1)*g),icons.rgb("bg",0))
    for j,row in enumerate(rows):
        for i,name in enumerate(row):
            with Image.open(OUT/f"music_{name}.png") as pic:
                crop = pic.crop((80,46,1200,646))
                sheet.paste(crop.resize((w,h),Image.Resampling.LANCZOS),(g+i*(w+g),g+j*(h+g)))
    sheet.save(OUT/"music_overview.png")


def sheet_label(sheet,xy,text,size=18,color="#354968",center=False):
    face = ImageFont.truetype(str(icons.FONT),size)
    ImageDraw.Draw(sheet).text(xy,text,font=face,fill=color,anchor="mm" if center else "lm")


def comparison():
    """Обе стороны получаются из тех же данных. Не требуются файлы прошлой версии."""
    sheet = Image.new("RGB",(2368,2060),"#E7EBF7")
    pen = ImageDraw.Draw(sheet)
    for col,title in enumerate(("БЫЛО","СТАЛО")):
        x = 32+1168*col
        color = "#007564" if col else "#506580"
        sheet_label(sheet,(x,36),title,24,color)
        pen.line((x+120,36,x+1136,36),fill="#7BBEB6" if col else "#B5C2D7",width=2)
        for i,scene in enumerate(({},dict(track="ay",route="ay"),dict(tab="songs"))):
            c = Music(light=True,before=not col)
            c.scene(**scene)
            s = c.v
            w,h = c.w+s.FRAME_W,c.h+s.FRAME_H
            a,b = c.ox-c.s.FRAME,c.oy-c.s.FRAME_TOP
            y = 72+664*i
            pen.rectangle((x-1,y+1,x+w,y+h+3),fill="#BCC9DA")
            sheet.paste(c.pic.crop((a,b,a+w,b+h)).point(icons.RGB565),(x,y))
    sheet.save(OUT/"music_light_depth.png")


def light_states():
    """Увеличение целым множителем после RGB565, все элементы рисует сам плеер."""
    sheet = Image.new("RGB",(1664,2112),"#F6F8FE")
    def title(y,text):
        sheet_label(sheet,(48,y),text,24,"#1E3653")
        start = 80+width(text,24)
        ImageDraw.Draw(sheet).line((start,y,1616,y),fill="#C4D2E5",width=2)
    def label(x,y,text,center=True):
        sheet_label(sheet,(x,y),text,center=center)
    c = Music(light=True)
    s = c.v
    c.ox = c.oy = 0
    def panel(w,h,color="panel"):
        c.box(0,0,w,h,color)
    def place(x,y,w,h):
        pic = c.pic.crop((0,0,w,h)).point(icons.RGB565)
        sheet.paste(pic.resize((2*w,2*h),Image.Resampling.NEAREST),(x,y))

    title(50,"Музыка   /   Кнопки и пуск")
    panel(784,134,s.STAGE_FLOOR)
    for i,(state,caption) in enumerate((("","Обычная"),("hover","Наведение"),("press","Нажатие"),
                                         ("on","Включено"),("off","Недоступна"),("focus","Фокус"))):
        a = 67+i*130
        c.tool(a-s.CELL//2,32,s.CELL,"shuffle",state=state,on=state=="on")
        c.launch(a,96,state=="on",state)
        label(48+2*a,390,caption)
    place(48,88,784,134)

    title(450,"Очередь")
    c.w,c.side,c.current = 400,400,2
    c.state,c.drag,c.missing = "playing",False,True
    rows = (("Обычная",0),("Под указателем",1),("Выбранная",3),
            ("Играет",2),("Файл пропал",1),("Рамка клавиатуры",5))
    for j,(caption,i) in enumerate(rows):
        x,y = 48+792*(j%2),530+150*(j//2)
        label(x+20,y-18,caption,False)
        panel(388,58)
        c.selection = i if j==5 else None
        c.missing = j==4
        c.queue_row(i,29,QUEUE[i],hover=j==1,selected=j==2)
        place(x,y,388,58)

    title(990,"Время и громкость")
    panel(784,98,s.STAGE_FLOOR)
    for j,(state,caption) in enumerate((("","Обычная"),("hover","Наведение"),("press","Перетаскивание"))):
        x = 9+260*j
        c.rail(x,26,246,.365,s.SIGNAL,state)
        c.rail(x,72,246,.72,s.VOLUME,state)
        label(312+520*j,1264,caption)
    place(48,1036,784,98)
    panel(784,100,s.OUTPUT_BG)
    for j,caption in enumerate(("Фокус","Чтение / без звука","Нет длительности / громкость 100 %")):
        x = 16+260*j
        c.rail(x,26,232,(.365,.45,None)[j],(s.SIGNAL,s.WAIT,s.SIGNAL)[j],("focus","off","off")[j])
        c.rail(x,74,232,(.72,.72,1)[j],s.DISABLED if j==1 else s.VOLUME,"focus" if not j else "")
        label(312+520*j,1522,caption)
    place(48,1294,784,100)

    title(1580,"Спектр и уровни каналов")
    for j,(track,state,caption) in enumerate((("song","playing","32 столбика"),("ay","playing","3 канала"),
                                             ("tracker","playing","14 каналов"),("song","paused","Пауза"))):
        x,y = 48+(j%2)*784,1610+(j//2)*244
        c.song,c.state = TRACKS[track],state
        c.pic.paste(stage_pixels(720,488).crop((314,228,706,326)),(0,0))
        c.meter(18,84,356,s.METER_H)
        place(x,y,392,98)
        label(x+392,y+217,caption)
    (OUT/"details").mkdir(exist_ok=True)
    sheet.save(OUT/"details"/"music_light_states.png")


def normalizer_sheet():
    """Обе темы, целые полосы 1:1 и те же кнопки с увеличением вдвое."""
    sheet = Image.new("RGB",(1280,1176),"#E9EEF7")
    pen = ImageDraw.Draw(sheet)
    sheet_label(sheet,(36,38),"Музыка   /   Нормализатор",24,"#162746")
    sheet_label(sheet,(900,38),"Кнопки   2 ×          Полосы   1 : 1",18)
    for light in (False,True):
        y = 76+542*int(light)
        c = Music(light=light)
        s = c.v
        c.ox = c.oy = 0
        c.deck = 0
        c.route,c.state,c.song = "system","playing",TRACKS["midi"]
        c.popup,c.level_state,c.normalize,c.mute,c.side = "","",True,False,400
        ink = icons.rgb(s.FG,light)
        pen.rounded_rectangle((20,y,1259,y+524),16,fill=icons.rgb("panel",light))
        def label(x,dy,text,n=16):
            sheet_label(sheet,(x,y+dy),text,n,ink)
        label(44,34,"Светлая тема" if light else "Тёмная тема",24)
        bg = s.OUTPUT_BG if light else s.BAR
        for i,(name,on,state) in enumerate((("Включён",True,""),("Выключен",False,""),
                                             ("Под указателем",True,"hover"))):
            x = 44+184*i
            c.box(0,0,80,62,bg)
            hint = c.normalizer(18,31,on,state)
            if state=="hover":
                c.pointer(56,44,24,0)
            crop = c.pic.crop((0,0,80,62)).point(icons.RGB565)
            sheet.paste(crop.resize((160,124),Image.Resampling.NEAREST),(x,y+66))
            label(x,212,name)
            if i<2:
                label(640,90+38*i,hint,18)
        label(640,34,"Подсказки",18)
        label(640,188,"Когда играет карта Evo, кнопка скрыта и клавиша N не действует.")
        for row,(route,track,source) in enumerate((("system","song","ОС   ·   MP3"),
                                                    ("ay","ay","Карта Evo   ·   AY"))):
            c.route,c.song = route,TRACKS[track]
            for x,w in ((44,720),(796,440)):
                c.player,c.w = w,w
                c.bar()
                assert bool(c.level_tip)==(route=="system")
                label(x,266+row*130,f"{source}    /    {w}",18)
                sheet.paste(c.pic.crop((0,0,w,s.BAR_H)).point(icons.RGB565),(x,y+290+row*130))
    (OUT/"details").mkdir(exist_ok=True)
    sheet.save(OUT/"details"/"music_normalizer.png")


def render(light_only=False):
    OUT.mkdir(exist_ok=True)
    check_limits()
    for name,pct,options,data in samples():
        for light in ((True,) if light_only else (False,True)):
            suffix = ("_light" if light else "")+("" if pct==100 else f"_{pct}")
            path = OUT/f"music_{name}{suffix}.png"
            c = Music(pct,light,**options)
            c.scene(**data)
            c.save(path)
            print(path.name)
    comparison()
    light_states()
    normalizer_sheet()
    if not light_only:
        overview()


if __name__=="__main__":
    render(light_only="--light-only" in sys.argv)
