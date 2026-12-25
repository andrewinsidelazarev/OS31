// SPDX-License-Identifier: Apache-2.0
//
// Конвейер рисования 2D-ускорителя ядра ОС (GPU2D.md, разделы 7 и 9): «покрытие × краска ×
// смешивание», точка за такт. Этап 2: покрытие — прямоугольник с дробными краями или маска A8/A4/A1
// из поверхности (маска, знак шрифта); краска — сплошной цвет; смешивание — 22 режима в
// предумноженной альфе; назначение — RGB565, ARGB8888 или A8.
//
// ЧТО ТАКОЕ ПОКРЫТИЕ. Сглаженный край фигуры закрывает точку не целиком, а на долю c от 0 до 1.
// Точка тогда получает смесь: r = d + c · (B − d), где d — точка назначения, B — результат
// смешивания краски с d «как если бы фигура закрывала точку целиком». Так делает Skia: при c = 0
// точка не меняется, при c = 1 — полный результат, на краю — плавный переход в любом режиме.
//
// ПРЕДУМНОЖЕННАЯ АЛЬФА. Цвет хранится уже умноженным на свою непрозрачность: полупрозрачный белый
// — это (a, r, g, b) = (128, 128, 128, 128), а не (128, 255, 255, 255). Так любое наложение — одна
// формула без делений, и края смешиваются без тёмной каймы.
//
// ТОЧНОСТЬ. Все каналы — по 8 бит, значения 0…255 означают 0…1. Каждое слагаемое формулы — точное
// произведение двух 8-битных чисел (в единицах 1/65025), округление одно — в конце: d255(x) — это
// x / 255, округлённое до ближайшего. Ошибка — меньше половины младшего разряда во всех режимах
// (проверено на ПК против формул W3C Compositing в вещественных числах).
//
// РЕЖИМЫ (i_mode). s — краска, d — назначение, Sa/Da — их альфа (предумноженные значения):
//   Портер — Дафф, r = s·Fs + d·Fd:   0 SRC_OVER (обычный: s + d·(1−Sa)), 1 SRC, 2 DST, 3 DST_OVER,
//     4 SRC_IN, 5 DST_IN, 6 SRC_OUT, 7 DST_OUT, 8 SRC_ATOP, 9 DST_ATOP, 10 XOR, 11 CLEAR,
//     12 PLUS (сложение с насыщением), 13 MODULATE (s·d)
//   смешение цветов, r = s·(1−Da) + d·(1−Sa) + Sa·Da·B(Cd, Cs), альфа — как у SRC_OVER:
//     16 MULTIPLY, 17 SCREEN, 18 OVERLAY, 19 DARKEN, 20 LIGHTEN, 21 DIFFERENCE, 22 EXCLUSION,
//     23 HARD_LIGHT
//
// УСТРОЙСТВО. Область рисования (уже отсечённая, os_gpu) идёт строками, строка — кусками: кусок —
// до 64 слов назначения, выровненных на 8, не через строку SDRAM. У каждого куска место в кольце из
// четырёх мест; место проходит по кругу четыре блока:
//   G (геометрия)  — описание куска: адреса, сколько точек, покрытие строки;
//   R (чтение)     — запросы мосту: слова маски и слова назначения куска; слова приходят в память
//                    места (mmem, dmem) по очереди запросов;
//   C (счёт)       — конвейер точек: такт на точку, на выходе — слова записи с масками байтов (wmem);
//   W (запись)     — запрос записи куска, мост забирает слова.
// Пока C считает кусок k, R уже читает кусок k + 1, а W пишет кусок k − 1. Куски одной операции не
// перекрываются, поэтому чтение наперёд безопасно; следующая операция начинается, когда записан
// последний кусок этой (os_gpu ждёт busy = 0).
//
// ПРОДОЛЖЕНИЕ (i_cont, с 17.12.2026) — для знаков текста. Как только G описал последний кусок знака
// (gidle), os_gpu может дать следующий знак, не дожидаясь записи прошлого: берутся только новые
// границы области, столбец маски и адреса начальных строк (xa, xb, ya, yb, mu, drow, mrow), всё остальное — краска, режим, форматы,
// назначение, атлас — у знаков одного TEXT общее и остаётся от первого знака. Куски нового знака
// идут по кольцу вслед за кусками прошлого. os_gpu продолжает, только если знак не задевает точек
// знаков, ещё не записанных: иначе чтение назначения обогнало бы их запись.
//
// ЗАПИСЬ — кусками до 32 слов: мост (sd_bridge) принимает запись, когда в его FIFO записи (64 слова)
// есть место под все её слова; куском в 64 слова каждая запись ждала бы, пока SDRAM запишет прошлую.
//
// БЫСТРЫЙ ПУТЬ. Кусок, целиком закрытый непрозрачным прямоугольником в режиме SRC_OVER, SRC или
// CLEAR, не зависит от назначения — его не читаем (nodst).
//
// ПОКРЫТИЕ ПРЯМОУГОЛЬНИКА (с 17.12.2026 — ради места в ПЛИС). Дробным покрытие бывает только у
// крайних столбцов и строк прямоугольника: у левого — от его края x0 до конца точки, у правого — от
// начала точки до x1, у столбца, где оба края, — их разность. Все остальные точки закрыты целиком.
// Поэтому покрытие четырёх крайних мест (первый и последний столбец области, первая и последняя
// строка) считается один раз при запуске, а в точке — только «это первая точка строки?» и «это
// последняя?». os_gpu сообщает, какие края прямоугольника не отсечены (только у них покрытие
// дробное), и дроби краёв — младшие 8 бит x0, x1, y0, y1. Раньше каждая точка сравнивала свои
// края с краями прямоугольника числами по 34 бита.
//
// АДРЕСА СТРОК начала области (назначение и маска) считает os_gpu, здесь — только «+ шаг» на строку.
//
// КРУГЛЫЕ ФИГУРЫ (i_sdf, этап 3, с 18.12.2026). Покрытие точки считает os_sdf — по точке за такт, в
// том же порядке (строки области, слева направо), в каком точки идут сюда. Передняя часть конвейера
// берёт по одному покрытию на точку (s_pop) и ждёт, если его ещё нет (s_valid = 0). Фигура рисуется
// как прямоугольник (kind = 0) с покрытием столбца из os_sdf и покрытием строки 256; назначение
// читается всегда — покрытие заранее не известно. Так же рисуются плитки контура (этап 4): покрытие
// тогда — из os_path (os_gpu выбирает, откуда s_valid и s_cov), а плитки полосы идут продолжением
// (i_cont), как знаки текста.
//
// КРАСКА ПО ТОЧКАМ (i_grad, этап 5, с 18.12.2026) — градиент. Цвет каждой точки считает os_paint, в
// том же порядке обхода; передняя часть конвейера берёт по цвету на точку (g_pop) вместе с покрытием
// и ждёт, если цвета ещё нет. Цвет идёт по ступеням S1…S3 вместе с точкой (s1_p…s3_p): у сплошной
// краски там просто одна и та же краска операции. Быстрый путь «назначение не читать» у градиента —
// только в режимах SRC и CLEAR: непрозрачность цветов таблицы заранее не известна.
//
// КАРТИНКА 1 : 1 (i_mfmt ≥ 3, команда IMAGE, этап 5, с 18.12.2026). Источник читается тем же путём,
// что и маска (R → mmem), но его точка — не покрытие, а краска: RGB565, ARGB8888, ARGB4444 или L8
// раскрываются в ARGB8888 (RGB565 и L8 — непрозрачные, ARGB8888 и ARGB4444 — с предумноженной
// альфой, как всё в конвейере), покрытие — полное, общая прозрачность умножается на точку
// (d255, как у сплошной краски в os_gpu). Чтобы цвет был готов уже в передней части конвейера,
// слово mmem читается на такт раньше — по адресу точки, которая пойдёт следующей (n_ma); так же
// теперь раскрывается и маска. Кусок с источником ARGB8888 — не больше 64 точек, с 16-битным — не
// больше 128: слова источника куска (до 64 и 8 на выравнивание) помещаются в место mmem (128).
//
module os_draw (
    input  wire        clk,
    input  wire        rst_n,
    input  wire        abort,

    input  wire        start,          // такт: начать операцию (параметры — на входах)
    input  wire        i_cont,         //   продолжение: взять только область, mu и адреса строк
    output wire        busy,
    output wire        gidle,          // G свободен: можно дать продолжение

    input  wire        i_kind,         // 0 — прямоугольник с дробными краями, 1 — маска
    input  wire        i_sdf,          //   круглая фигура: покрытие — из os_sdf (s_valid, s_cov)
    input  wire [20:0] i_drow,         // назначение: начало строки ya (слово), шаг строки, формат
    input  wire [11:0] i_dstride,
    input  wire [1:0]  i_dfmt,         //   0 — RGB565, 1 — ARGB8888, 2 — A8
    input  wire [11:0] i_xa,           // область: столбцы [xa, xb), строки [ya, yb); не пустая
    input  wire [11:0] i_xb,
    input  wire [11:0] i_ya,
    input  wire [11:0] i_yb,
    input  wire [7:0]  i_fx0,          // прямоугольник: дроби краёв x0, x1, y0, y1 (1/256 точки)
    input  wire [7:0]  i_fx1,
    input  wire [7:0]  i_fy0,
    input  wire [7:0]  i_fy1,
    input  wire [5:0]  i_edge,         //   {левый, правый, верхний, нижний край не отсечён,
                                       //    область в один столбец, в одну строку}
    input  wire [20:0] i_mrow,         // маска: начало строки маски для строки ya, шаг, формат
    input  wire [11:0] i_mstride,
    input  wire [2:0]  i_mfmt,         //   0 — A8, 1 — A4, 2 — A1; картинка: 3 — RGB565, 4 — ARGB8888,
                                       //   5 — ARGB4444, 6 — L8
    input  wire [11:0] i_mu,           //   столбец маски для столбца xa назначения
    input  wire [7:0]  i_pa,           // краска, предумноженная на свою альфу и общую прозрачность
    input  wire [7:0]  i_pr,
    input  wire [7:0]  i_pg,
    input  wire [7:0]  i_pb,
    input  wire [4:0]  i_mode,         // режим смешивания
    input  wire        i_grad,         // краска — по точкам, из os_paint (g_valid, g_px)
    input  wire [7:0]  i_opac,         // общая прозрачность (у картинки — множитель каждой точки)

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
    input  wire [31:0] m_rd_data,

    // покрытия круглой фигуры (os_sdf): есть ли следующее, его значение (0…256), «взял»
    input  wire        s_valid,
    input  wire [8:0]  s_cov,
    output wire        s_pop,
    // цвета точек градиента (os_paint): ARGB8888, предумноженная альфа, уже × общая прозрачность
    input  wire        g_valid,
    input  wire [31:0] g_px,
    output wire        g_pop
);
    // ------------------------------------------------------------------
    // Параметры операции (берутся при start)
    // ------------------------------------------------------------------
    reg         kind;
    reg         ksdf;                  // круглая фигура
    reg         kgrad;                 // краска — по точкам (градиент)
    reg  [11:0] dstride, mstride;
    reg  [1:0]  bsh;                   // log2 байтов точки назначения: 1, 2, 0
    reg  [1:0]  dfmt;
    reg  [2:0]  msh;                   // log2 битов точки маски или картинки: 3, 2, 0; 4, 5, 4, 3
    reg  [2:0]  mfmt;
    reg         kimg;                  // источник — картинка: его точка — краска
    reg  [7:0]  opac;
    reg  [11:0] xa, xb, ya, yb, mu;
    reg  [8:0]  cxa, cxl, cya, cyl;     // покрытие (0…256) столбцов xa и xb − 1, строк ya и yb − 1
    reg         fxa, fxl;               //   столбец xa, xb − 1 закрыт целиком
    reg  [7:0]  pa, pr, pg, pb;
    reg         opq;                   // кусок под полным покрытием не зависит от назначения
    // режим, разобранный заранее
    reg         m_pd, m_mod;
    reg  [1:0]  m_fs, m_fd;
    reg  [2:0]  m_sk;                  // вид смешения цветов: 0 MULTIPLY … 7 HARD_LIGHT

    // ------------------------------------------------------------------
    // Кольцо из четырёх мест
    // ------------------------------------------------------------------
    localparam logic [2:0] S_FREE = 3'd0,   // свободно
                           S_DESC = 3'd1,   // описано (G), ждёт чтения
                           S_ISS  = 3'd2,   // запросы чтения поданы, слова идут
                           S_RDY  = 3'd3,   // слова в памяти места
                           S_COMP = 3'd4,   // точки в конвейере
                           S_DONE = 3'd5;   // слова записи готовы
    reg  [2:0]  sst   [0:3];
    // описание куска
    reg  [20:0] sd_d0   [0:3];         // первое слово записи (выровнено на 8)
    reg  [6:0]  sd_nw   [0:3];         // слов записи (кратно 8, до 64)
    reg  [4:0]  sd_doff [0:3];         // байтов от sd_d0 до первой точки
    reg  [8:0]  sd_n    [0:3];         // точек (1…256)
    reg         sd_fa   [0:3];         // первая точка — столбец xa, последняя — столбец xb − 1
    reg         sd_fl   [0:3];
    reg  [8:0]  sd_cy   [0:3];         // покрытие строки прямоугольником (0…256)
    reg         sd_nod  [0:3];         // назначение не читать
    reg  [20:0] sd_mw   [0:3];         // маска: первое слово чтения (выровнено на 8)
    reg  [6:0]  sd_mn   [0:3];         //   слов чтения (кратно 8, до 72)
    reg  [7:0]  sd_mo   [0:3];         //   бит первой точки от sd_mw
    reg  [5:0]  sd_wf   [0:3];         // первое и последнее слово с точками (остальные — без записи)
    reg  [5:0]  sd_wl   [0:3];
    reg  [7:0]  pend    [0:3];         // слов чтения в пути

    // ------------------------------------------------------------------
    // G — геометрия
    // ------------------------------------------------------------------
    typedef enum logic [2:0] { G_IDLE, G_ROW, G_C1, G_C2, G_C3 } gst_t;
    gst_t       gst;
    reg  [1:0]  g_ptr;
    reg  [11:0] gy, gx, gu;
    reg  [20:0] g_drow, g_mrow;        // начало строки назначения и маски (слово)
    reg  [8:0]  g_cy;
    reg  [22:0] c_db;                  // байт первой точки куска
    reg  [25:0] c_mb;                  // бит первой точки маски
    reg  [11:0] c_rem;                 // точек до конца строки области
    reg  [20:0] c_d0;
    reg  [4:0]  c_doff;
    reg  [8:0]  c_n;

    // ------------------------------------------------------------------
    // R — чтение; очередь поданных запросов: куда класть слова, которые придут
    // ------------------------------------------------------------------
    typedef enum logic [1:0] { R_IDLE, R_MASK, R_DEST, R_FIN } rst_t;
    rst_t       rst;
    reg  [1:0]  r_ptr;
    reg  [20:0] r_addr;
    reg  [7:0]  r_left;
    reg  [6:0]  r_mp;                  // кусок маски piece_of(r_addr, r_left) — посчитан заранее
    reg  [6:0]  r_idx;
    reg  [1:0]  rq_slot [0:7];
    reg         rq_msk  [0:7];
    reg  [6:0]  rq_base [0:7];
    reg  [6:0]  rq_n    [0:7];
    reg  [3:0]  rq_w, rq_r;
    reg  [6:0]  a_k;                   // слово пришедшего запроса

    // ------------------------------------------------------------------
    // W — запись
    // ------------------------------------------------------------------
    typedef enum logic [1:0] { W_IDLE, W_REQ, W_X } wst_t;
    wst_t       wst;
    reg  [1:0]  w_ptr;
    reg  [6:0]  taken;                 // слов места забрано мостом
    reg  [6:0]  w_off;                 // первое слово места в текущем запросе (0 или 32)
    reg  [5:0]  rp;

    // кусок чтения: не больше 64 слов и не через границу строки SDRAM
    function automatic [6:0] piece_of(input [20:0] a, input [7:0] left);
        logic [8:0] to_row, c;
        to_row = 9'd256 - {1'b0, a[7:0]};
        c = left < 8'd64 ? {1'b0, left} : 9'd64;
        if (to_row < c) c = to_row;
        piece_of = c[6:0];
    endfunction

    wire        r_want = rst == R_MASK || rst == R_DEST;
    wire        w_want = wst == W_REQ;
    wire [6:0]  w_rest = sd_nw[w_ptr] - w_off;
    wire [6:0]  w_cnt  = w_rest > 7'd32 ? 7'd32 : w_rest;     // слов в запросе записи
    // Кусок маски — из регистра r_mp: он считается в тот же фронт, когда меняются r_addr и r_left
    // (ниже, автомат R). Раньше piece_of стоял прямо на пути длины запроса в мост SDRAM: r_left →
    // 7 уровней LUT → выбор клиента → место в мосту → take → ack — худший путь clk_mem в сборке
    // 18.12.2026 (этап 8). Значение и такты — те же.
    wire [6:0]  r_piece = rst == R_MASK ? r_mp : sd_nw[r_ptr];
    wire        rq_room = (rq_w - rq_r) != 4'd8;
    // Мост принимает запрос в такте take и отвечает ack тактом позже; кто подал запрос в прошлом
    // такте — того и ack. Запись — первой: её место в кольце ждёт, чтение может подождать.
    reg         pres_w;
    wire        w_ack = m_ack && pres_w;
    wire        r_ack = m_ack && !pres_w;
    assign m_req  = w_want || (r_want && rq_room);
    assign m_we   = w_want;
    assign m_addr = w_want ? sd_d0[w_ptr] + {14'd0, w_off} : (rst == R_MASK ? r_addr : sd_d0[r_ptr]);
    assign m_len  = w_want ? 3'((w_cnt - 7'd1) >> 3) : 3'((r_piece - 7'd1) >> 3);

    // ------------------------------------------------------------------
    // Память мест: назначение (64 слова на место), маска (128), запись (64 слова с масками)
    // ------------------------------------------------------------------
    reg  [31:0] dmem [0:255];
    reg  [31:0] mmem [0:511];
    reg  [35:0] wmem [0:255];
    reg  [31:0] dq, mq;
    reg  [35:0] wq;

    // приход слова чтения: место и область — из головы очереди запросов
    wire [1:0]  a_slot = rq_slot[rq_r[2:0]];
    wire        a_msk  = rq_msk[rq_r[2:0]];
    wire [6:0]  a_idx  = rq_base[rq_r[2:0]] + a_k;
    wire        a_last = a_k + 7'd1 == rq_n[rq_r[2:0]];

    // ------------------------------------------------------------------
    // C — конвейер точек. Передняя часть: номер точки fi в куске места c_ptr
    // ------------------------------------------------------------------
    reg  [1:0]  c_ptr;
    reg         cf_on;
    reg  [8:0]  fi;
    // точка идёт в конвейер, если покрытие для неё есть (у круглой фигуры — из os_sdf) и цвет (у
    // градиента — из os_paint); покрытие и цвет забираются в одном такте
    wire        f_go = cf_on && (!ksdf || s_valid) && (!kgrad || g_valid);
    assign      s_pop = f_go && ksdf;
    assign      g_pop = f_go && kgrad;
    wire [8:0]  f_db = {4'd0, sd_doff[c_ptr]} + (fi << bsh);           // байт точки от sd_d0
    wire [11:0] f_mb = {4'd0, sd_mo[c_ptr]} + ({3'd0, fi} << msh);
    wire [7:0]  f_da = {c_ptr, f_db[7:2]};
    // слово маски (картинки) читается на такт раньше — для точки, которая будет в передней части в
    // следующем такте: в mq всегда слово точки fi, и её покрытие (цвет) готово до f_go
    wire        f_end = f_go && fi + 9'd1 == sd_n[c_ptr];
    wire [1:0]  n_cp  = f_end ? c_ptr + 2'd1 : c_ptr;
    wire [8:0]  n_fi  = (!cf_on || f_end) ? 9'd0 : f_go ? fi + 9'd1 : fi;
    wire [11:0] n_mb  = {4'd0, sd_mo[n_cp]} + ({3'd0, n_fi} << msh);
    wire [8:0]  n_ma  = {n_cp, n_mb[11:5]};

    always_ff @(posedge clk) begin
        if (m_rd_valid && !a_msk) dmem[{a_slot, a_idx[5:0]}] <= m_rd_data;
        if (m_rd_valid &&  a_msk) mmem[{a_slot, a_idx}] <= m_rd_data;
        dq <= dmem[f_da];
        mq <= mmem[n_ma];
    end

    // покрытие маской точки из её слова (b — разряд точки в слове); у картинки — полное
    function automatic [7:0] mval(input [2:0] f, input [31:0] w, input [4:0] b);
        case (f)
            3'd0:    mval = w[{b[4:3], 3'b000} +: 8];
            3'd1:    mval = {2{w[{b[4:2], 2'b00} +: 4]}};
            3'd2:    mval = {8{w[b]}};
            default: mval = 8'd255;
        endcase
    endfunction
    // точка картинки → ARGB8888 (каналы 5 и 6 бит — повтором старших разрядов, 4 бита — × 17)
    function automatic [31:0] ipix(input [2:0] f, input [31:0] w, input [4:0] b);
        logic [15:0] h;
        logic [7:0]  l;
        h = b[4] ? w[31:16] : w[15:0];
        l = w[{b[4:3], 3'b000} +: 8];
        case (f)
            3'd3:    ipix = {8'd255, h[15:11], h[15:13], h[10:5], h[10:9], h[4:0], h[4:2]};
            3'd5:    ipix = {{2{h[15:12]}}, {2{h[11:8]}}, {2{h[7:4]}}, {2{h[3:0]}}};
            3'd6:    ipix = {8'd255, l, l, l};
            default: ipix = w;
        endcase
    endfunction

    // ступени конвейера: v — точка есть, sl — место, ls — последняя точка куска,
    // wi — слово записи, ln — байт в слове
    reg         s1_v, s1_ls, s1_nod;
    reg  [1:0]  s1_sl, s1_ln;
    reg  [5:0]  s1_wi;
    reg  [7:0]  s1_mv;                 // покрытие маской
    reg  [8:0]  s1_cx, s1_cy;          // покрытие прямоугольником: столбец и строка, 0…256
    reg  [31:0] s1_p, s2_p, s3_p;      // краска точки ARGB (предумноженная)
    // точка картинки — в своём регистре, отдельно от s1_p: умножитель на прозрачность (S1 → S2)
    // берёт её только отсюда. Если бы картинка шла через общий выбор краски s1_p, путь градиента
    // (FIFO os_paint — блок BSRAM, его выход синтез сливает с s1_p) шёл бы через умножитель и
    // не укладывался в такт clk_mem (сборка 18.12.2026: 58,8 МГц при нужных 60,75)
    reg  [31:0] s1_ip;

    reg         s2_v, s2_ls;
    reg  [1:0]  s2_sl, s2_ln;
    reg  [5:0]  s2_wi;
    reg  [31:0] s2_dp;                 // точка назначения как есть
    reg  [7:0]  s2_mv;                 // покрытие маской
    reg  [8:0]  s2_ox, s2_cy;          // покрытие прямоугольником: столбец и строка, 0…256

    reg         s3_v, s3_ls;
    reg  [1:0]  s3_sl, s3_ln;
    reg  [5:0]  s3_wi;
    reg  [7:0]  s3_mv;
    reg  [16:0] s3_cxy;
    reg  [7:0]  s3_da, s3_dr, s3_dg, s3_db;              // назначение, 8 бит на канал
    reg  [15:0] s3_p1r, s3_p1g, s3_p1b, s3_p2r, s3_p2g, s3_p2b, s3_p3r, s3_p3g, s3_p3b, s3_q;

    // Сумма канала (в единицах 1/65025) = u + v + a − n: u, v — слагаемые Портера — Даффа (или
    // s·(1−Da) и d·(1−Sa) у смешения), a − n — слагаемое Sa·Da·B смешения (см. «Арифметика точки»).
    reg         s4_v, s4_ls;
    reg  [1:0]  s4_sl, s4_ln;
    reg  [5:0]  s4_wi;
    reg  [7:0]  s4_c;
    reg  [7:0]  s4_da, s4_dr, s4_dg, s4_db;
    reg  [15:0] s4_ua, s4_ur, s4_ug, s4_ub, s4_va, s4_vr, s4_vg, s4_vb;
    reg  [17:0] s4_ar, s4_ag, s4_ab, s4_nr, s4_ng, s4_nb;

    reg         s5_v, s5_ls;
    reg  [1:0]  s5_sl, s5_ln;
    reg  [5:0]  s5_wi;
    reg  [7:0]  s5_c;
    reg  [7:0]  s5_da, s5_dr, s5_dg, s5_db;
    reg  [17:0] s5_xa, s5_xr, s5_xg, s5_xb;              // сумма канала, ещё без ограничения

    reg         s6_v, s6_ls;
    reg  [1:0]  s6_sl, s6_ln;
    reg  [5:0]  s6_wi;
    reg  [7:0]  s6_c;
    reg  [7:0]  s6_da, s6_dr, s6_dg, s6_db;
    reg  [7:0]  s6_ba, s6_br, s6_bg, s6_bb;              // B — результат режима

    // Смесь d + c·(B − d) = (d·(255 − c) + c·B) / 255: два произведения и сумма — один блок DSP
    // «умножение со сложением» на канал, без сумматоров в логике (255 − c — это просто ~c).
    reg         s7_v, s7_ls;
    reg  [1:0]  s7_sl, s7_ln;
    reg  [5:0]  s7_wi;
    reg         s7_we;
    reg  [7:0]  s7_c, s7_nc;                             // покрытие c (0…255) и 255 − c
    reg  [7:0]  s7_da, s7_dr, s7_dg, s7_db;
    reg  [7:0]  s7_ba, s7_br, s7_bg, s7_bb;

    reg         s7s_v, s7s_ls;
    reg  [1:0]  s7s_sl, s7s_ln;
    reg  [5:0]  s7s_wi;
    reg         s7s_we;
    reg  [15:0] s7s_la, s7s_lr, s7s_lg, s7s_lb;          // d·(255 − c) + c·B

    reg         s8_v, s8_ls;
    reg  [1:0]  s8_sl, s8_ln;
    reg  [5:0]  s8_wi;
    reg         s8_we;
    reg  [7:0]  s8_a, s8_r, s8_g, s8_b;                  // итог точки

    reg         s9_v, s9_ls, s9_le;
    reg  [1:0]  s9_sl;
    reg  [5:0]  s9_wi;
    reg  [31:0] s9_d;                                    // точка на своём месте в слове
    reg  [3:0]  s9_m;                                    // её байты

    // упаковщик: слово записи собирается из точек
    reg         k_v;
    reg  [31:0] k_d;
    reg  [3:0]  k_m;
    wire [31:0] k_nd = (k_v ? k_d : 32'd0) | s9_d;
    wire [3:0]  k_nm = (k_v ? k_m : 4'd0) | s9_m;
    wire        k_we = s9_v && (s9_le || s9_ls);

    // слово записи для моста: wq всегда равно wmem[w_ptr, rp], rp сдвигается с каждым wr_take;
    // слова вне [sd_wf, sd_wl] — без записи
    wire [5:0]  rp_next = rp + {5'd0, wst == W_X && m_wr_take};
    always_ff @(posedge clk) begin
        if (k_we) wmem[{s9_sl, s9_wi}] <= {k_nm, k_nd};
        wq <= wmem[{w_ptr, rp_next}];
    end
    assign m_wdata = wq[31:0];
    assign m_wmask = (rp >= sd_wf[w_ptr] && rp <= sd_wl[w_ptr]) ? wq[35:32] : 4'd0;

    wire        all_free = sst[0] == S_FREE && sst[1] == S_FREE && sst[2] == S_FREE && sst[3] == S_FREE;
    assign busy  = gst != G_IDLE || !all_free;
    assign gidle = gst == G_IDLE;

    // ------------------------------------------------------------------
    // Арифметика точки
    // ------------------------------------------------------------------
    // x / 255 с округлением до ближайшего; x — сумма, ограниченная 0…65025 (там формула точна)
    function automatic [7:0] d255(input [15:0] x);
        logic [16:0] y;
        y = {1'b0, x} + 17'd128;
        d255 = 8'((y + (y >> 8)) >> 8);
    endfunction
    // то же для суммы канала с ограничением сверху 255: формула d255 растёт вместе с x, и уже при
    // x = 65025 даёт 255 — поэтому сумму не надо сначала ограничивать до 65025 (PLUS и пр.).
    // Снизу ограничивать не нужно: сумма канала u + v + a − n не бывает меньше нуля (см. S4 → S5).
    function automatic [7:0] b255(input [17:0] x);
        logic [18:0] y;
        logic [10:0] q;
        y = {1'b0, x} + 19'd128;
        q = 11'((y + (y >> 8)) >> 8);
        b255 = q > 11'd255 ? 8'd255 : q[7:0];
    endfunction
    // покрытие крайнего места: a (до правого края) − b (до левого), не меньше 0
    function automatic [8:0] cov(input [8:0] a, input [7:0] b);
        logic [9:0] d;
        d = {1'b0, a} - {2'b00, b};
        cov = d[9] ? 9'd0 : d[8:0];
    endfunction

    // Слагаемые канала цвета: сумма = u + v + a − n. p1 = cs·Da, p2 = cd·Sa, p3 = cs·cd, q = Sa·Da.
    //   Портер — Дафф: u = s·Fs, v = d·Fd, a = n = 0.
    //   Смешение: u = s·(1 − Da) = S − p1, v = d·(1 − Sa) = D − p2 (S = 255·cs, D = 255·cd), а
    //   Sa·Da·B = a − n. Все виды B собраны из немногих общих частей: Y = p1 + p2, меньшее из p1 и p2,
    //   N = 2·p3 + q. Например, LIGHTEN — большее = Y − меньшее; DIFFERENCE |p1 − p2| = Y − 2·меньшее;
    //   «светлая» половина OVERLAY и HARD_LIGHT 2·(p1 + p2 − p3) − q = 2·Y − N. Так на канал — семь
    //   сумматоров вместо двух десятков, а итог — тот же до бита (это тождества целых чисел).
    // Границы: u, v ≤ 65025; a ≤ 2·Y ≤ 260100; n ≤ N ≤ 195075 — по 16 и 18 бит.
    task automatic terms(input [7:0] cs, input [7:0] cd, input [7:0] ad, input hard,
                         input [15:0] p1, input [15:0] p2, input [15:0] p3, input [15:0] q,
                         output logic [15:0] u, output logic [15:0] v,
                         output logic [17:0] a, output logic [17:0] n);
        logic [15:0] S, D, SP1, DP2, mn;
        logic [16:0] Y;
        logic [17:0] N;
        logic        dark;                                       // «тёмная» половина: 2·p3
        S   = {cs, 8'd0} - {8'd0, cs};
        D   = {cd, 8'd0} - {8'd0, cd};
        SP1 = S - p1;
        DP2 = D - p2;
        Y   = {1'b0, p1} + {1'b0, p2};
        mn  = p1 < p2 ? p1 : p2;
        N   = {1'b0, p3, 1'b0} + {2'd0, q};
        dark = m_sk == 3'd2 ? {cd, 1'b0} <= {1'b0, ad}            // OVERLAY: по назначению
                            : hard;                               // HARD_LIGHT: по краске
        u = '0; v = '0; a = '0; n = '0;
        if (m_pd) begin
            case (m_fs) 2'd0: u = '0; 2'd1: u = S; 2'd2: u = p1; default: u = SP1; endcase
            case (m_fd) 2'd0: v = '0; 2'd1: v = D; 2'd2: v = p2; default: v = DP2; endcase
        end else if (m_mod) begin
            u = p3;
        end else begin
            u = SP1;
            v = DP2;
            case (m_sk)
                3'd0: a = {2'd0, p3};                                   // MULTIPLY
                3'd1: begin a = {1'b0, Y}; n = {2'd0, p3}; end          // SCREEN
                3'd3: a = {2'd0, mn};                                   // DARKEN
                3'd4: begin a = {1'b0, Y}; n = {2'd0, mn}; end          // LIGHTEN
                3'd5: begin a = {1'b0, Y}; n = {1'b0, mn, 1'b0}; end    // DIFFERENCE
                3'd6: begin a = {1'b0, Y}; n = {1'b0, p3, 1'b0}; end    // EXCLUSION
                default: if (dark) a = {1'b0, p3, 1'b0};                // OVERLAY, HARD_LIGHT
                         else begin a = {Y, 1'b0}; n = N; end
            endcase
        end
    endtask
    // Слагаемые альфы: у альфы cs = Sa, cd = Da, все произведения — q; смешение — как SRC_OVER
    task automatic aterms(input [7:0] as_, input [7:0] ad, input [15:0] q,
                          output logic [15:0] u, output logic [15:0] v);
        logic [15:0] S, D;
        S = {as_, 8'd0} - {8'd0, as_};
        D = {ad, 8'd0} - {8'd0, ad};
        u = '0; v = '0;
        if (m_pd) begin
            case (m_fs) 2'd0: u = '0; 2'd1: u = S; 2'd2: u = q; default: u = S - q; endcase
            case (m_fd) 2'd0: v = '0; 2'd1: v = D; 2'd2: v = q; default: v = D - q; endcase
        end else if (m_mod) begin
            u = q;
        end else begin
            u = S;
            v = D - q;
        end
    endtask

    // ------------------------------------------------------------------
    // Основной блок
    // ------------------------------------------------------------------
    always_ff @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            kind <= 1'b0; ksdf <= 1'b0; kgrad <= 1'b0; dstride <= '0; mstride <= '0; bsh <= '0;
            dfmt <= '0; msh <= '0; mfmt <= '0; kimg <= 1'b0; opac <= 8'd255;
            xa <= '0; xb <= '0; ya <= '0; yb <= '0; mu <= '0;
            cxa <= '0; cxl <= '0; cya <= '0; cyl <= '0; fxa <= 1'b0; fxl <= 1'b0;
            pa <= '0; pr <= '0; pg <= '0; pb <= '0;
            opq <= 1'b0; m_pd <= 1'b1; m_mod <= 1'b0;
            m_fs <= 2'd1; m_fd <= 2'd3; m_sk <= '0;
            for (int s = 0; s < 4; s++) begin
                sst[s] <= S_FREE; pend[s] <= '0;
                sd_d0[s] <= '0; sd_nw[s] <= '0; sd_doff[s] <= '0; sd_n[s] <= '0;
                sd_fa[s] <= 1'b0; sd_fl[s] <= 1'b0;
                sd_cy[s] <= '0; sd_nod[s] <= 1'b0; sd_mw[s] <= '0; sd_mn[s] <= '0; sd_mo[s] <= '0;
                sd_wf[s] <= '0; sd_wl[s] <= '0;
            end
            for (int e = 0; e < 8; e++) begin
                rq_slot[e] <= '0; rq_msk[e] <= 1'b0; rq_base[e] <= '0; rq_n[e] <= '0;
            end
            gst <= G_IDLE; g_ptr <= '0; gy <= '0; gx <= '0; gu <= '0; g_drow <= '0; g_mrow <= '0;
            g_cy <= '0; c_db <= '0; c_mb <= '0; c_rem <= '0; c_d0 <= '0; c_doff <= '0; c_n <= '0;
            rst <= R_IDLE; r_ptr <= '0; r_addr <= '0; r_left <= '0; r_mp <= '0; r_idx <= '0;
            rq_w <= '0; rq_r <= '0; a_k <= '0;
            wst <= W_IDLE; w_ptr <= '0; taken <= '0; w_off <= '0; rp <= '0; pres_w <= 1'b0;
            c_ptr <= '0; cf_on <= 1'b0; fi <= '0;
            s1_v <= 1'b0; s2_v <= 1'b0; s3_v <= 1'b0; s4_v <= 1'b0; s5_v <= 1'b0;
            s6_v <= 1'b0; s7_v <= 1'b0; s7s_v <= 1'b0; s8_v <= 1'b0; s9_v <= 1'b0;
            k_v <= 1'b0; k_d <= '0; k_m <= '0;
        end else if (abort) begin
            for (int s = 0; s < 4; s++) begin sst[s] <= S_FREE; pend[s] <= '0; end
            gst <= G_IDLE; rst <= R_IDLE; wst <= W_IDLE; cf_on <= 1'b0;
            g_ptr <= '0; r_ptr <= '0; w_ptr <= '0; c_ptr <= '0; rq_w <= '0; rq_r <= '0; a_k <= '0;
            rp <= '0; w_off <= '0; pres_w <= 1'b0; k_v <= 1'b0;
            s1_v <= 1'b0; s2_v <= 1'b0; s3_v <= 1'b0; s4_v <= 1'b0; s5_v <= 1'b0;
            s6_v <= 1'b0; s7_v <= 1'b0; s7s_v <= 1'b0; s8_v <= 1'b0; s9_v <= 1'b0;
        end else begin
            pres_w <= w_want;

            // ==== G: геометрия ====
            // запуск: область и точка маски — всегда
            if (gst == G_IDLE && start) begin
                xa <= i_xa; xb <= i_xb; ya <= i_ya; yb <= i_yb; mu <= i_mu;
                g_drow <= i_drow; g_mrow <= i_mrow; gy <= i_ya;
                gst <= G_ROW;
            end
            // новая операция (не продолжение): все параметры; конвейер C ещё пуст (busy = 0)
            if (gst == G_IDLE && start && !i_cont) begin : prm
                logic [8:0] a, l, c;
                kind <= i_kind; ksdf <= i_sdf; kgrad <= i_grad; dstride <= i_dstride; dfmt <= i_dfmt;
                bsh  <= i_dfmt == 2'd0 ? 2'd1 : i_dfmt == 2'd1 ? 2'd2 : 2'd0;
                mstride <= i_mstride; mfmt <= i_mfmt; opac <= i_opac;
                // картинка — только у операции с маской (IMAGE): формат i_mfmt остаётся от прошлой
                // команды, и TILE (покрытие из os_path) его не меняет — без i_kind плитка после
                // картинки взяла бы краску из слова источника (стенд tb_gpu, 18.12.2026)
                kimg <= i_kind && i_mfmt >= 3'd3;
                case (i_mfmt)
                    3'd0, 3'd6: msh <= 3'd3;
                    3'd1:       msh <= 3'd2;
                    3'd2:       msh <= 3'd0;
                    3'd4:       msh <= 3'd5;
                    default:    msh <= 3'd4;
                endcase
                // покрытие крайних столбцов: правый край закрывает точку до x1 (1…256 от её начала),
                // левый открывает её с x0 (0…255); в столбце, где оба края, — разность, не меньше 0
                c = i_fx1 == 8'd0 ? 9'd256 : {1'b0, i_fx1};
                a = cov(i_edge[4] && i_edge[1] ? c : 9'd256, i_edge[5] ? i_fx0 : 8'd0);
                l = cov(i_edge[4] ? c : 9'd256, i_edge[5] && i_edge[1] ? i_fx0 : 8'd0);
                cxa <= a; cxl <= l; fxa <= a == 9'd256; fxl <= l == 9'd256;
                c = i_fy1 == 8'd0 ? 9'd256 : {1'b0, i_fy1};
                cya <= cov(i_edge[2] && i_edge[0] ? c : 9'd256, i_edge[3] ? i_fy0 : 8'd0);
                cyl <= cov(i_edge[2] ? c : 9'd256, i_edge[3] && i_edge[0] ? i_fy0 : 8'd0);
                pa <= i_pa; pr <= i_pr; pg <= i_pg; pb <= i_pb;
                opq <= i_mode == 5'd1 || i_mode == 5'd11 || (i_mode == 5'd0 && i_pa == 8'd255 && !i_grad);
                m_pd   <= i_mode <= 5'd12;
                m_mod  <= i_mode == 5'd13;
                m_sk   <= i_mode[2:0];
                case (i_mode)
                    5'd0:  begin m_fs <= 2'd1; m_fd <= 2'd3; end      // SRC_OVER
                    5'd1:  begin m_fs <= 2'd1; m_fd <= 2'd0; end      // SRC
                    5'd2:  begin m_fs <= 2'd0; m_fd <= 2'd1; end      // DST
                    5'd3:  begin m_fs <= 2'd3; m_fd <= 2'd1; end      // DST_OVER
                    5'd4:  begin m_fs <= 2'd2; m_fd <= 2'd0; end      // SRC_IN
                    5'd5:  begin m_fs <= 2'd0; m_fd <= 2'd2; end      // DST_IN
                    5'd6:  begin m_fs <= 2'd3; m_fd <= 2'd0; end      // SRC_OUT
                    5'd7:  begin m_fs <= 2'd0; m_fd <= 2'd3; end      // DST_OUT
                    5'd8:  begin m_fs <= 2'd2; m_fd <= 2'd3; end      // SRC_ATOP
                    5'd9:  begin m_fs <= 2'd3; m_fd <= 2'd2; end      // DST_ATOP
                    5'd10: begin m_fs <= 2'd3; m_fd <= 2'd3; end      // XOR
                    5'd12: begin m_fs <= 2'd1; m_fd <= 2'd1; end      // PLUS
                    default: begin m_fs <= 2'd0; m_fd <= 2'd0; end    // CLEAR
                endcase
            end
            case (gst)
            G_IDLE: ;                                   // запуск — выше
            G_ROW: begin
                g_cy <= kind ? 9'd256 : gy == ya ? cya : gy + 12'd1 == yb ? cyl : 9'd256;
                gx  <= xa;
                gu  <= mu;
                gst <= G_C1;
            end
            G_C1: begin
                c_db  <= {g_drow, 2'b00} + ({11'd0, gx} << bsh);
                c_mb  <= {g_mrow, 5'b00000} + ({14'd0, gu} << msh);
                c_rem <= xb - gx;
                gst   <= G_C2;
            end
            G_C2: begin : c2
                logic [21:0] d0, e1, e2, e;
                logic [9:0]  nb, nmax, nsrc;
                d0 = {1'b0, c_db[22:5], 3'b000};
                e1 = d0 + 22'd64;                                  // не больше 64 слов
                e2 = {d0[21:8] + 14'd1, 8'd0};                     // не через строку SDRAM
                e  = e1 < e2 ? e1 : e2;
                nb = 10'({e[7:0], 2'b00} - {c_db[9:0]});           // байтов до конца куска (≤ 256)
                nmax = nb >> bsh;
                // у картинки 32 и 16 бит на точку — ещё и по месту в mmem (64 слова и 8 на выравнивание)
                nsrc = msh == 3'd5 ? 10'd64 : msh == 3'd4 ? 10'd128 : 10'd256;
                if (kind && nmax > nsrc) nmax = nsrc;
                c_d0   <= d0[20:0];
                c_doff <= c_db[4:0];
                c_n    <= {3'd0, c_rem} < {2'd0, nmax} ? c_rem[8:0] : nmax[8:0];
                gst    <= G_C3;
            end
            G_C3: if (sst[g_ptr] == S_FREE) begin : c3
                logic [9:0]  nbytes, dend;
                logic [11:0] mbits;
                logic [12:0] mend;
                logic        fa, fl;
                nbytes = {1'b0, c_n} << bsh;
                dend   = {5'd0, c_doff} + nbytes;                  // байт за последней точкой
                mbits  = {3'd0, c_n} << msh;
                mend   = {5'd0, c_mb[7:0]} + {1'b0, mbits};
                fa     = gx == xa;                                 // кусок с первого столбца
                fl     = {3'd0, c_n} == c_rem;                     //   до последнего
                sd_d0[g_ptr]   <= c_d0;
                sd_nw[g_ptr]   <= 7'(((dend + 10'd31) >> 5) << 3);
                sd_doff[g_ptr] <= c_doff;
                sd_n[g_ptr]    <= c_n;
                sd_fa[g_ptr]   <= fa;
                sd_fl[g_ptr]   <= fl;
                sd_cy[g_ptr]   <= g_cy;
                sd_nod[g_ptr]  <= !kind && !ksdf && opq && g_cy == 9'd256 && (!fa || fxa) && (!fl || fxl);
                sd_mw[g_ptr]   <= {c_mb[25:8], 3'b000};
                sd_mn[g_ptr]   <= 7'(((mend + 13'd255) >> 8) << 3);
                sd_mo[g_ptr]   <= c_mb[7:0];
                sd_wf[g_ptr]   <= c_doff[4:2];
                sd_wl[g_ptr]   <= 6'((dend - 10'd1) >> 2);
                sst[g_ptr]     <= S_DESC;
                g_ptr <= g_ptr + 2'd1;
                gx    <= gx + {3'd0, c_n};
                gu    <= gu + {3'd0, c_n};
                if ({3'd0, c_n} == c_rem) begin
                    gy     <= gy + 12'd1;
                    g_drow <= g_drow + {9'd0, dstride};
                    g_mrow <= g_mrow + {9'd0, mstride};
                    if (gy + 12'd1 == yb) gst <= G_IDLE; else gst <= G_ROW;
                end else begin
                    gst    <= G_C1;
                end
            end
            default: gst <= G_IDLE;
            endcase

            // ==== R: запросы чтения ====
            case (rst)
            R_IDLE: if (sst[r_ptr] == S_DESC) begin
                r_addr <= sd_mw[r_ptr];
                r_left <= {1'b0, sd_mn[r_ptr]};
                r_mp   <= piece_of(sd_mw[r_ptr], {1'b0, sd_mn[r_ptr]});
                r_idx  <= '0;
                if (kind)                rst <= R_MASK;
                else if (!sd_nod[r_ptr]) rst <= R_DEST;
                else                     rst <= R_FIN;
            end
            R_MASK: if (r_ack) begin
                r_addr <= r_addr + {14'd0, r_piece};
                r_left <= r_left - {1'b0, r_piece};
                r_mp   <= piece_of(r_addr + {14'd0, r_piece}, r_left - {1'b0, r_piece});
                r_idx  <= r_idx + r_piece;
                if (r_left == {1'b0, r_piece}) begin
                    if (sd_nod[r_ptr]) rst <= R_FIN; else rst <= R_DEST;
                end
            end
            R_DEST: if (r_ack) rst <= R_FIN;
            R_FIN: begin
                sst[r_ptr] <= S_ISS;
                r_ptr <= r_ptr + 2'd1;
                rst   <= R_IDLE;
            end
            endcase
            // принятый запрос — в очередь ожидания слов
            if (r_ack) begin
                rq_slot[rq_w[2:0]] <= r_ptr;
                rq_msk[rq_w[2:0]]  <= rst == R_MASK;
                rq_base[rq_w[2:0]] <= rst == R_MASK ? r_idx : 7'd0;
                rq_n[rq_w[2:0]]    <= r_piece;
                rq_w <= rq_w + 4'd1;
            end
            // слова в пути: + при приёме запроса, − при приходе слова
            for (int s = 0; s < 4; s++) begin : pending
                logic [7:0] inc, dec;
                inc = (r_ack && r_ptr == 2'(s)) ? {1'b0, r_piece} : 8'd0;
                dec = (m_rd_valid && a_slot == 2'(s)) ? 8'd1 : 8'd0;
                pend[s] <= pend[s] + inc - dec;
                if (sst[s] == S_ISS && pend[s] == 8'd0) sst[s] <= S_RDY;
            end
            if (m_rd_valid) begin
                if (a_last) begin
                    a_k  <= '0;
                    rq_r <= rq_r + 4'd1;
                end else begin
                    a_k <= a_k + 7'd1;
                end
            end

            // ==== C: передняя часть конвейера ====
            s1_v <= 1'b0;
            if (cf_on) begin
                if (f_go) begin
                s1_v   <= 1'b1;
                s1_sl  <= c_ptr;
                s1_ls  <= fi + 9'd1 == sd_n[c_ptr];
                s1_wi  <= f_db[7:2];
                s1_ln  <= f_db[1:0];
                s1_mv  <= mval(mfmt, mq, f_mb[4:0]);
                s1_cx  <= ksdf ? s_cov :
                          fi == 9'd0 && sd_fa[c_ptr] ? cxa :
                          fi + 9'd1 == sd_n[c_ptr] && sd_fl[c_ptr] ? cxl : 9'd256;
                s1_cy  <= ksdf ? 9'd256 : sd_cy[c_ptr];
                s1_nod <= sd_nod[c_ptr];
                s1_p   <= kgrad ? g_px : {pa, pr, pg, pb};
                s1_ip  <= ipix(mfmt, mq, f_mb[4:0]);
                if (fi + 9'd1 == sd_n[c_ptr]) begin
                    cf_on <= 1'b0;
                    c_ptr <= c_ptr + 2'd1;
                end else begin
                    fi <= fi + 9'd1;
                end
                end
            end else if (sst[c_ptr] == S_RDY) begin
                sst[c_ptr] <= S_COMP;
                cf_on <= 1'b1;
                fi    <= '0;
            end

            // S1 → S2: точка назначения из памяти; точка картинки × общая прозрачность
            s2_v <= s1_v;
            if (s1_v) begin : st2
                logic [31:0] dp;
                case (bsh)
                    2'd1:    dp = s1_ln[1] ? {16'd0, dq[31:16]} : {16'd0, dq[15:0]};
                    2'd2:    dp = dq;
                    default: dp = {24'd0, dq[{s1_ln, 3'b000} +: 8]};
                endcase
                s2_sl <= s1_sl; s2_ls <= s1_ls; s2_wi <= s1_wi; s2_ln <= s1_ln;
                s2_dp <= s1_nod ? 32'd0 : dp;
                s2_mv <= s1_mv;
                s2_ox <= s1_cx;
                s2_cy <= s1_cy;
                s2_p  <= kimg ? {d255(16'(s1_ip[31:24] * opac)), d255(16'(s1_ip[23:16] * opac)),
                                 d255(16'(s1_ip[15:8] * opac)),  d255(16'(s1_ip[7:0] * opac))} : s1_p;
            end

            // S2 → S3: назначение в 8 бит на канал, произведения
            s3_v <= s2_v;
            if (s2_v) begin : st3
                logic [7:0] da, dr, dg, db, qa, qr, qg, qb;
                {qa, qr, qg, qb} = s2_p;
                case (dfmt)
                    2'd0: begin                                      // RGB565: непрозрачная
                        da = 8'd255;
                        dr = {s2_dp[15:11], s2_dp[15:13]};
                        dg = {s2_dp[10:5],  s2_dp[10:9]};
                        db = {s2_dp[4:0],   s2_dp[4:2]};
                    end
                    2'd1: begin da = s2_dp[31:24]; dr = s2_dp[23:16]; dg = s2_dp[15:8]; db = s2_dp[7:0]; end
                    default: begin da = s2_dp[7:0]; dr = 8'd0; dg = 8'd0; db = 8'd0; end
                endcase
                s3_sl <= s2_sl; s3_ls <= s2_ls; s3_wi <= s2_wi; s3_ln <= s2_ln;
                s3_mv <= s2_mv;
                s3_cxy <= s2_ox * s2_cy;
                s3_da <= da; s3_dr <= dr; s3_dg <= dg; s3_db <= db;
                s3_p   <= s2_p;
                s3_p1r <= qr * da; s3_p1g <= qg * da; s3_p1b <= qb * da;
                s3_p2r <= dr * qa; s3_p2g <= dg * qa; s3_p2b <= db * qa;
                s3_p3r <= qr * dr; s3_p3g <= qg * dg; s3_p3b <= qb * db;
                s3_q   <= qa * da;
            end

            // S3 → S4: покрытие 0…255, слагаемые режима
            s4_v <= s3_v;
            if (s3_v) begin : st4
                logic [15:0] u, v;
                logic [17:0] a, n;
                logic [24:0] c25;
                logic [7:0]  qa, qr, qg, qb;
                {qa, qr, qg, qb} = s3_p;
                c25 = ({s3_cxy, 8'd0} - {8'd0, s3_cxy} + 25'd32768) >> 16;
                s4_c  <= kind ? s3_mv : c25[7:0];
                s4_sl <= s3_sl; s4_ls <= s3_ls; s4_wi <= s3_wi; s4_ln <= s3_ln;
                s4_da <= s3_da; s4_dr <= s3_dr; s4_dg <= s3_dg; s4_db <= s3_db;
                terms(qr, s3_dr, s3_da, {qr, 1'b0} <= {1'b0, qa}, s3_p1r, s3_p2r, s3_p3r, s3_q, u, v, a, n);
                s4_ur <= u; s4_vr <= v; s4_ar <= a; s4_nr <= n;
                terms(qg, s3_dg, s3_da, {qg, 1'b0} <= {1'b0, qa}, s3_p1g, s3_p2g, s3_p3g, s3_q, u, v, a, n);
                s4_ug <= u; s4_vg <= v; s4_ag <= a; s4_ng <= n;
                terms(qb, s3_db, s3_da, {qb, 1'b0} <= {1'b0, qa}, s3_p1b, s3_p2b, s3_p3b, s3_q, u, v, a, n);
                s4_ub <= u; s4_vb <= v; s4_ab <= a; s4_nb <= n;
                aterms(qa, s3_da, s3_q, u, v);
                s4_ua <= u; s4_va <= v;
            end

            // S4 → S5: сумма канала u + v + a − n.
            // Она всегда в пределах 0 … 4·255² (меньше 2^18) — при любых 8-битных краске (cs, as) и
            // назначении (cd, ad), даже «неправильных», где цвет больше альфы. Почему: u и v сами не
            // меньше нуля (S − p1 = cs·(255 − ad)), а там, где есть вычитаемое n, сумма сводится к
            //   SCREEN      255·cs + 255·cd − cs·cd
            //   LIGHTEN     S + D − min(p1, p2),   DIFFERENCE  S + D − 2·min(p1, p2)
            //   EXCLUSION   S + D − 2·cs·cd
            //   светлая половина OVERLAY / HARD_LIGHT
            //               255·cs + 255·cd + cs·ad + cd·as − 2·cs·cd − as·ad,
            // а это при обычных cs ≤ 255, cd ≤ 255 не меньше нуля (у последней — в своей половине:
            // она по cd и ad линейна, наименьшее значение — в углах, и там оно ≥ 0).
            // Поэтому сумма считается по модулю 2^18 — промежуточное a − n может уйти ниже нуля,
            // но итог точен, и знаковый разряд не нужен.
            s5_v <= s4_v;
            if (s4_v) begin
                s5_sl <= s4_sl; s5_ls <= s4_ls; s5_wi <= s4_wi; s5_ln <= s4_ln; s5_c <= s4_c;
                s5_da <= s4_da; s5_dr <= s4_dr; s5_dg <= s4_dg; s5_db <= s4_db;
                s5_xa <= 18'(s4_ua + s4_va);
                s5_xr <= 18'(s4_ur + s4_vr + s4_ar - s4_nr);
                s5_xg <= 18'(s4_ug + s4_vg + s4_ag - s4_ng);
                s5_xb <= 18'(s4_ub + s4_vb + s4_ab - s4_nb);
            end

            // S5 → S6: B = сумма / 255, в пределах 0…255 (PLUS насыщается здесь)
            s6_v <= s5_v;
            if (s5_v) begin
                s6_sl <= s5_sl; s6_ls <= s5_ls; s6_wi <= s5_wi; s6_ln <= s5_ln; s6_c <= s5_c;
                s6_da <= s5_da; s6_dr <= s5_dr; s6_dg <= s5_dg; s6_db <= s5_db;
                s6_ba <= b255(s5_xa); s6_br <= b255(s5_xr); s6_bg <= b255(s5_xg); s6_bb <= b255(s5_xb);
            end

            // S6 → S7: покрытие — смесь d + c·(B − d) = (d·(255 − c) + c·B) / 255
            s7_v <= s6_v;
            if (s6_v) begin
                s7_sl <= s6_sl; s7_ls <= s6_ls; s7_wi <= s6_wi; s7_ln <= s6_ln;
                s7_we <= s6_c != 8'd0;
                s7_c  <= s6_c; s7_nc <= ~s6_c;
                s7_da <= s6_da; s7_dr <= s6_dr; s7_dg <= s6_dg; s7_db <= s6_db;
                s7_ba <= s6_ba; s7_br <= s6_br; s7_bg <= s6_bg; s7_bb <= s6_bb;
            end
            // S7 → S7s: d·(255 − c) + c·B (в единицах 1/65025)
            s7s_v <= s7_v;
            if (s7_v) begin
                s7s_sl <= s7_sl; s7s_ls <= s7_ls; s7s_wi <= s7_wi; s7s_ln <= s7_ln; s7s_we <= s7_we;
                s7s_la <= s7_da * s7_nc + s7_c * s7_ba;
                s7s_lr <= s7_dr * s7_nc + s7_c * s7_br;
                s7s_lg <= s7_dg * s7_nc + s7_c * s7_bg;
                s7s_lb <= s7_db * s7_nc + s7_c * s7_bb;
            end

            // S7s → S8: итог / 255
            s8_v <= s7s_v;
            if (s7s_v) begin
                s8_sl <= s7s_sl; s8_ls <= s7s_ls; s8_wi <= s7s_wi; s8_ln <= s7s_ln; s8_we <= s7s_we;
                s8_a <= d255(s7s_la); s8_r <= d255(s7s_lr); s8_g <= d255(s7s_lg); s8_b <= d255(s7s_lb);
            end

            // S8 → S9: упаковка в формат назначения, место в слове
            s9_v <= s8_v;
            if (s8_v) begin : st9
                logic [15:0] p16;
                logic [7:0]  q5r, q6g, q5b;
                // 8 бит → 5 и 6 бит с округлением: v · 31 / 255 и v · 63 / 255
                q5r = d255({3'd0, s8_r, 5'd0} - {8'd0, s8_r});
                q6g = d255({2'd0, s8_g, 6'd0} - {8'd0, s8_g});
                q5b = d255({3'd0, s8_b, 5'd0} - {8'd0, s8_b});
                p16 = {q5r[4:0], q6g[5:0], q5b[4:0]};
                s9_sl <= s8_sl; s9_ls <= s8_ls; s9_wi <= s8_wi;
                case (dfmt)
                    2'd0: begin
                        s9_d  <= s8_ln[1] ? {p16, 16'd0} : {16'd0, p16};
                        s9_m  <= s8_we ? (s8_ln[1] ? 4'b1100 : 4'b0011) : 4'd0;
                        s9_le <= s8_ln[1];
                    end
                    2'd1: begin
                        s9_d  <= {s8_a, s8_r, s8_g, s8_b};
                        s9_m  <= s8_we ? 4'b1111 : 4'd0;
                        s9_le <= 1'b1;
                    end
                    default: begin
                        s9_d  <= {24'd0, s8_a} << {s8_ln, 3'b000};
                        s9_m  <= {3'd0, s8_we} << s8_ln;
                        s9_le <= s8_ln == 2'd3;
                    end
                endcase
            end

            // S9: упаковщик — слово в память записи, когда собрано
            if (s9_v) begin
                if (s9_le || s9_ls) begin
                    k_v <= 1'b0;
                end else begin
                    k_v <= 1'b1;
                    k_d <= k_nd;
                    k_m <= k_nm;
                end
                if (s9_ls) sst[s9_sl] <= S_DONE;
            end

            // ==== W: запись (место — одним или двумя запросами по 32 слова) ====
            rp <= (wst == W_X) ? rp_next : w_off[5:0];
            case (wst)
            W_IDLE: if (sst[w_ptr] == S_DONE) wst <= W_REQ;
            W_REQ:  if (w_ack) begin taken <= w_off; wst <= W_X; end
            W_X: if (m_wr_take) begin
                taken <= taken + 7'd1;
                if (taken + 7'd1 == sd_nw[w_ptr]) begin
                    sst[w_ptr] <= S_FREE;
                    w_ptr <= w_ptr + 2'd1;
                    w_off <= '0;
                    wst   <= W_IDLE;
                end else if (taken + 7'd1 == w_off + 7'd32) begin
                    w_off <= w_off + 7'd32;          // вторая половина места
                    wst   <= W_REQ;
                end
            end
            default: wst <= W_IDLE;
            endcase
        end
    end
endmodule
