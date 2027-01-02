// SPDX-License-Identifier: Apache-2.0
//
// 2D-ускоритель ядра ОС, этапы 2–7 (GPU2D.md): разбор очереди команд, состояние
// рисования (таблица поверхностей, назначение, источник, отсечение, краска, режим), отсечение
// каждой операции и раздача её исполнителям:
//   os_fast — быстрые пути: заливка, копирование, выгрузка (точки как есть);
//   os_draw — конвейер «покрытие × краска × смешивание»: прямоугольник с дробными краями, маска,
//             знаки текста, круглые фигуры;
//   os_sdf  — покрытие круглых фигур по расстоянию до края (этап 3, с 18.12.2026);
//   os_path — покрытие контуров по плиткам 64×16 (этап 4, с 18.12.2026);
//   os_paint — краска-градиент: цвет каждой точки по таблице (этап 5, с 18.12.2026);
//   картинка 1 : 1 (IMAGE, этап 5) — путь маски os_draw: точка источника — краска.
// Операции идут строго по очереди: следующая начинается, когда прошлая отдала мосту все записи.
// Внутри TEXT — внахлёст: пока os_draw рисует знак, здесь уже ищется и отсекается следующий, и
// os_draw получает его продолжением (os_draw.sv), не дожидаясь записи прошлого. Плитки контура
// (TILE подряд) — так же: пока os_draw рисует плитку, сюда уже идут куски следующей, и следующая
// плитка — продолжением. Любая другая команда после TILE ждёт, пока os_draw запишет всё.
//
// КЭШ ТАБЛИЦЫ ЗНАКОВ (с 17.12.2026). Строки таблицы знаков (4 слова) хранятся внутри ПЛИС: 256 мест,
// место — по младшему байту номера знака. Знак, который уже рисовался этим шрифтом, не читается из
// SDRAM. У каждого места — метка: старший байт номера и «поколение» шрифта. Поколение растёт, когда
// FONT задаёт другую таблицу или другое число знаков, когда в FONT стоит разряд «таблица изменилась»
// и после сброса (abort) — тогда все прежние места сразу перестают совпадать. Поколение 0 не
// бывает: после 255 — очистка кэша (1024 такта), как и после включения.
//
// СЧЁТ ГЕОМЕТРИИ (с 17.12.2026 — ради места в ПЛИС). Отсечение, точка источника и адреса строк
// считает один сумматор на 22 бита: у каждой команды (и у знака текста) — своя короткая программа
// шагов, шаг — такт: «R = A + B», «R = A − B», «R = больший / меньший из A и B». Раньше на каждое
// такое действие был свой сумматор или сравнение — десятки на 26 бит, а работали они раз на команду.
// Программа — 4…31 такт; у знака текста она идёт, пока os_draw рисует прошлый знак, и не тормозит.
// Адрес строки (начало + строка × шаг) — на одном умножителе, он же умножает краску на альфу.
// Числа — не дальше ±2^20 точек: края RECT и перо дальше этого ограничиваются, точки там всё
// равно не видны ни на какой поверхности (ширина — до 2040).
//
// ПОВЕРХНОСТЬ — прямоугольник точек в SDRAM: начало base (слово), шаг строки stride (слов),
// ширина w и высота h (точек), формат. Таблица — 64 поверхности; команды ссылаются на номер.
// Форматы: 0 RGB565, 1 ARGB8888 (предумноженная альфа), 2 ARGB4444, 3 L8, 4 A8, 5 A4, 6 A1.
// В слове SDRAM байт с меньшим адресом — в младших разрядах; у A4 точка с чётным номером — в
// младшей половине байта, у A1 — точка x в разряде x mod 8 байта x/8.
//
// ЗАЩИТА. Всё, что рисуется, обрезается по назначению (и по прямоугольнику CLIP), всё, что
// читается, — по источнику. Поэтому программа, которой ядро ОС на S31 дало только свои
// поверхности, не может ни испортить, ни прочитать чужую память, как бы ни были заданы координаты.
// SURFACE, FLIP, FONT и PLANE — команды ядра ОС, программам их не пропускают.
//
// КОМАНДЫ (слова по 32 бита; код — старший байт первого слова; {y, x} — две половины по 16 бит со
// знаком, {h, w} — без знака, не больше 4095):
//   0x00 NOP
//   0x01 TARGET   [5:0] номер                назначение; отсечение — вся поверхность
//   0x02 SOURCE   [5:0] номер                источник для COPY и MASK
//   0x03 SURFACE  [5:0] номер; +base; +{формат [19:16], stride [11:0]}; +{h, w}
//                                            описать поверхность: w ≤ 2040, h ≤ 2048,
//                                            строка точек помещается в stride
//   0x04 CLIP     +{y0, x0}; +{y1, x1}       отсечение: [x0, x1) × [y0, y1) ∩ назначение,
//                                            до следующего TARGET
//   0x05 FONT     [5:0] атлас знаков (A8, A4 или A1); +таблица знаков (слово SDRAM, кратно 4);
//                 +{[31] таблица изменилась, [15:0] число знаков}   шрифт для TEXT. Ядро ОС ставит
//                 разряд 31, если поменяло слова таблицы, — иначе кэш знаков отдаст прежние
//   0x10 FILL     +точка в формате назначения; +{y, x}; +{h, w}      заливка как есть
//   0x11 COPY     +{sy, sx}; +{dy, dx}; +{h, w}                     копирование как есть (форматы
//                                            с одним числом бит; перекрытие — как memmove)
//   0x12 UPLOAD   +{dy, dx}; +{h, w}; затем h строк по ⌈w · бит / 32⌉ слов точек
//   0x20 FLIP     [5:0] номер (RGB565)       показать с ближайшего гашения; ждёт смены
//   0x21 MARK     +значение                  в регистр MARK, когда всё прежнее выполнено
//   0x22 PLANE    [2:0] слой k (0…3 — плоскости вывода, 4 — указатель мыши); [8] вкл.; [9] формат:
//                 0 — RGB565, 1 — ARGB8888 с предумноженной альфой; [23:16] прозрачность слоя.
//                 Включённый — ещё 4 слова: +{[31] RGB565: первая точка в старшей половине слова,
//                 [20:0] слово первой видимой точки}; +{dy [25:16], dx [10:0]} — место в рабочей
//                 области; +{h [25:16], w [10:0]}; +шаг строки (слов [11:3], кратен 8).
//                 С версии 0x000B плоскость 1 RGB565 при [0]=1 увеличивает до w×h картинку
//                 ширины [21:12], высоты [31:22]. Начало выровнено на 8 слов, sub=0.
//                 Шаг равен ширине исходной строки с дополнением до 8 слов. Числа — уже
//                 обрезанные по экрану, не проверяются (os_scan.sv: пределы ширины, подкачка).
//                 Ждёт кадрового гашения и меняет слой в нём: PLANE после FLIP попадает в тот же
//                 кадр. Формат — предложение этапа 7, не решение
//   0x30 PAINT    +цвет ARGB8888 (обычная, не предумноженная альфа)  краска
//   0x31 OPACITY  [7:0]                      общая прозрачность (255 — непрозрачно)
//   0x32 BLEND    [4:0]                      режим смешивания (os_draw.sv)
//   0x33 GRADIENT [23:16] первое слово i; [8:0] слов n (1…256); затем n слов ARGB8888 с
//                 предумноженной альфой — слова i…i + n − 1 (по кругу) таблицы цветов градиента
//   0x34 PAINT_GRAD [0] радиальный; [2:1] за краем: 0 край, 1 повтор, 2 зеркало;
//                 +A; +B; +C — линейный; у радиального ещё +D; +E; +F (os_paint.sv: A, B, D, E — 18
//                 бит со знаком, C, F — 32, в 1/2^20 доли перехода) — краска-градиент до PAINT.
//                 Форматы GRADIENT и PAINT_GRAD — предложение этапа 5, не решение
//   0x40 RECT     +x0; +y0; +x1; +y1         прямоугольник, края в 1/256 точки (24.8 со знаком)
//   0x41 MASK     +{sy, sx}; +{dy, dx}; +{h, w}  маска A8/A4/A1 из источника, 1 : 1
//   0x45 IMAGE    +{sy, sx}; +{dy, dx}; +{h, w}  картинка 1 : 1 из источника RGB565, ARGB8888, ARGB4444
//                 или L8: краска каждой точки — точка источника (ARGB8888 и ARGB4444 — с предумноженной
//                 альфой) × общая прозрачность; покрытие полное; режим и отсечение — как у всего.
//                 Текущая краска (PAINT, PAINT_GRAD) не участвует и остаётся для следующих команд.
//                 Формат — предложение этапа 5, не решение
//   0x42 TEXT     [15:0] знаков n; +x пера; +y пера (24.8); затем ⌈n/2⌉ слов: номера знаков по
//                 16 бит, первый — в младшей половине
//   0x43 SHAPE    [3:0] флаги {плавный профиль, угол дуги больше 180°, дуга, кольцо};
//                 +x0; +y0; +x1; +y1 — рамка фигуры (24.8, как у RECT: рисуются только точки, которые
//                 она задевает); затем 10 слов фигуры: cx; cy (24.8); A; B; C; D (s1.16 в [17:0]);
//                 {by, bx}; {r1, r0}; {r3, r2} (по 16 бит, 1/16 точки); {t, k} (рамка 1/16, k = 65536/w)
//                 — скруглённый прямоугольник, круг, толстый отрезок, кольцо, дуга, сектор, тень
//                 (os_sdf.sv). Формат команды — предложение этапа 3, не решение
//   0x44 TILE     [23] even-odd (0 — nonzero); [22] новая полоса; [21:12] — 0; [11:0] кусков n;
//                 +{ty, tx} — плитка (по 16 бит со знаком): точки [64·tx, 64·tx + 64) × [16·ty, 16·ty + 16);
//                 затем n пар слов: начало и конец куска контура {y [28:16], x [14:0]} в 1/256 точки
//                 от угла плитки (x 0…16384, y 0…4096) — покрытие контура по плитке (os_path.sv).
//                 Контур режет на плитки библиотека S31; плитки полосы (16 строк) идут слева направо,
//                 первая — с разрядом «новая полоса»; пустые плитки внутри полосы — с n = 0, левее
//                 первого и правее последнего куска полосы — не нужны. Формат — предложение этапа 4
// Рисование (RECT, MASK, TEXT, SHAPE, TILE) — в RGB565, ARGB8888 или A8, текущей краской (сплошной
// PAINT или градиентом PAINT_GRAD), режимом и прозрачностью; IMAGE — так же, но краской-картинкой.
// Источник MASK и IMAGE и атлас TEXT не должны пересекаться в памяти с назначением: ускоритель читает
// маску с опережением записи, и порядок чтения и записи внутри операции не задан — результат в
// месте пересечения не определён (как у видеокарт, рисующих текстурой в саму себя). За пределы
// поверхностей при этом всё равно ничего не выходит. Нужна такая маска — сначала COPY в другую
// поверхность (COPY с перекрытием точен: он работает как memmove).
// FILL, COPY, UPLOAD у форматов A4 и A1 — только с x, w (и sx) на границе байта.
//
// ЗНАК ШРИФТА — 4 слова в таблице знаков: {ay, ax} — место в атласе; {h, w}; {by, bx} — левый
// верхний угол знака от пера (bx вправо, by вверх, со знаком); продвижение пера (24.8). Знак
// рисуется маской с левым верхним углом в (round(x) + bx, round(y) − by), затем x += продвижение.
// Номер не меньше числа знаков — пропускается.
//
// ОШИБКА (неизвестный код или режим, размеры вне пределов, неподходящий формат, невыровненные A4/A1)
// останавливает разбор до сброса ускорителя (CTRL) — так данные UPLOAD и TEXT после испорченной
// команды не исполняются как команды.
//
module os_gpu (
    input  wire        clk,
    input  wire        rst_n,
    input  wire        abort,          // такт: прервать всё и снять ошибку

    // очередь команд (os_cmdq, show-ahead)
    input  wire        q_valid,
    input  wire [31:0] q_data,
    output wire        q_pop,

    // смена кадра: flip_set — такт с новыми base/stride; flip_pend держит ядро до гашения
    output reg         flip_set,
    output reg  [20:0] flip_base,
    output reg  [11:0] flip_stride,
    input  wire        flip_pend,

    output reg  [31:0] mark,
    output wire        idle,           // разбор ждёт команду, операций нет
    output reg         err,            // ошибка команды, разбор стоит до abort

    // слой вывода (PLANE): настройки — прямо из слов команды, pl_we — такт записи (os_scan.sv)
    input  wire        pl_win,         // кадровое гашение: слои можно менять
    output reg         pl_we,
    output wire [2:0]  pl_k,
    output wire        pl_on,
    output wire        pl_fmt,
    output wire [7:0]  pl_opac,
    output wire [20:0] pl_start,
    output wire        pl_sub,
    output wire [31:0] pl_stride,
    output wire [10:0] pl_dx,
    output wire [9:0]  pl_dy,
    output wire [10:0] pl_w,
    output wire [9:0]  pl_h,

    // клиент моста SDRAM
    output wire        m_req,
    output wire        m_we,
    output wire [20:0] m_addr,
    output wire [2:0]  m_len,
    input  wire        m_ack,
    input  wire        m_wr_take,
    output wire [31:0] m_wdata,
    output wire [3:0]  m_wmask,
    input  wire        m_rd_valid,
    input  wire [31:0] m_rd_data
);
    localparam logic [7:0] OP_NOP = 8'h00, OP_TARGET = 8'h01, OP_SOURCE = 8'h02, OP_SURFACE = 8'h03,
                           OP_CLIP = 8'h04, OP_FONT = 8'h05,
                           OP_FILL = 8'h10, OP_COPY = 8'h11, OP_UPLOAD = 8'h12, OP_BLOCK = 8'h13,
                           OP_FLIP = 8'h20, OP_MARK = 8'h21, OP_PLANE = 8'h22,
                           OP_PAINT = 8'h30, OP_OPACITY = 8'h31, OP_BLEND = 8'h32,
                           OP_GRAD = 8'h33, OP_PGRAD = 8'h34,
                           OP_RECT = 8'h40, OP_MASK = 8'h41, OP_TEXT = 8'h42, OP_SHAPE = 8'h43,
                           OP_TILE = 8'h44, OP_IMAGE = 8'h45;

    typedef enum logic [4:0] {
        P_OP,       // ждать первое слово команды
        P_ARG,      // принять аргументы
        P_EXEC,     // разобрать команду
        P_TBL,      // строка таблицы поверхностей прочитана — применить
        P_PM,       // краска: умножить на альфу и прозрачность (8 тактов)
        P_SQ1,      // счёт геометрии: первый шаг программы — из памяти
        P_SQP,      //   выбор параметра первого шага
        P_SQ0,      //   он — к исполнению, слагаемые — к нему
        P_SEQ,      //   шаги программы
        P_FAST,     // запуск быстрого пути
        P_FASTW,    //   ждать конца
        P_DRAW,     // запуск рисования
        P_DRAWW,    //   ждать конца
        P_SEG,      // TILE: куски — в os_path, затем конец плитки
        P_GTAB,     // GRADIENT: слова — в таблицу цветов os_paint
        P_FLIP1,    // FLIP: ядро принимает новый кадр
        P_FLIP2,    // FLIP: ждать гашения
        P_PLW,      // PLANE: ждать окна гашения и записать слой
        T_IDX,      // TEXT: номер знака (новое слово — из очереди)
        T_GLYPH,    //       найти знак в таблице
        T_LK,       //       строка знака из кэша (4 слова) и её метка
        T_REQ,      //       нет в кэше: запрос строки таблицы знаков
        T_WAIT,     //       слова строки — в кэш
        T_NEXT,     //       продвинуть перо
        T_END,      //       ждать, пока os_draw запишет последние знаки
        P_HALT,     // ошибка: стоять до abort
        P_DRAIN,    // после abort: дождаться слов чтения и записи, принятых до него
        P_GCLR      // очистка кэша знаков
    } pst_t;
    pst_t pst;

    // ------------------------------------------------------------------
    // Разбор. Аргументы — в a1…a4; у UPLOAD они ложатся с a2, чтобы у FILL, COPY и UPLOAD точка
    // назначения {y, x} всегда была в a2, а размер {h, w} — в a3. Аргументы SHAPE после четвёртого —
    // слова фигуры: они сразу уходят в os_sdf (его регистры параметров), здесь не хранятся.
    // ------------------------------------------------------------------
    reg  [31:0] w0, a1, a2, a3, a4;
    reg  [3:0]  nargs, ai;
    wire [7:0]  op = w0[31:24];

    function automatic [3:0] args_of(input [31:0] w);
        case (w[31:24])
            OP_PGRAD:                              args_of = w[0] ? 4'd6 : 4'd3;
            OP_PLANE:                              args_of = w[8] ? 4'd4 : 4'd0;
            OP_SURFACE, OP_FILL, OP_COPY, OP_MASK,
            OP_IMAGE:                              args_of = 4'd3;
            OP_CLIP, OP_FONT, OP_UPLOAD, OP_BLOCK, OP_TEXT:  args_of = 4'd2;
            OP_MARK, OP_PAINT, OP_TILE:            args_of = 4'd1;
            OP_RECT:                               args_of = 4'd4;
            OP_SHAPE:                              args_of = 4'd14;
            default:                               args_of = 4'd0;
        endcase
    endfunction

    // log2 бит точки по формату
    function automatic [2:0] lbits(input [2:0] f);
        case (f)
            3'd0, 3'd2: lbits = 3'd4;
            3'd1:       lbits = 3'd5;
            3'd3, 3'd4: lbits = 3'd3;
            3'd5:       lbits = 3'd2;
            default:    lbits = 3'd0;
        endcase
    endfunction
    function automatic aligned(input [15:0] x, input [2:0] lb);
        aligned = lb >= 3'd3 || (lb == 3'd2 ? !x[0] : x[2:0] == 3'd0);
    endfunction
    function automatic [7:0] d255(input [15:0] x);
        logic [16:0] y;
        y = {1'b0, x} + 17'd128;
        d255 = 8'((y + (y >> 8)) >> 8);
    endfunction

    // слой вывода — прямо из слов PLANE (os_scan берёт их в такт pl_we)
    assign pl_k      = w0[2:0];
    assign pl_on     = w0[8];
    assign pl_fmt    = w0[9];
    assign pl_opac   = w0[23:16];
    assign pl_start  = a1[20:0];
    assign pl_sub    = a1[31];
    assign pl_dx     = a2[10:0];
    assign pl_dy     = a2[25:16];
    assign pl_w      = a3[10:0];
    assign pl_h      = a3[25:16];
    assign pl_stride = a4;

    // ------------------------------------------------------------------
    // Таблица поверхностей: {формат 3, h 12, w 12, stride 12, base 21}
    // ------------------------------------------------------------------
    reg  [59:0] tbl [0:63];
    reg  [59:0] tq;
    reg         tbl_we;
    reg  [5:0]  tbl_wa;
    reg  [59:0] tbl_wd;
    always_ff @(posedge clk) begin
        if (tbl_we) tbl[tbl_wa] <= tbl_wd;
        tq <= tbl[w0[5:0]];
    end
    wire [20:0] tq_base   = tq[20:0];
    wire [11:0] tq_stride = tq[32:21];
    wire [11:0] tq_w      = tq[44:33];
    wire [11:0] tq_h      = tq[56:45];
    wire [2:0]  tq_fmt    = tq[59:57];

    // ------------------------------------------------------------------
    // Состояние рисования
    // ------------------------------------------------------------------
    reg  [20:0] t_base, s_base, fa_base;
    reg  [11:0] t_stride, s_stride, fa_stride;
    reg  [11:0] t_w, t_h, s_w, s_h, fa_w, fa_h;
    reg  [2:0]  t_fmt, s_fmt, fa_fmt;
    reg  [20:0] f_tab;
    reg  [15:0] f_cnt;
    reg  [31:0] paint;
    reg  [7:0]  opac;
    reg  [4:0]  mode;
    reg  [7:0]  ps_a, ps_r, ps_g, ps_b;      // краска × альфа × прозрачность
    reg  [2:0]  pm_i;
    reg         k_src;                        // у операции есть источник (COPY)
    reg  [2:0]  lb;                           // log2 бит точки назначения быстрого пути
    reg         in_text;                      // операция — знак текста
    reg  signed [31:0] pen_x, pen_y;          // перо TEXT (24.8)
    reg         boot;                         // после включения: отсечение ещё не задано

    // ==================================================================
    // СЧЁТ ГЕОМЕТРИИ: один сумматор и программы шагов (см. начало файла)
    // ==================================================================
    // Регистры счёта — память 16 × 22 бита (числа со знаком; адрес SDRAM — тоже 22 бита):
    localparam logic [3:0] R_EX0 = 4'd0,  R_EX1 = 4'd1,  R_EY0 = 4'd2,  R_EY1 = 4'd3,   // операция
                           R_OX  = 4'd4,  R_OY  = 4'd5,                                 // (0, 0) источника
                           R_XA  = 4'd6,  R_XB  = 4'd7,  R_YA  = 4'd8,  R_YB  = 4'd9,   // после отсечения
                           R_T   = 4'd10, R_T2  = 4'd15,                                // промежуточные
                           R_CX0 = 4'd11, R_CX1 = 4'd12, R_CY0 = 4'd13, R_CY1 = 4'd14;  // CLIP
    // Слагаемое A — регистр счёта или вход (поле аргумента, размер поверхности, начало, перо):
    localparam logic [4:0] I_Z   = 5'd0,                                      // 0
                           I_A1L = 5'd1,  I_A1H = 5'd2,                       // a1 (у знака — без знака)
                           I_A2L = 5'd3,  I_A2H = 5'd4,                       // a2, со знаком
                           I_A3L = 5'd5,  I_A3H = 5'd6,                       // a3, без знака
                           I_Q1  = 5'd7,  I_Q2  = 5'd8,  I_Q3 = 5'd9, I_Q4 = 5'd10,   // ⌊a1…a4 / 256⌋
                           I_PX  = 5'd11, I_PY  = 5'd12,                      // ⌊перо / 256⌋
                           I_SW  = 5'd13, I_SH  = 5'd14, I_TW = 5'd15, I_TH = 5'd16,
                           I_FW  = 5'd17, I_FH  = 5'd18,
                           I_TB  = 5'd19, I_SB  = 5'd20, I_FB = 5'd21;        // начала поверхностей
    // Слагаемое B — регистр счёта, постоянная или произведение (строка × шаг строки):
    localparam logic [2:0] B_R = 3'd0, B_0 = 3'd1, B_1 = 3'd2, B_3 = 3'd3, B_MUL = 3'd4;
    // Действие: сумма, разности A − B и B − A, больший и меньший из A и B
    localparam logic [2:0] O_ADD = 3'd0, O_SUB = 3'd1, O_RSUB = 3'd2, O_MAX = 3'd3, O_MIN = 3'd4;
    // Куда ещё записать итог шага (исполнителям):
    localparam logic [3:0] K_NO = 4'd0, K_XA = 4'd1, K_XB = 4'd2, K_YA = 4'd3, K_YB = 4'd4,
                           K_WB = 4'd5, K_ROWS = 4'd6, K_SX = 4'd7, K_R0 = 4'd8, K_UOFF = 4'd9,
                           K_RW = 4'd10, K_DROW = 4'd11, K_SROW = 4'd12;
    // Какой признак запомнить: край не отсечён (la, ra, ta, ba — по сравнению), пусто и ширина 1
    // (ex, ey — по разности), источник ниже назначения (oyp — разность больше нуля)
    localparam logic [2:0] F_NO = 3'd0, F_LA = 3'd1, F_RA = 3'd2, F_TA = 3'd3, F_BA = 3'd4,
                           F_EX = 3'd5, F_EY = 3'd6, F_OYP = 3'd7;
    // Программы
    localparam logic [2:0] PR_TGT = 3'd0, PR_CLIP = 3'd1, PR_RAW = 3'd2, PR_RECT = 3'd3,
                           PR_MASK = 3'd4, PR_GLY = 3'd5, PR_COPY = 3'd6, PR_COPYUP = 3'd7;

    // Шаг — 35 бит: {last, xe, ci[1:0], sh, mul[1:0], fc[2:0], oc[3:0], {we, rd[3:0]},
    //               {bsel[2:0], rb[3:0]}, {asel, a[4:0]}, op[2:0]}
    localparam logic [34:0] LAST  = 35'd1 << 34,   // последний шаг
                            XE    = 35'd1 << 33,   // перед шагом: пусто — конец программы
                            CI_SH = 35'd1 << 31,   // перенос: дробь при делении на байты (вверх)
                            CI_QC = 35'd2 << 31,   //          у ⌊/256⌋ была дробь (край вверх)
                            CI_QR = 35'd3 << 31,   //          разряд 7 (округление пера)
                            SH    = 35'd1 << 30,   // A — из точек в байты (быстрые пути)
                            MUL_T = 35'd1 << 28,   // итог шага — в умножитель: × шаг строки назначения,
                            MUL_S = 35'd2 << 28,   //   источника,
                            MUL_F = 35'd3 << 28;   //   атласа знаков (произведение — через шаг)
    function automatic [34:0] st(input [2:0] o, input [5:0] a, input [6:0] b, input [4:0] d,
                                 input [3:0] oc, input [2:0] fc);
        st = {7'd0, fc, oc, d, b, a, o};
    endfunction
    function automatic [5:0] AR(input [3:0] r); AR = {2'b00, r};  endfunction   // A — регистр
    function automatic [5:0] AI(input [4:0] i); AI = {1'b1, i};   endfunction   // A — вход
    function automatic [6:0] BR(input [3:0] r); BR = {B_R, r};    endfunction   // B — регистр
    localparam logic [6:0] BK0 = {B_0, 4'd0}, BK1 = {B_1, 4'd0}, BK3 = {B_3, 4'd0}, BM = {B_MUL, 4'd0};
    function automatic [4:0] D(input [3:0] r); D = {1'b1, r};     endfunction   // в регистр
    localparam logic [4:0] DN = 5'd0;                                           // никуда

    // Программы шагов. PR_COPYUP — та же программа COPY, но копирование снизу вверх: на неё
    // счёт переходит сам, когда шаг 12 узнал, что источник ниже назначения на той же поверхности.
    //
    // Шаг программы выбирается тактом раньше, чем нужен, и ждёт в регистре n: выбор шага по номеру
    // программы и шага — длинная цепочка логики, и без регистра она вместе со сдвигом слагаемого
    // едва укладывалась в такт clk_mem (сборка 18.12.2026: запас 0,03 нс; с регистром — 1,7 нс).
    // Цена — такт на программу.
    //
    // Шаг идёт в два такта: слагаемые читаются тактом раньше (пока исполняется прошлый шаг), так
    // короче путь сигнала за такт. Поэтому шаг не берёт регистр, который пишет шаг прямо перед ним —
    // программы так и составлены (читать можно через шаг). По той же причине произведение
    // (MUL_*: итог шага × шаг строки) можно брать (BM) не раньше, чем через шаг.
    function automatic [34:0] dec(input [2:0] p, input [4:0] s);
        logic        g;
        logic [4:0]  t;
        dec = '0;
        g = p == PR_GLY;
        t = s - (g ? 5'd8 : 5'd6);                 // шаг общего хвоста MASK и знака
        case (p)
        // TARGET: отсечение — вся поверхность
        PR_TGT: case (s)
            5'd0: dec = st(O_ADD, AI(I_Z),  BK0, D(R_CX0), K_NO, F_NO);
            5'd1: dec = st(O_ADD, AI(I_TW), BK0, D(R_CX1), K_NO, F_NO);
            5'd2: dec = st(O_ADD, AI(I_Z),  BK0, D(R_CY0), K_NO, F_NO);
            default: dec = st(O_ADD, AI(I_TH), BK0, D(R_CY1), K_NO, F_NO) | LAST;
        endcase
        // CLIP: края — в [0, w] и [0, h] назначения
        PR_CLIP: case (s)
            5'd0: dec = st(O_MAX, AI(I_A1L), BK0,        D(R_CX0), K_NO, F_NO);
            5'd1: dec = st(O_MAX, AI(I_A1H), BK0,        D(R_CY0), K_NO, F_NO);
            5'd2: dec = st(O_MAX, AI(I_A2L), BK0,        D(R_CX1), K_NO, F_NO);
            5'd3: dec = st(O_MAX, AI(I_A2H), BK0,        D(R_CY1), K_NO, F_NO);
            5'd4: dec = st(O_MIN, AI(I_TW),  BR(R_CX0),  D(R_CX0), K_NO, F_NO);
            5'd5: dec = st(O_MIN, AI(I_TH),  BR(R_CY0),  D(R_CY0), K_NO, F_NO);
            5'd6: dec = st(O_MIN, AI(I_TW),  BR(R_CX1),  D(R_CX1), K_NO, F_NO);
            default: dec = st(O_MIN, AI(I_TH), BR(R_CY1), D(R_CY1), K_NO, F_NO) | LAST;
        endcase
        // FILL, UPLOAD (PR_RAW) и COPY (PR_COPY, PR_COPYUP): по x — в байтах
        PR_RAW, PR_COPY, PR_COPYUP: if (s <= 5'd10) case (s)
            5'd0:  dec = st(O_ADD, AI(I_A2L), BK0,       D(R_EX0), K_NO, F_NO) | SH;
            5'd1:  dec = st(O_ADD, AI(I_A2H), BK0,       D(R_EY0), K_NO, F_NO);
            5'd2:  dec = st(O_ADD, AI(I_A3L), BK3,       DN,       K_RW, F_NO) | SH;   // слов строки потока
            5'd3:  dec = st(O_ADD, AI(I_A3L), BR(R_EX0), D(R_EX1), K_NO, F_NO) | SH;
            5'd4:  dec = st(O_ADD, AI(I_A3H), BR(R_EY0), D(R_EY1), K_NO, F_NO);
            5'd5:  dec = st(O_ADD, AR(R_CX0), BK0,       D(R_T),   K_NO, F_NO) | SH | CI_SH;
            5'd6:  dec = st(O_ADD, AR(R_CX1), BK0,       D(R_T2),  K_NO, F_NO) | SH;
            5'd7:  dec = st(O_MAX, AR(R_EX0), BR(R_T),   D(R_XA),  K_NO, F_NO);
            5'd8:  dec = st(O_MIN, AR(R_EX1), BR(R_T2),  D(R_XB),  K_NO, F_NO);
            5'd9:  dec = st(O_MAX, AR(R_EY0), BR(R_CY0), D(R_YA),  K_NO, F_NO);
            default: dec = st(O_MIN, AR(R_EY1), BR(R_CY1), D(R_YB), K_NO, F_NO);
        endcase else if (p == PR_RAW) case (s)
            5'd11: dec = st(O_SUB, AR(R_XB), BR(R_XA),  DN, K_WB,   F_EX);
            5'd12: dec = st(O_SUB, AR(R_YB), BR(R_YA),  DN, K_ROWS, F_EY);
            5'd13: dec = st(O_ADD, AR(R_XA), BK0,       DN, K_XA,   F_NO) | XE;
            5'd14: dec = st(O_ADD, AR(R_YA), BK0,       DN, K_NO,   F_NO) | MUL_T;
            5'd15: dec = st(O_SUB, AR(R_YA), BR(R_EY0), DN, K_R0,   F_NO);
            5'd16: dec = st(O_ADD, AI(I_TB), BM,        DN, K_DROW, F_NO);
            default: dec = st(O_SUB, AR(R_XA), BR(R_EX0), DN, K_UOFF, F_NO) | LAST;
        endcase else case (s)
            // источник: (0, 0) источника в точках назначения — (OX, OY)
            5'd11: dec = st(O_RSUB, AI(I_A1L), BR(R_EX0), D(R_OX), K_NO, F_NO) | SH;
            5'd12: dec = st(O_RSUB, AI(I_A1H), BR(R_EY0), D(R_OY), K_NO, F_OYP);
            5'd13: dec = st(O_MAX,  AR(R_XA),  BR(R_OX),  D(R_XA), K_NO, F_NO);
            5'd14: dec = st(O_MAX,  AR(R_YA),  BR(R_OY),  D(R_YA), K_NO, F_NO);
            5'd15: dec = st(O_ADD,  AI(I_SW),  BR(R_OX),  D(R_T),  K_NO, F_NO) | SH;
            5'd16: dec = st(O_ADD,  AI(I_SH),  BR(R_OY),  D(R_T2), K_NO, F_NO);
            5'd17: dec = st(O_MIN,  AR(R_XB),  BR(R_T),   D(R_XB), K_NO, F_NO);
            5'd18: dec = st(O_MIN,  AR(R_YB),  BR(R_T2),  D(R_YB), K_NO, F_NO);
            5'd19: dec = st(O_SUB,  AR(R_XB),  BR(R_XA),  DN, K_WB,   F_EX);
            5'd20: dec = st(O_SUB,  AR(R_YB),  BR(R_YA),  DN, K_ROWS, F_EY);
            5'd21: dec = st(O_ADD,  AR(R_XA),  BK0,       DN, K_XA,   F_NO) | XE;
            // первая строка записи: снизу вверх — последняя
            5'd22: dec = p == PR_COPYUP ? st(O_SUB, AR(R_YB), BK1, D(R_T), K_NO, F_NO) | MUL_T
                            : st(O_ADD, AR(R_YA), BK0, D(R_T), K_NO, F_NO) | MUL_T;
            5'd23: dec = st(O_SUB,  AR(R_YA),  BR(R_EY0), DN, K_R0,   F_NO);
            5'd24: dec = st(O_SUB,  AR(R_T),   BR(R_OY),  DN, K_NO,   F_NO) | MUL_S;   // строка источника
            5'd25: dec = st(O_ADD,  AI(I_TB),  BM,        DN, K_DROW, F_NO);
            5'd26: dec = st(O_ADD,  AI(I_SB),  BM,        DN, K_SROW, F_NO);
            5'd27: dec = st(O_SUB,  AR(R_XA),  BR(R_OX),  DN, K_SX,   F_NO);
            default: dec = st(O_SUB, AR(R_XA), BR(R_EX0), DN, K_UOFF, F_NO) | LAST;
        endcase
        // RECT: края — ⌊x0⌋, ⌈x1⌉; запомнить, какие края не отсечены
        PR_RECT: case (s)
            5'd0:  dec = st(O_ADD, AI(I_Q1), BK0, D(R_EX0), K_NO, F_NO);
            5'd1:  dec = st(O_ADD, AI(I_Q2), BK0, D(R_EY0), K_NO, F_NO);
            5'd2:  dec = st(O_ADD, AI(I_Q3), BK0, D(R_EX1), K_NO, F_NO) | CI_QC;
            5'd3:  dec = st(O_ADD, AI(I_Q4), BK0, D(R_EY1), K_NO, F_NO) | CI_QC;
            5'd4:  dec = st(O_MAX, AR(R_EX0), BR(R_CX0), D(R_XA), K_XA, F_LA);
            5'd5:  dec = st(O_MAX, AR(R_EY0), BR(R_CY0), D(R_YA), K_YA, F_TA) | MUL_T;
            5'd6:  dec = st(O_MIN, AR(R_CX1), BR(R_EX1), D(R_XB), K_XB, F_RA);
            5'd7:  dec = st(O_MIN, AR(R_CY1), BR(R_EY1), D(R_YB), K_YB, F_BA);
            5'd8:  dec = st(O_SUB, AR(R_XB), BR(R_XA), DN, K_NO, F_EX);
            5'd9:  dec = st(O_SUB, AR(R_YB), BR(R_YA), DN, K_NO, F_EY);
            default: dec = st(O_ADD, AI(I_TB), BM, DN, K_DROW, F_NO) | XE | LAST;
        endcase
        // MASK и знак: начало — своё, хвост (отсечение, точка маски, адреса строк) — общий
        default: begin
            if (!g) case (s)
                5'd0: dec = st(O_ADD,  AI(I_A2L), BK0,       D(R_EX0), K_NO, F_NO);
                5'd1: dec = st(O_ADD,  AI(I_A2H), BK0,       D(R_EY0), K_NO, F_NO);
                5'd2: dec = st(O_ADD,  AI(I_A3L), BR(R_EX0), D(R_EX1), K_NO, F_NO);
                5'd3: dec = st(O_ADD,  AI(I_A3H), BR(R_EY0), D(R_EY1), K_NO, F_NO);
                5'd4: dec = st(O_RSUB, AI(I_A1L), BR(R_EX0), D(R_OX),  K_NO, F_NO);
                5'd5: dec = st(O_RSUB, AI(I_A1H), BR(R_EY0), D(R_OY),  K_NO, F_NO);
                default: ;
            endcase else case (s)
                // знак: a1 = {ay, ax} в атласе, a2 = {by, bx} от пера, a3 = {h, w}
                5'd0: dec = st(O_ADD,  AI(I_PX),  BK0,       D(R_T),   K_NO, F_NO) | CI_QR;
                5'd1: dec = st(O_ADD,  AI(I_PY),  BK0,       D(R_T2),  K_NO, F_NO) | CI_QR;
                5'd2: dec = st(O_ADD,  AI(I_A2L), BR(R_T),   D(R_EX0), K_NO, F_NO);
                5'd3: dec = st(O_RSUB, AI(I_A2H), BR(R_T2),  D(R_EY0), K_NO, F_NO);
                5'd4: dec = st(O_ADD,  AI(I_A3L), BR(R_EX0), D(R_EX1), K_NO, F_NO);
                5'd5: dec = st(O_ADD,  AI(I_A3H), BR(R_EY0), D(R_EY1), K_NO, F_NO);
                5'd6: dec = st(O_RSUB, AI(I_A1L), BR(R_EX0), D(R_OX),  K_NO, F_NO);
                5'd7: dec = st(O_RSUB, AI(I_A1H), BR(R_EY0), D(R_OY),  K_NO, F_NO);
                default: ;
            endcase
            if (s >= (g ? 5'd8 : 5'd6)) case (t)
                5'd0:  dec = st(O_MAX, AR(R_EX0), BR(R_CX0), D(R_XA), K_NO, F_NO);
                5'd1:  dec = st(O_MIN, AR(R_EX1), BR(R_CX1), D(R_XB), K_NO, F_NO);
                5'd2:  dec = st(O_MAX, AR(R_EY0), BR(R_CY0), D(R_YA), K_NO, F_NO);
                5'd3:  dec = st(O_MIN, AR(R_EY1), BR(R_CY1), D(R_YB), K_NO, F_NO);
                5'd4:  dec = st(O_MAX, AR(R_XA), BR(R_OX), D(R_XA), K_XA, F_NO);
                5'd5:  dec = st(O_ADD, AI(g ? I_FW : I_SW), BR(R_OX), D(R_T), K_NO, F_NO);
                5'd6:  dec = st(O_MAX, AR(R_YA), BR(R_OY), D(R_YA), K_YA, F_NO);
                5'd7:  dec = st(O_MIN, AR(R_XB), BR(R_T),  D(R_XB), K_XB, F_NO);
                5'd8:  dec = st(O_ADD, AI(g ? I_FH : I_SH), BR(R_OY), D(R_T2), K_NO, F_NO);
                5'd9:  dec = st(O_SUB, AR(R_XB), BR(R_XA), DN, K_NO, F_EX);
                5'd10: dec = st(O_MIN, AR(R_YB), BR(R_T2), D(R_YB), K_YB, F_NO);
                5'd11: dec = st(O_SUB, AR(R_XA), BR(R_OX), DN, K_SX, F_NO);       // столбец маски
                5'd12: dec = st(O_SUB, AR(R_YB), BR(R_YA), DN, K_NO, F_EY);
                5'd13: dec = st(O_SUB, AR(R_YA), BR(R_OY), DN, K_NO, F_NO) | (g ? MUL_F : MUL_S);
                5'd14: dec = st(O_ADD, AR(R_YA), BK0, DN, K_NO, F_NO) | MUL_T | XE;   // строка маски
                5'd15: dec = st(O_ADD, AI(g ? I_FB : I_SB), BM, DN, K_SROW, F_NO);
                default: dec = st(O_ADD, AI(I_TB), BM, DN, K_DROW, F_NO) | LAST;
            endcase
        end
        endcase
    endfunction

    reg  [2:0]  prog;
    reg  [4:0]  sq;                          // номер шага, который берётся следующим
    reg  [34:0] u;                           // шаг, который исполняется
    wire [2:0]  u_op   = u[2:0];
    wire [2:0]  u_bsel = u[15:13];
    wire        u_we   = u[20];
    wire [3:0]  u_rd   = u[19:16];
    wire [3:0]  u_oc   = u[24:21];
    wire [2:0]  u_fc   = u[27:25];
    wire [1:0]  u_mul  = u[29:28];
    wire        u_xe   = u[33];
    wire        u_last = u[34];

    // признаки, запомненные программой
    reg         fl_la, fl_ra, fl_ta, fl_ba, fl_ex, fl_ey, fl_1x, fl_1y, fl_oyp;
    reg         st_same;                     // источник и назначение — одна поверхность
    wire        q_empty = fl_ex || fl_ey;
    wire        f_upw   = k_src && st_same && fl_oyp;            // копирование снизу вверх
    always_ff @(posedge clk) st_same <= s_base == t_base;

    // ---- такт 0: слово шага sq программы prog из памяти ----
    // Все программы — 8 по 32 слова — лежат в одном блоке BSRAM: расшифровка функцией dec в логике
    // занимала около 280 ячеек, а свободных в кристалле почти нет. Образ памяти os_gpu_steps.hex
    // составлен из самой dec стендом tb/gen_gpu_steps.sv (scripts/gen_gpu_steps.sh). Поменялась dec —
    // запустить сценарий ещё раз: модель сверяет все слова при каждом запуске и со старым
    // образом останавливается.
    reg  [35:0] steps [0:255] /* synthesis syn_romstyle = "block_rom" */;
    initial $readmemh("os_gpu_steps.hex", steps);
    reg  [34:0] n0;
    always_ff @(posedge clk) n0 <= steps[{prog, sq}][34:0];
    // synthesis translate_off
    integer si;
    initial begin
        #1;
        for (si = 0; si < 256; si = si + 1)
            if (steps[si] !== {1'b0, dec(si[7:5], si[4:0])}) begin
                $display("os_gpu_steps.hex: слово %0d не совпадает с dec, нужен scripts/gen_gpu_steps.sh", si);
                $fatal(1);
            end
    end
    // synthesis translate_on

    // ---- такт 1: какой параметр команды нужен шагу ----
    // Параметры (a1…a4, размеры и адреса поверхностей, перо) записаны до P_SQ1 и до конца программы не
    // меняются, поэтому их выбор стоит в своём такте, раньше чтения регистров счёта. Одной цепочкой с
    // регистрами, сдвигом и переносом это был самый длинный путь ядра.
    wire [4:0]  n0_a = n0[7:3];

    // ---- такт 2: слагаемые шага ----
    reg  [34:0] n;
    always_ff @(posedge clk) n <= n0;
    wire        n_asel = n[8];
    wire [4:0]  n_a    = n[7:3];
    wire [2:0]  n_bsel = n[15:13];
    wire [3:0]  n_rb   = n[12:9];
    wire        n_sh   = n[30];
    wire [1:0]  n_ci   = n[32:31];

    // память регистров счёта: запись по фронту, чтение сразу (две копии — два адреса чтения)
    reg  signed [21:0] rf [0:15];
    wire signed [21:0] rf_a = rf[n_a[3:0]];
    wire signed [21:0] rf_b = rf[n_rb];

    // ⌊слово / 256⌋ с ограничением ±2^20: дальше 2^20 точек от экрана всё одинаково невидимо
    reg  [31:0] qw;
    always_comb begin
        case (n0_a)
            I_Q1:    qw = a1;
            I_Q2:    qw = a2;
            I_Q3:    qw = a3;
            I_Q4:    qw = a4;
            I_PX:    qw = pen_x;
            default: qw = pen_y;
        endcase
    end
    wire [23:0] q_i  = qw[31:8];
    wire        q_in = q_i[23:20] == 4'h0 || q_i[23:20] == 4'hF;
    wire signed [21:0] q_v = q_in ? {{2{q_i[23]}}, q_i[19:0]} : (q_i[23] ? -22'sd1048576 : 22'sd1048575);

    // вход A
    wire        fu = prog == PR_GLY;            // у знака a1 = место в атласе, без знака
    reg  signed [21:0] in_v;
    always_comb begin
        case (n0_a)
            I_A1L:   in_v = fu ? {6'd0, a1[15:0]}  : {{6{a1[15]}}, a1[15:0]};
            I_A1H:   in_v = fu ? {6'd0, a1[31:16]} : {{6{a1[31]}}, a1[31:16]};
            I_A2L:   in_v = {{6{a2[15]}}, a2[15:0]};
            I_A2H:   in_v = {{6{a2[31]}}, a2[31:16]};
            I_A3L:   in_v = {6'd0, a3[15:0]};
            I_A3H:   in_v = {6'd0, a3[31:16]};
            I_Q1, I_Q2, I_Q3, I_Q4, I_PX, I_PY: in_v = q_v;
            I_SW:    in_v = {10'd0, s_w};
            I_SH:    in_v = {10'd0, s_h};
            I_TW:    in_v = {10'd0, t_w};
            I_TH:    in_v = {10'd0, t_h};
            I_FW:    in_v = {10'd0, fa_w};
            I_FH:    in_v = {10'd0, fa_h};
            I_TB:    in_v = {1'b0, t_base};
            I_SB:    in_v = {1'b0, s_base};
            I_FB:    in_v = {1'b0, fa_base};
            default: in_v = '0;
        endcase
    end
    reg  signed [21:0] in_q;                    // выбранный параметр
    reg         fr_up, fr_half;                 // дробь формата Q24.8: не ноль; не меньше половины
    always_ff @(posedge clk) begin in_q <= in_v; fr_up <= |qw[7:0]; fr_half <= qw[7]; end
    wire signed [21:0] a_raw = n_asel ? in_q : rf_a;
    // точки → байты: у A4 и A1 — с дробью (её добавляет перенос CI_SH, если нужен «вверх»)
    reg  signed [21:0] a_v;
    always_comb begin
        if (!n_sh) a_v = a_raw;
        else case (lb)
            3'd5:    a_v = a_raw <<< 2;
            3'd4:    a_v = a_raw <<< 1;
            3'd3:    a_v = a_raw;
            3'd2:    a_v = a_raw >>> 1;
            default: a_v = a_raw >>> 3;
        endcase
    end
    reg         cin;
    always_comb begin
        case (n_ci)
            2'd1:    cin = lb == 3'd2 ? a_raw[0] : lb == 3'd0 ? |a_raw[2:0] : 1'b0;
            2'd2:    cin = fr_up;
            2'd3:    cin = fr_half;
            default: cin = 1'b0;
        endcase
    end
    reg  signed [21:0] b_v;
    always_comb begin
        case (n_bsel)
            B_R:     b_v = rf_b;
            B_1:     b_v = 22'sd1;
            B_3:     b_v = 22'sd3;
            default: b_v = 22'sd0;
        endcase
    end
    reg  signed [21:0] op_a, op_b;             // слагаемые шага u
    reg         op_ci;
    always_ff @(posedge clk) begin op_a <= a_v; op_b <= b_v; op_ci <= cin; end

    // ---- такт 3: один сумматор — A + B + перенос или разность (A − B, у RSUB — B − A) ----
    reg  [23:0] mul_q;                          // произведение
    wire signed [21:0] b_e  = u_bsel == B_MUL ? {1'b0, mul_q[20:0]} : op_b;   // адрес — по модулю 2^21
    wire               rs   = u_op == O_RSUB;
    wire               sub  = u_op != O_ADD;
    wire signed [21:0] ax   = rs ? b_e : op_a;
    wire signed [21:0] bx   = rs ? op_a : b_e;
    wire signed [21:0] sum  = ax + (sub ? ~bx : bx) + {21'd0, sub ? 1'b1 : op_ci};
    wire               ge   = !sum[21];                 // A ≥ B (числа не дальше ±2^20)
    wire               le0  = sum[21] || sum == '0;     // итог ≤ 0
    wire               one  = sum == 22'sd1;
    wire signed [21:0] res  = u_op == O_MAX ? (ge ? op_a : b_e) :
                              u_op == O_MIN ? (ge ? b_e : op_a) : sum;
    wire               u_go = pst == P_SEQ && !(u_xe && q_empty);   // шаг выполняется
    always_ff @(posedge clk) if (u_go && u_we) rf[u_rd] <= res;

    // итоги для исполнителей
    reg  [12:0] o_xa, o_sx, o_uoff;
    reg  [11:0] o_xb, o_ya, o_yb, o_rows, o_r0;
    reg  [13:0] o_wb;
    reg  [10:0] o_rw;
    reg  [20:0] o_drow, o_srow;

    // умножитель: строка × шаг строки (итог шага с MUL_*, через такт) или краска × альфа (P_PM)
    reg  [11:0] mul_a;
    reg  [1:0]  mul_s;
    always_ff @(posedge clk) if (u_go && u_mul != 2'd0) begin mul_a <= res[11:0]; mul_s <= u_mul; end
    reg  [11:0] m_a, m_b;
    always_comb begin
        if (pst == P_PM) begin
            case (pm_i[2:1])
                2'd0:    begin m_a = {4'd0, paint[31:24]}; m_b = {4'd0, opac}; end
                2'd1:    begin m_a = {4'd0, paint[23:16]}; m_b = {4'd0, ps_a}; end
                2'd2:    begin m_a = {4'd0, paint[15:8]};  m_b = {4'd0, ps_a}; end
                default: begin m_a = {4'd0, paint[7:0]};   m_b = {4'd0, ps_a}; end
            endcase
        end else begin
            m_a = mul_a;
            case (mul_s)
                2'd1:    m_b = t_stride;
                2'd2:    m_b = s_stride;
                default: m_b = fa_stride;
            endcase
        end
    end
    always_ff @(posedge clk) mul_q <= m_a * m_b;

    // ------------------------------------------------------------------
    // Исполнители
    // ------------------------------------------------------------------
    wire        drain;                        // после abort: слова чтения — мимо всех

    // быстрые пути
    reg  [1:0]  f_mode;
    reg  [11:0] f_h;
    reg  [31:0] f_fill;
    wire        f_busy, f_req, f_we, f_qpop;
    wire [20:0] f_addr;
    wire [2:0]  f_len;
    wire [31:0] f_wdata;
    wire [3:0]  f_wmask;
    wire        own_f = pst == P_FAST || pst == P_FASTW;

    // «поток сжатый» — в регистре: слово команды стоит на месте задолго до P_FAST, а разбор его восьми
    // разрядов удлинял бы путь очереди через распаковщик до быстрого пути и обратно
    reg  coded;
    always_ff @(posedge clk) coded <= op == OP_BLOCK;
    wire code_pop, decoded_valid;
    wire [31:0] decoded_word;
    os_unpack4 unpack4 (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .start(pst == P_FAST && coded), .look(w0[1:0]),
        .columns(a3[9:2]), .groups(a3[27:18]),
        .in_valid(own_f && coded && q_valid), .in_word(q_data), .in_take(code_pop),
        .out_valid(decoded_valid), .out_word(decoded_word), .out_take(f_qpop)
    );

    os_fast fast (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .start(pst == P_FAST), .busy(f_busy),
        .i_mode(f_mode), .i_drow(o_drow), .i_dstride(t_stride), .i_dxb(o_xa), .i_wb(o_wb),
        .i_rows(o_rows), .i_fill(f_fill),
        .i_srow(o_srow), .i_sstride(s_stride), .i_sxb(o_sx), .i_up(f_upw),
        .i_rw(o_rw), .i_h(f_h), .i_r0(o_r0), .i_uoff(o_uoff),
        .q_valid(own_f && (coded ? decoded_valid : q_valid)), .q_data(coded ? decoded_word : q_data), .q_pop(f_qpop),
        .m_req(f_req), .m_we(f_we), .m_addr(f_addr), .m_len(f_len),
        .m_ack(m_ack && own_f), .m_wr_take(m_wr_take && own_f),
        .m_wdata(f_wdata), .m_wmask(f_wmask),
        .m_rd_valid(m_rd_valid && own_f && !drain), .m_rd_data(m_rd_data)
    );

    // рисование
    reg         d_kind;
    reg         d_sdf;                        // операция — круглая фигура (покрытие из os_sdf)
    reg         d_path;                       // операция — плитка контура (покрытие из os_path)
    reg         d_img;                        // операция — картинка (IMAGE): краска — из источника
    reg  [12:0] p_left;                       // TILE: слов кусков, GRADIENT: слов таблицы — ещё передать
    reg  [11:0] d_mstride;
    reg  [2:0]  d_mfmt;                       // формат маски / картинки для os_draw (i_mfmt)
    wire        d_busy, d_gidle, d_req, d_we;
    wire [20:0] d_addr;
    wire [2:0]  d_len;
    wire [31:0] d_wdata;
    wire [3:0]  d_wmask;
    wire [1:0]  d_dfmt = t_fmt == 3'd0 ? 2'd0 : t_fmt == 3'd1 ? 2'd1 : 2'd2;
    wire        s_valid, s_pop;
    wire [8:0]  s_cov;
    wire        sd_valid, p_valid;            // покрытие круглой фигуры / контура
    // градиент: краска по точкам (pk), вид, «за краем», слово таблицы для GRADIENT
    reg         pk, g_rad;
    reg  [1:0]  g_rep;
    reg  [7:0]  g_wa;
    wire        g_ardy, g_valid, g_pop;
    wire [31:0] g_px;
    wire        g_twe = pst == P_GTAB && p_left != '0 && q_valid;
    wire [8:0]  sd_cov, p_cov;
    assign s_valid = d_path ? p_valid : sd_valid;
    assign s_cov   = d_path ? p_cov : sd_cov;
    // Знаки, ещё не записанные os_draw, лежат внутри прямоугольника u (объединение их областей с
    // последнего запуска «с нуля»). Следующий знак идёт продолжением, если G свободен и знак не
    // задевает u; иначе — ждать, пока os_draw запишет всё.
    reg  [11:0] u_xa, u_xb, u_ya, u_yb;
    wire [11:0] n_xa = o_xa[11:0];
    wire        t_ovl = n_xa < u_xb && u_xa < o_xb && o_ya < u_yb && u_ya < o_yb;
    // у градиента каждая область os_draw идёт и в os_paint: ждать, пока он её примет (у картинки
    // краска своя — os_paint не участвует)
    wire        g_on  = pk && !d_img;
    wire        d_go  = pst == P_DRAW && (!d_busy || ((in_text || d_path) && d_gidle && !t_ovl)) &&
                        (!g_on || g_ardy);
    // слова чтения и подтверждения — тому, кто их ждёт (см. «Мост» ниже)
    wire        d_ack, d_rd, t_ack, t_rd;

    os_draw draw (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .start(d_go), .i_cont(d_busy), .busy(d_busy), .gidle(d_gidle),
        .i_kind(d_kind), .i_sdf(d_sdf || d_path), .i_drow(o_drow), .i_dstride(t_stride), .i_dfmt(d_dfmt),
        .i_xa(n_xa), .i_xb(o_xb), .i_ya(o_ya), .i_yb(o_yb),
        .i_fx0(a1[7:0]), .i_fx1(a3[7:0]), .i_fy0(a2[7:0]), .i_fy1(a4[7:0]),
        .i_edge({fl_la, fl_ra, fl_ta, fl_ba, fl_1x, fl_1y}),
        .i_mrow(o_srow), .i_mstride(d_mstride), .i_mfmt(d_mfmt), .i_mu(o_sx[11:0]),
        .i_pa(ps_a), .i_pr(ps_r), .i_pg(ps_g), .i_pb(ps_b), .i_mode(mode),
        .m_req(d_req), .m_we(d_we), .m_addr(d_addr), .m_len(d_len),
        .m_ack(d_ack), .m_wr_take(m_wr_take && !own_f),
        .m_wdata(d_wdata), .m_wmask(d_wmask),
        .m_rd_valid(d_rd), .m_rd_data(m_rd_data),
        .s_valid(s_valid), .s_cov(s_cov), .s_pop(s_pop),
        .i_grad(g_on), .i_opac(opac), .g_valid(g_valid), .g_px(g_px), .g_pop(g_pop)
    );

    // Градиент (этап 5): параметры PAINT_GRAD — прямо из очереди (P_ARG), слова таблицы — из
    // очереди в P_GTAB; область — та же, что у os_draw, при каждом его запуске (и продолжении)
    os_paint paint_u (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .t_we(g_twe), .t_wa(g_wa), .t_wd(q_data),
        .p_we(pst == P_ARG && q_valid && op == OP_PGRAD), .p_wa(ai[2:0]), .p_wd(q_data),
        .i_radial(g_rad), .i_rep(g_rep), .i_opac(opac),
        .a_go(d_go && g_on), .a_xa(n_xa), .a_xb(o_xb), .a_ya(o_ya), .a_yb(o_yb), .a_rdy(g_ardy),
        .c_valid(g_valid), .c_data(g_px), .c_pop(g_pop)
    );

    // Круглые фигуры: слова фигуры — прямо из очереди (аргументы SHAPE с пятого), запуск — вместе с
    // os_draw и на ту же область. Следующая команда начнётся, когда os_draw запишет всю фигуру
    // (P_DRAWW), поэтому параметры не меняются посреди фигуры.
    os_sdf sdf (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .p_we(pst == P_ARG && q_valid && ai >= 4'd4), .p_wa(ai - 4'd4), .p_wd(q_data),
        .i_flags(w0[3:0]),
        .start(d_go && d_sdf), .i_xa(n_xa), .i_xb(o_xb), .i_ya(o_ya), .i_yb(o_yb),
        .c_valid(sd_valid), .c_data(sd_cov), .c_pop(s_pop && !d_path)
    );

    // Контуры: куски плитки — прямо из очереди (P_SEG), затем конец плитки с её видимой частью — той
    // областью, которую получит os_draw, в точках от угла плитки (a1, a2 — угол плитки в 24.8, см.
    // TILE в P_EXEC). Невидимая плитка (отсечена целиком) тоже идёт в os_path: её ячейки нужны для
    // переноса покрытия в следующую плитку полосы; os_draw её не рисует.
    wire        p_sready, p_idle;
    wire        p_we  = pst == P_SEG && p_left != '0 && q_valid && p_sready;
    wire        p_end = pst == P_SEG && p_left == '0 && p_sready;
    os_path path (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .s_we(p_we), .s_wd(q_data), .s_end(p_end),
        .e_xa(7'(n_xa - a1[19:8])), .e_xb(7'(o_xb - a1[19:8])),
        .e_ya(5'(o_ya - a2[19:8])), .e_yb(5'(o_yb - a2[19:8])),
        .e_draw(!q_empty), .e_eo(w0[23]), .e_new(w0[22]),
        .s_ready(p_sready), .idle(p_idle),
        .c_valid(p_valid), .c_data(p_cov), .c_pop(s_pop && d_path)
    );

    // ------------------------------------------------------------------
    // Текст. Строка знака из таблицы ложится в аргументы: a1 = {ay, ax}, a3 = {h, w}, a2 = {by, bx},
    // продвижение — в t_adv; программа счёта знака берёт их оттуда, как у MASK.
    // ------------------------------------------------------------------
    reg  [15:0] t_n, t_i;                     // знаков, номер текущего
    reg  [31:0] t_pair;                       // слово с двумя номерами
    reg  [15:0] t_idx;
    reg         t_ok;                         // знак есть в таблице
    reg  [20:0] t_addr;                       // пакет таблицы знаков
    reg         t_half;                       // знак во второй половине пакета
    reg  [2:0]  t_k;
    reg  [31:0] t_adv;                        // продвижение пера (24.8)
    reg  [11:0] t_tag;                        // метка места кэша (три младшие четвёрки)

    // Кэш таблицы знаков: 256 мест по 4 слова, в каждом слове 36 бит — слово таблицы и четвёрка
    // метки: в слове k — разряды [4k+3:4k] метки {поколение, старший байт номера знака}.
    reg  [35:0] gc [0:1023];
    reg  [35:0] gq;
    reg         gc_we;
    reg  [9:0]  gc_wa;
    reg  [35:0] gc_wd;
    reg  [7:0]  gen;                          // поколение шрифта, 1…255
    reg  [9:0]  gc_n;                         // очистка: место
    wire [15:0] t_want = {gen, t_idx[15:8]};  // метка нужного знака
    always_ff @(posedge clk) begin
        if (gc_we) gc[gc_wa] <= gc_wd;
        gq <= gc[{t_idx[7:0], t_k[1:0]}];
    end

    // ------------------------------------------------------------------
    // Мост. os_fast работает один. os_draw во время TEXT рисует знак, пока здесь читается строка
    // таблицы следующего: запрос строки — первым, подтверждение (ack, тактом позже) — тому, чей
    // запрос был подан. Слова чтения мост отдаёт по порядку приёма запросов, поэтому каждый принятый
    // запрос чтения встаёт в очередь владельцев (8 мест: мост держит не больше 8 чтений), и слово
    // идёт владельцу головы очереди. Слова, запрошенные до abort, — мимо всех.
    // ------------------------------------------------------------------
    reg  [11:0] rd_out;                       // слов чтения в пути
    reg  [7:0]  wr_out;                       // слов записи, ещё не забранных мостом
    reg         pr_rd, pr_wr;                 // в прошлом такте подан запрос чтения / записи
    reg  [2:0]  pr_len;
    reg         pr_t;                         //   и это запрос строки знака
    reg         of_t [0:7];                   // очередь владельцев: 1 — строка знака, 0 — os_draw
    reg  [6:0]  of_n [0:7];                   //   слов в чтении
    reg  [3:0]  of_w, of_r;
    reg  [6:0]  of_k;                         // слово головы
    wire        t_want_rq = pst == T_REQ;
    wire        of_head_t = of_w != of_r && of_t[of_r[2:0]];
    wire        rd_live   = m_rd_valid && !drain && !own_f;
    assign      drain = pst == P_DRAIN;
    assign t_ack = m_ack && pr_t;
    assign d_ack = m_ack && !pr_t && !own_f && !drain;
    assign t_rd  = rd_live && of_head_t;
    assign d_rd  = rd_live && !of_head_t;
    assign m_req   = own_f ? f_req : (t_want_rq || d_req);
    assign m_we    = own_f ? f_we : (!t_want_rq && d_we);
    assign m_addr  = own_f ? f_addr : t_want_rq ? t_addr : d_addr;
    assign m_len   = own_f ? f_len : t_want_rq ? 3'd0 : d_len;
    assign m_wdata = own_f ? f_wdata : d_wdata;
    // после abort слова записи, принятой до него, — без записи (маска 0)
    assign m_wmask = drain ? 4'd0 : own_f ? f_wmask : d_wmask;

    // Новая команда берётся, когда os_draw свободен; после TILE os_draw может ещё рисовать плитку —
    // тогда сразу берётся только следующий TILE. Любая другая команда ждёт: она может сменить
    // краску, режим, назначение или параметры фигуры, которыми os_draw и блоки покрытия ещё рисуют
    // (и её аргументы — тоже: у SHAPE они идут прямо в os_sdf).
    wire        op_go = q_valid && (!d_busy || q_data[31:24] == OP_TILE);
    assign q_pop = own_f ? (coded ? code_pop : f_qpop) :
                   (pst == P_OP && op_go) ||
                   q_valid && (pst == P_ARG || (pst == T_IDX && !t_i[0])) || p_we || g_twe;
    // после TILE разбор ждёт команду, а os_draw ещё может рисовать плитку
    assign idle  = pst == P_OP && !d_busy && p_idle;

    always_ff @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            rd_out <= '0; wr_out <= '0; pr_rd <= 1'b0; pr_wr <= 1'b0; pr_len <= '0; pr_t <= 1'b0;
            for (int e = 0; e < 8; e++) begin of_t[e] <= 1'b0; of_n[e] <= '0; end
            of_w <= '0; of_r <= '0; of_k <= '0;
        end else begin
            pr_rd  <= m_req && !m_we;
            pr_wr  <= m_req && m_we;
            pr_len <= m_len;
            pr_t   <= t_want_rq && !own_f;
            rd_out <= rd_out + ((m_ack && pr_rd) ? {6'd0, pr_len, 3'd0} + 12'd8 : 12'd0)
                             - {11'd0, m_rd_valid};
            wr_out <= wr_out + ((m_ack && pr_wr) ? {2'd0, pr_len, 3'd0} + 8'd8 : 8'd0)
                             - {7'd0, m_wr_take};
            if (abort) begin
                of_w <= '0; of_r <= '0; of_k <= '0;
            end else begin
                if (m_ack && pr_rd && !own_f && !drain) begin
                    of_t[of_w[2:0]] <= pr_t;
                    of_n[of_w[2:0]] <= {1'b0, pr_len, 3'd0} + 7'd8;
                    of_w <= of_w + 4'd1;
                end
                if (rd_live) begin
                    if (of_k + 7'd1 == of_n[of_r[2:0]]) begin of_k <= '0; of_r <= of_r + 4'd1; end
                    else of_k <= of_k + 7'd1;
                end
            end
        end
    end

    // ------------------------------------------------------------------
    // Главный автомат
    // ------------------------------------------------------------------
    // abort посреди программы TARGET или CLIP не обрывает её: отсечение не остаётся наполовину
    // новым. Программа дописывается (4 и 8 тактов), затем — то же, что после abort.
    reg         ab_late;
    wire        tc_run = pst == P_SQ1 || pst == P_SQP || pst == P_SQ0 || pst == P_SEQ;
    always_ff @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            pst <= P_GCLR; w0 <= '0; a1 <= '0; a2 <= '0; a3 <= '0; a4 <= '0; nargs <= '0; ai <= '0;
            tbl_we <= 1'b0; tbl_wa <= '0; tbl_wd <= '0;
            t_base <= '0; s_base <= '0; fa_base <= '0; t_stride <= 12'd640; s_stride <= 12'd640;
            fa_stride <= '0; t_w <= '0; t_h <= '0; s_w <= '0; s_h <= '0; fa_w <= '0; fa_h <= '0;
            t_fmt <= '0; s_fmt <= '0; fa_fmt <= 3'd4; f_tab <= '0; f_cnt <= '0;
            paint <= 32'hFFFF_FFFF; opac <= 8'd255; mode <= '0;
            pk <= 1'b0; g_rad <= 1'b0; g_rep <= '0; g_wa <= '0;
            ps_a <= 8'd255; ps_r <= 8'd255; ps_g <= 8'd255; ps_b <= 8'd255; pm_i <= '0;
            k_src <= 1'b0; lb <= '0; in_text <= 1'b0; boot <= 1'b1;
            prog <= PR_TGT; sq <= '0; u <= '0; ab_late <= 1'b0;
            fl_la <= 1'b0; fl_ra <= 1'b0; fl_ta <= 1'b0; fl_ba <= 1'b0; fl_ex <= 1'b0; fl_ey <= 1'b0;
            fl_1x <= 1'b0; fl_1y <= 1'b0; fl_oyp <= 1'b0;
            o_xa <= '0; o_xb <= '0; o_ya <= '0; o_yb <= '0; o_wb <= '0; o_rows <= '0; o_sx <= '0;
            o_r0 <= '0; o_uoff <= '0; o_rw <= '0; o_drow <= '0; o_srow <= '0;
            f_mode <= '0; f_h <= '0; f_fill <= '0;
            d_kind <= 1'b0; d_sdf <= 1'b0; d_path <= 1'b0; p_left <= '0; d_mstride <= '0; d_mfmt <= '0;
            d_img <= 1'b0;
            t_n <= '0; t_i <= '0; pen_x <= '0; pen_y <= '0; t_pair <= '0; t_idx <= '0; t_ok <= 1'b0;
            t_addr <= '0; t_half <= 1'b0; t_k <= '0; t_adv <= '0; t_tag <= '0;
            gc_we <= 1'b0; gc_wa <= '0; gc_wd <= '0; gen <= 8'd1; gc_n <= '0;
            u_xa <= '0; u_xb <= '0; u_ya <= '0; u_yb <= '0;
            flip_set <= 1'b0; flip_base <= '0; flip_stride <= 12'd640; mark <= '0; err <= 1'b0;
            pl_we <= 1'b0;
        end else if (abort && !(tc_run && (prog == PR_TGT || prog == PR_CLIP))) begin
            // поколение — дальше: место кэша, недописанное до abort, больше не совпадёт
            pst <= P_DRAIN; err <= 1'b0; flip_set <= 1'b0; tbl_we <= 1'b0; gc_we <= 1'b0; pl_we <= 1'b0;
            gen <= gen + 8'd1;
        end else begin
            flip_set <= 1'b0;
            tbl_we   <= 1'b0;
            gc_we    <= 1'b0;
            pl_we    <= 1'b0;
            if (abort) begin                    // TARGET или CLIP дописываются целиком
                ab_late <= 1'b1; err <= 1'b0; gen <= gen + 8'd1;
            end

            // ---- счёт геометрии: итог шага — исполнителям и в признаки ----
            if (u_go) begin
                case (u_oc)
                    K_XA:   o_xa   <= res[12:0];
                    K_XB:   o_xb   <= res[11:0];
                    K_YA:   o_ya   <= res[11:0];
                    K_YB:   o_yb   <= res[11:0];
                    K_WB:   o_wb   <= le0 ? 14'd0 : res[13:0];
                    K_ROWS: o_rows <= le0 ? 12'd0 : res[11:0];
                    K_SX:   o_sx   <= res[12:0];
                    K_R0:   o_r0   <= res[11:0];
                    K_UOFF: o_uoff <= res[12:0];
                    K_RW:   o_rw   <= res[12:2];
                    K_DROW: o_drow <= res[20:0];
                    K_SROW: o_srow <= res[20:0];
                    default: ;
                endcase
                case (u_fc)
                    F_LA:  fl_la <= ge;
                    F_RA:  fl_ra <= ge;
                    F_TA:  fl_ta <= ge;
                    F_BA:  fl_ba <= ge;
                    F_EX:  begin fl_ex <= le0; fl_1x <= one; end
                    F_EY:  begin fl_ey <= le0; fl_1y <= one; end
                    F_OYP: begin
                        fl_oyp <= !le0;
                        if (k_src && st_same && !le0) prog <= PR_COPYUP;   // снизу вверх
                    end
                    default: ;
                endcase
            end

            case (pst)
            P_OP: if (op_go) begin
                w0    <= q_data;
                // UPLOAD: аргументы — в a2, a3 (как у FILL и COPY)
                if (q_data[31:24] == OP_UPLOAD || q_data[31:24] == OP_BLOCK) begin nargs <= 4'd3; ai <= 4'd1; end
                else begin nargs <= args_of(q_data); ai <= '0; end
                if (args_of(q_data) == 4'd0) pst <= P_EXEC; else pst <= P_ARG;
            end
            P_ARG: if (q_valid) begin
                case (ai)
                    4'd0: a1 <= q_data;
                    4'd1: a2 <= q_data;
                    4'd2: a3 <= q_data;
                    4'd3: a4 <= q_data;
                    default: ;                          // слово фигуры — в os_sdf, градиента — в os_paint
                endcase
                ai <= ai + 4'd1;
                if (ai + 4'd1 == nargs) pst <= P_EXEC;
            end

            P_EXEC: begin
                pst <= P_OP;
                in_text <= 1'b0;
                sq <= '0;
                case (op)
                OP_NOP: ;
                OP_TARGET, OP_SOURCE, OP_FLIP: pst <= P_TBL;
                OP_PLANE:   pst <= P_PLW;
                OP_FONT: begin
                    if (a1[1:0] != 2'd0) begin err <= 1'b1; pst <= P_HALT; end
                    else begin
                        f_tab <= a1[20:0];
                        f_cnt <= a2[15:0];
                        // другая таблица, другое число знаков или «таблица изменилась» — новое поколение
                        if (a1[20:0] != f_tab || a2[15:0] != f_cnt || a2[31]) gen <= gen + 8'd1;
                        pst <= P_TBL;
                    end
                end
                OP_SURFACE: begin : surf
                    logic [2:0]  f;
                    logic [11:0] w, h;
                    logic [16:0] bits;
                    f = a2[18:16];
                    w = a3[11:0];
                    h = a3[27:16];
                    bits = {5'd0, w} << lbits(f);
                    if (a2[19] || f > 3'd6 || a3[15:12] != 4'd0 || a3[31:28] != 4'd0 ||
                        w > 12'd2040 || h > 12'd2048 || (bits + 17'd31) >> 5 > {5'd0, a2[11:0]}) begin
                        err <= 1'b1; pst <= P_HALT;
                    end else begin
                        tbl_we <= 1'b1;
                        tbl_wa <= w0[5:0];
                        tbl_wd <= {f, h, w, a2[11:0], a1[20:0]};
                    end
                end
                OP_CLIP:    begin prog <= PR_CLIP; pst <= P_SQ1; end
                OP_MARK:    mark <= a1;
                OP_PAINT:   begin paint <= a1; pk <= 1'b0; pm_i <= '0; pst <= P_PM; end
                // градиент: параметры уже в os_paint (P_ARG), здесь — вид и «за краем»
                OP_PGRAD: begin
                    if (w0[2:1] == 2'd3 || w0[23:3] != '0) begin
                        err <= 1'b1; pst <= P_HALT;
                    end else begin
                        pk <= 1'b1; g_rad <= w0[0]; g_rep <= w0[2:1];
                    end
                end
                OP_GRAD: begin
                    if (w0[8:0] == 9'd0 || w0[8:0] > 9'd256 || w0[15:9] != '0) begin
                        err <= 1'b1; pst <= P_HALT;
                    end else begin
                        p_left <= {4'd0, w0[8:0]};
                        g_wa   <= w0[23:16];
                        pst    <= P_GTAB;
                    end
                end
                OP_OPACITY: begin opac <= w0[7:0]; pm_i <= '0; pst <= P_PM; end
                OP_BLEND: begin
                    if (w0[4:0] == 5'd14 || w0[4:0] == 5'd15 || w0[4:0] > 5'd23 || w0[23:5] != '0) begin
                        err <= 1'b1; pst <= P_HALT;
                    end else begin
                        mode <= w0[4:0];
                    end
                end
                // a2 = {y, x} назначения, a3 = {h, w}; у COPY a1 = {sy, sx}, у FILL a1 = точка
                OP_FILL, OP_COPY, OP_UPLOAD, OP_BLOCK: begin : rawop
                    logic [2:0]  l;
                    logic        bad;
                    l   = lbits(t_fmt);
                    bad = a3[15:12] != 4'd0 || a3[31:28] != 4'd0 ||
                          !aligned(a2[15:0], l) || !aligned(a3[15:0], l);
                    if (op == OP_COPY)
                        bad = bad || lbits(s_fmt) != l || !aligned(a1[15:0], l);
                    if (op == OP_BLOCK)
                        bad = bad || t_fmt != 3'd0 || a3[11:0] > 12'd640 || a3[1:0] != 0 || a3[17:16] != 0;
                    if (op == OP_UPLOAD)
                        bad = bad || ({5'd0, a3[11:0]} << l) > 17'd65280;   // строка ≤ 8160 байт
                    lb    <= l;
                    k_src <= op == OP_COPY;
                    case (l)
                        3'd5:    f_fill <= a1;
                        3'd4:    f_fill <= {2{a1[15:0]}};
                        3'd3:    f_fill <= {4{a1[7:0]}};
                        3'd2:    f_fill <= {8{a1[3:0]}};
                        default: f_fill <= {32{a1[0]}};
                    endcase
                    f_mode <= op == OP_FILL ? 2'd0 : op == OP_COPY ? 2'd1 : 2'd2;
                    f_h    <= a3[27:16];
                    prog   <= op == OP_COPY ? PR_COPY : PR_RAW;
                    if (bad) begin err <= 1'b1; pst <= P_HALT; end
                    else if (a3[11:0] == '0 || a3[27:16] == '0) pst <= P_OP;   // пустой: потока нет
                    else pst <= P_SQ1;
                end
                // SHAPE считается как RECT по своей рамке; покрытие точек — из os_sdf
                // IMAGE — как MASK (та же программа: отсечение по источнику, столбец, строка источника)
                OP_RECT, OP_MASK, OP_SHAPE, OP_IMAGE: begin
                    k_src     <= 1'b0;
                    d_kind    <= op == OP_MASK || op == OP_IMAGE;
                    d_img     <= op == OP_IMAGE;
                    d_sdf     <= op == OP_SHAPE;
                    d_path    <= 1'b0;
                    d_mstride <= s_stride;
                    // картинка: RGB565, ARGB8888, ARGB4444, L8 (форматы 0…3) → 3…6
                    d_mfmt    <= op == OP_IMAGE ? 3'd3 + s_fmt :
                                 s_fmt == 3'd4 ? 3'd0 : s_fmt == 3'd5 ? 3'd1 : 3'd2;
                    prog      <= op == OP_SHAPE || op == OP_RECT ? PR_RECT : PR_MASK;
                    if ((t_fmt != 3'd0 && t_fmt != 3'd1 && t_fmt != 3'd4) ||
                        (op == OP_SHAPE && w0[23:4] != '0) ||
                        (op == OP_MASK && s_fmt < 3'd4) || (op == OP_IMAGE && s_fmt > 3'd3) ||
                        (op != OP_RECT && op != OP_SHAPE && (a3[15:12] != 4'd0 || a3[31:28] != 4'd0))) begin
                        err <= 1'b1; pst <= P_HALT;
                    end else begin
                        pst <= P_SQ1;
                    end
                end
                OP_TEXT: begin
                    t_n   <= w0[15:0];
                    t_i   <= '0;
                    pen_x <= a1;
                    pen_y <= a2;
                    k_src <= 1'b0;
                    in_text   <= 1'b1;
                    d_kind    <= 1'b1;
                    d_sdf     <= 1'b0;
                    d_path    <= 1'b0;
                    d_mstride <= fa_stride;
                    d_mfmt    <= fa_fmt == 3'd4 ? 3'd0 : fa_fmt == 3'd5 ? 3'd1 : 3'd2;
                    d_img     <= 1'b0;
                    if (t_fmt != 3'd0 && t_fmt != 3'd1 && t_fmt != 3'd4) begin
                        err <= 1'b1; pst <= P_HALT;
                    end else if (w0[15:0] != '0) begin
                        pst <= T_IDX;
                    end
                end
                // TILE считается как RECT по плитке (целые края: a1…a4 — углы плитки в 24.8);
                // покрытие точек — из os_path. Плитка, которая сама себя не видит (вне отсечения),
                // всё равно передаёт куски: os_path нужны её ячейки
                OP_TILE: begin
                    k_src  <= 1'b0;
                    d_kind <= 1'b0;
                    d_img  <= 1'b0;
                    d_sdf  <= 1'b0;
                    d_path <= 1'b1;
                    a1 <= {{2{a1[15]}}, a1[15:0], 14'd0};
                    a2 <= {{4{a1[31]}}, a1[31:16], 12'd0};
                    a3 <= {{2{a1[15]}}, a1[15:0], 14'd0} + 32'h4000;
                    a4 <= {{4{a1[31]}}, a1[31:16], 12'd0} + 32'h1000;
                    p_left <= {w0[11:0], 1'b0};
                    prog   <= PR_RECT;
                    if ((t_fmt != 3'd0 && t_fmt != 3'd1 && t_fmt != 3'd4) || w0[21:12] != '0) begin
                        err <= 1'b1; pst <= P_HALT;
                    end else begin
                        pst <= P_SQ1;
                    end
                end
                default: begin err <= 1'b1; pst <= P_HALT; end
                endcase
            end

            // строка таблицы поверхностей прочитана (tq — по w0[5:0])
            P_TBL: begin
                pst <= P_OP;
                case (op)
                OP_TARGET: begin
                    t_base <= tq_base; t_stride <= tq_stride; t_w <= tq_w; t_h <= tq_h; t_fmt <= tq_fmt;
                    prog <= PR_TGT; sq <= '0; pst <= P_SQ1;          // отсечение — вся поверхность
                end
                OP_SOURCE: begin
                    s_base <= tq_base; s_stride <= tq_stride; s_w <= tq_w; s_h <= tq_h; s_fmt <= tq_fmt;
                end
                OP_FONT: begin
                    fa_base <= tq_base; fa_stride <= tq_stride; fa_w <= tq_w; fa_h <= tq_h; fa_fmt <= tq_fmt;
                    if (tq_fmt < 3'd4) begin err <= 1'b1; pst <= P_HALT; end
                    else if (gen == 8'd0) begin gen <= 8'd1; gc_n <= '0; pst <= P_GCLR; end
                end
                default: begin                          // FLIP
                    if (tq_fmt != 3'd0) begin
                        err <= 1'b1; pst <= P_HALT;
                    end else begin
                        flip_base   <= tq_base;
                        flip_stride <= tq_stride;
                        flip_set    <= 1'b1;
                        pst         <= P_FLIP1;
                    end
                end
                endcase
            end

            // краска: альфа × прозрачность, затем каждый цвет × эту альфу; умножитель — общий,
            // произведение готово тактом позже
            P_PM: begin
                if (pm_i[0]) case (pm_i[2:1])
                    2'd0:    ps_a <= d255(mul_q[15:0]);
                    2'd1:    ps_r <= d255(mul_q[15:0]);
                    2'd2:    ps_g <= d255(mul_q[15:0]);
                    default: ps_b <= d255(mul_q[15:0]);
                endcase
                pm_i <= pm_i + 3'd1;
                if (pm_i == 3'd7) pst <= P_OP;
            end

            // ---- счёт геометрии ----
            P_SQ1: begin
                sq  <= sq + 5'd1;
                pst <= P_SQP;
            end
            P_SQP: begin
                sq  <= sq + 5'd1;
                pst <= P_SQ0;
            end
            P_SQ0: begin
                u  <= n;
                sq <= sq + 5'd1;
                pst <= P_SEQ;
            end
            P_SEQ: begin
                if (!u_go || u_last) begin : fin
                    // конец программы (или «пусто» перед шагом с XE)
                    case (prog)
                    PR_TGT, PR_CLIP: if (ab_late || abort) pst <= P_DRAIN; else pst <= P_OP;
                    PR_RAW, PR_COPY, PR_COPYUP: begin
                        // выгрузка забирает поток и тогда, когда писать нечего
                        if (q_empty && f_mode != 2'd2) pst <= P_OP;
                        else pst <= P_FAST;
                    end
                    PR_GLY:  if (q_empty) pst <= T_NEXT; else pst <= P_DRAW;
                    default: if (d_path) pst <= P_SEG;
                             else if (q_empty) pst <= P_OP;
                             else pst <= P_DRAW;
                    endcase
                    ab_late <= 1'b0;
                end else begin
                    u  <= n;
                    sq <= sq + 5'd1;
                end
            end

            P_FAST:  pst <= P_FASTW;
            P_FASTW: if (!f_busy) pst <= P_OP;
            // запуск рисования; знак текста — с нуля или продолжением, и сразу к следующему знаку
            P_DRAW: if (d_go) begin
                if (d_busy) begin
                    u_xa <= n_xa < u_xa ? n_xa : u_xa;  u_xb <= o_xb > u_xb ? o_xb : u_xb;
                    u_ya <= o_ya < u_ya ? o_ya : u_ya;  u_yb <= o_yb > u_yb ? o_yb : u_yb;
                end else begin
                    u_xa <= n_xa; u_xb <= o_xb; u_ya <= o_ya; u_yb <= o_yb;
                end
                // плитка контура: сразу к следующей команде, os_draw рисует (см. P_EXEC)
                if (in_text) pst <= T_NEXT; else if (d_path) pst <= P_OP; else pst <= P_DRAWW;
            end
            P_DRAWW: if (!d_busy) pst <= P_OP;
            // TILE: слова кусков — в os_path по слову за такт, пока у него есть место; затем конец
            // плитки (p_end) и рисование её видимой части
            P_SEG: if (p_left == '0) begin
                if (p_sready) begin if (q_empty) pst <= P_OP; else pst <= P_DRAW; end
            end else if (p_we) begin
                p_left <= p_left - 13'd1;
            end

            // GRADIENT: слова таблицы — по слову за такт
            P_GTAB: if (p_left == '0) begin
                pst <= P_OP;
            end else if (q_valid) begin
                p_left <= p_left - 13'd1;
                g_wa   <= g_wa + 8'd1;
            end

            P_FLIP1: pst <= P_FLIP2;            // ядро ставит flip_pend
            P_FLIP2: if (!flip_pend) pst <= P_OP;
            // PLANE: слой меняется только в кадровом гашении (os_scan держит окно pl_win)
            P_PLW: if (pl_win) begin pl_we <= 1'b1; pst <= P_OP; end

            // ---- текст ----
            T_IDX: begin
                if (!t_i[0]) begin
                    if (q_valid) begin
                        t_pair <= q_data;
                        t_idx  <= q_data[15:0];
                        pst    <= T_GLYPH;
                    end
                end else begin
                    t_idx <= t_pair[31:16];
                    pst   <= T_GLYPH;
                end
                t_k <= '0;                              // T_GLYPH читает слово 0 места кэша
            end
            T_GLYPH: begin : glyph
                logic [20:0] ea;
                ea = f_tab + {3'd0, t_idx, 2'b00};
                t_addr <= {ea[20:3], 3'b000};
                t_half <= ea[2];
                t_k  <= 3'd1;
                t_ok <= t_idx < f_cnt;
                if (t_idx >= f_cnt) pst <= T_NEXT;      // нет такого знака
                else                pst <= T_LK;
            end
            // слово k места приходит тактом позже адреса: t_k = 1…4 — слова 0…3
            T_LK: begin
                case (t_k)
                    3'd1: begin a1 <= gq[31:0]; t_tag[3:0]  <= gq[35:32]; end
                    3'd2: begin a3 <= gq[31:0]; t_tag[7:4]  <= gq[35:32]; end
                    3'd3: begin a2 <= gq[31:0]; t_tag[11:8] <= gq[35:32]; end
                    default: t_adv <= gq[31:0];
                endcase
                t_k <= t_k + 3'd1;
                if (t_k == 3'd4) begin
                    prog <= PR_GLY; sq <= '0;
                    if ({gq[35:32], t_tag} == t_want) pst <= P_SQ1;    // знак в кэше
                    else                              pst <= T_REQ;
                end
            end
            T_REQ: if (t_ack) begin t_k <= '0; pst <= T_WAIT; end
            // 8 слов пакета; 4 из них — строка знака: в аргументы и в кэш со своей четвёркой метки
            T_WAIT: if (t_rd) begin
                if (t_k[2] == t_half) begin
                    case (t_k[1:0])
                        2'd0: a1 <= m_rd_data;
                        2'd1: a3 <= m_rd_data;
                        2'd2: a2 <= m_rd_data;
                        default: t_adv <= m_rd_data;
                    endcase
                    gc_we <= 1'b1;
                    gc_wa <= {t_idx[7:0], t_k[1:0]};
                    gc_wd <= {4'(t_want >> {t_k[1:0], 2'b00}), m_rd_data};
                end
                t_k <= t_k + 3'd1;
                if (t_k == 3'd7) pst <= P_SQ1;
            end
            T_NEXT: begin
                pen_x <= pen_x + (t_ok ? $signed(t_adv) : 32'sd0);
                t_i   <= t_i + 16'd1;
                if (t_i + 16'd1 == t_n) pst <= T_END; else pst <= T_IDX;
            end
            T_END: if (!d_busy) pst <= P_OP;

            P_HALT: ;
            // после включения abort мог прервать очистку кэша — тогда очистка (и отсечение) заново
            P_DRAIN: if (rd_out == '0 && !m_rd_valid && wr_out == '0) begin
                if (gen == 8'd0 || boot) begin
                    if (gen == 8'd0) gen <= 8'd1;
                    gc_n <= '0; pst <= P_GCLR;
                end else pst <= P_OP;
            end
            // очистка кэша знаков: метка 0 (поколение 0) не совпадает ни с какой; после включения —
            // ещё и отсечение по пустому назначению (программа TARGET)
            P_GCLR: begin
                gc_we <= 1'b1;
                gc_wa <= gc_n;
                gc_wd <= '0;
                gc_n  <= gc_n + 10'd1;
                if (gc_n == 10'd1023) begin
                    if (boot) begin boot <= 1'b0; prog <= PR_TGT; sq <= '0; pst <= P_SQ1; end
                    else pst <= P_OP;
                end
            end
            default: pst <= P_OP;
            endcase
        end
    end
endmodule
