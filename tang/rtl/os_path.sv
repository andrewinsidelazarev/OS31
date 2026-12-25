// SPDX-License-Identifier: Apache-2.0
//
// Контуры точной площадью 2D-ускорителя ядра ОС (GPU2D.md, разделы 7.1 и 9; этап 4): многоугольник,
// кривые Безье (ядро ОС на S31 разбивает их на отрезки), обводка, знак шрифта, SVG — любой контур
// из отрезков, правило заливки nonzero или even-odd. Покрытие точки — доля её ПЛОЩАДИ, закрытая
// контуром, а не выборка 4×4 или 16×16: край любого наклона сглажен одинаково ровно.
//
// ПЛИТКИ. Поверхность делится на плитки 64×16 точек. Ядро ОС (библиотека рисования на S31) режет
// отрезки контура по границам плиток и присылает команду TILE (os_gpu.sv) на каждую плитку: место
// плитки и куски отрезков в ней, в координатах плитки (1/256 точки: x 0…16384, y 0…4096). Плитки
// идут полосами (16 строк точек) слева направо, первая в полосе — с флагом «новая полоса». Всё, что
// левее плитки в её полосе, блок помнит сам («перенос», ниже), поэтому внутренние плитки без кусков
// присылаются пустыми (2 слова), а плитки левее первого и правее последнего куска полосы — никак.
//
// ПЛОЩАДЬ — способ «накопителя ячеек» (FreeType, font-rs). Кусок отрезка проходится по ячейкам
// (точкам плитки), которые он пересекает, и в каждую ячейку прибавляются два числа:
//   cover — на сколько кусок прошёл по y внутри ячейки (dy, со знаком направления отрезка),
//   area  — dy × (fa + fb), где fa, fb — расстояния концов куска от левого края ячейки.
// Затем строка ячеек проходится слева направо с бегущей суммой cover — run, «сколько раз контур
// обошёл точку слева», — и покрытие ячейки
//   c = run + cover − area / 2     (в долях точки; run — сумма cover всех ячеек левее)
// — это всё, что левее, плюс доля самой ячейки правее куска. Для nonzero берётся min(|c|, 1), для
// even-odd — расстояние от c до ближайшего чётного числа. Это ровно площадь, если контур не
// пересекает сам себя внутри одной точки (иначе — то же приближение, что у FreeType и Skia).
// Перенос — run в конце строки плитки: с него начинается та же строка следующей плитки полосы.
//
// ОБХОД КУСКА (каждый такт — одна ячейка). Кусок ориентируется сверху вниз (направление — в знак).
// Где он пересечёт следующую горизонталь сетки (низ ячейки) и следующую вертикаль (правый или
// левый край), блок знает из двух накопителей: x на горизонтали и y на вертикали, с 16 разрядами
// после запятой (в 1/256 точки). Шаг накопителей — наклоны K = dx/dy и M = dy/dx, их считают два
// делителя (по разряду за такт, 31 такт на отрезок, пока обходится прошлый). Начальное значение —
// K × (расстояние до первой горизонтали) — считается тем же делителем схемой Горнера: на каждый
// новый разряд частного P = 2P + разряд × расстояние, без умножителя. Что ближе — горизонталь или
// вертикаль, — решает сравнение; точка выхода из ячейки — по накопителю, округлённая до 1/256 и
// прижатая внутрь ячейки и куска (поэтому сумма dy по куску всегда равна его высоте точно, а
// ошибка накопителя меняет только долю area одной ячейки). Ошибка накопителей — меньше 1/16 и
// 1/4 от 1/256 точки на всю плитку.
//
// ДВА НАКОПИТЕЛЯ ПЛИТКИ (по 2 блока BSRAM: 1024 ячейки × {cover, area} по 18 бит). Пока в одном
// копятся куски плитки N + 1, второй «сворачивается» в покрытие плитки N и уходит в os_draw, а его
// ячейки тут же обнуляются. Строки, в которые ничего не писалось, не читаются: их покрытие —
// один перенос. Сложение в ячейку — чтение и запись в соседних тактах; две записи подряд в одну
// ячейку не бывают: ступень «слияния» складывает соседние куски одной ячейки (конец отрезка и
// начало следующего) сама.
//
// ЕДИНИЦЫ И ПРЕДЕЛЫ. cover — в 1/256 точки, area — в 1/4096 точки² (dy × (fa + fb) / 32 с
// округлением: ошибка — не больше 1/8192 точки² на кусок). Ячейки и перенос — 18 бит по модулю:
// контур может обходить точку до 31 раза (nonzero; even-odd — сколько угодно). Покрытие — 0…256.
// Входные точки ограничиваются плиткой (x ≤ 16384, y ≤ 4096). Кусок по самой правой границе
// плитки (x = 16384) идёт в правую ячейку, его cover входит в перенос.
//
// ПОРЯДОК ВЫВОДА — как у os_sdf: точки видимой области плитки [xa, xb) × [ya, yb) строками, по
// одной на каждую точку os_draw; FIFO на 16 мест, точка пускается в свёртку, только если для неё
// уже есть место (счётчик cred). Плитка с e_draw = 0 (отсечена целиком) сворачивается без вывода —
// ради переноса и очистки ячеек.
//
module os_path (
    input  wire        clk,
    input  wire        rst_n,
    input  wire        abort,          // такт: прервать всё; затем очистка накопителей (1024 такта)

    // от os_gpu: слова кусков (точка {y [28:16], x [14:0]}: сначала начало, потом конец) и конец плитки
    input  wire        s_we,
    input  wire [31:0] s_wd,
    input  wire        s_end,          // конец плитки; не в одном такте с s_we
    input  wire [6:0]  e_xa,           // видимая часть плитки [xa, xb) × [ya, yb), в точках плитки
    input  wire [6:0]  e_xb,
    input  wire [4:0]  e_ya,
    input  wire [4:0]  e_yb,
    input  wire        e_draw,         // часть видна (os_draw возьмёт ровно её точки)
    input  wire        e_eo,           // правило even-odd (0 — nonzero)
    input  wire        e_new,          // новая полоса: перенос — ноль
    output wire        s_ready,        // есть место под слово или конец плитки
    output wire        idle,           // всё свёрнуто, ячейки чисты

    // покрытие — в os_draw
    output wire        c_valid,
    output wire [8:0]  c_data,
    input  wire        c_pop
);
    // ==================================================================
    // 1. Вход: пары точек и концы плиток — в очередь на 16 мест
    // ==================================================================
    reg         sweep;                       // очистка накопителей (после включения и abort)
    reg  [9:0]  sw_n;

    wire [14:0] in_x = s_wd[14:0]  > 15'd16384 ? 15'd16384 : s_wd[14:0];
    wire [12:0] in_y = s_wd[28:16] > 13'd4096  ? 13'd4096  : s_wd[28:16];
    reg  [27:0] p0;                          // начало куска {y, x}, ждёт конца
    reg         p0_v;

    // место очереди: кусок {0, y1, x1, y0, x0} или конец плитки {1, …, new, eo, draw, yb, ya, xb, xa}
    reg  [56:0] sf [0:15];
    reg  [4:0]  sf_w, sf_r;
    wire [4:0]  sf_n   = sf_w - sf_r;
    wire        sf_emp = sf_n == 5'd0;
    wire [56:0] sf_q   = sf[sf_r[3:0]];
    assign s_ready = !sweep && sf_n <= 5'd14;
    wire        push = (s_we && p0_v) || s_end;
    always_ff @(posedge clk)
        if (push) sf[sf_w[3:0]] <= s_end ? {1'b1, 29'd0, e_new, e_eo, e_draw, e_yb, e_ya, e_xb, e_xa}
                                         : {1'b0, in_y, in_x, p0};

    // ==================================================================
    // 2. Подготовка куска: сверху вниз, первая ячейка, наклоны K, M и начала накопителей
    // ==================================================================
    wire [14:0] q_x0 = sf_q[14:0];
    wire [12:0] q_y0 = sf_q[27:15];
    wire [14:0] q_x1 = sf_q[42:28];
    wire [12:0] q_y1 = sf_q[55:43];
    wire        q_mk = sf_q[56];
    wire        q_sw = q_y0 > q_y1;              // кусок идёт вверх — переставить концы
    wire [14:0] o_x0 = q_sw ? q_x1 : q_x0;
    wire [12:0] o_y0 = q_sw ? q_y1 : q_y0;
    wire [14:0] o_x1 = q_sw ? q_x0 : q_x1;
    wire [12:0] o_y1 = q_sw ? q_y0 : q_y1;
    wire [12:0] o_dy = o_y1 - o_y0;
    wire        o_neg = o_x1 < o_x0;
    wire [14:0] o_adx = o_neg ? o_x0 - o_x1 : o_x1 - o_x0;
    // направление по x: 01 — вправо, 11 — влево, 00 — вертикаль
    wire [1:0]  o_sx = o_adx == '0 ? 2'b00 : o_neg ? 2'b11 : 2'b01;

    typedef enum logic [1:0] {D_IDLE, D_DIV, D_HOLD, D_CLOSE} dst_t;
    dst_t       dst;
    reg  [14:0] pr_x0, pr_x1;
    reg  [12:0] pr_y0, pr_y1, pr_dy;
    reg  [14:0] pr_adx;
    reg  [1:0]  pr_sx;
    reg         pr_dir;
    reg  [8:0]  pr_r, pr_s;                  // до первой горизонтали и вертикали, 1…256
    reg  [6:0]  pr_cx;                       // первая ячейка по x (0…64)
    // делители: остаток, делимое (сдвигается влево, разряд за такт), частное, произведение Горнера
    reg  [14:0] dk_r, dm_r;
    reg  [30:0] kdv, mdv, kq, mq;
    reg  [31:0] pk, pm;
    reg  [4:0]  it;

    wire [15:0] rk  = {dk_r, kdv[30]};
    wire        qk  = rk >= {3'd0, pr_dy};
    wire [15:0] rk2 = qk ? rk - {3'd0, pr_dy} : rk;
    wire [15:0] rm  = {dm_r, mdv[30]};
    wire        qm  = pr_adx != '0 && rm >= {1'b0, pr_adx};
    wire [15:0] rm2 = qm ? rm - {1'b0, pr_adx} : rm;

    // Горнер: P = 2P + q·r; с насыщением на 2^31 (дальше куска накопитель всё равно прижимается)
    function automatic [31:0] hst(input [31:0] p, input q, input [8:0] r);
        logic [32:0] t;
        t   = {p, 1'b0} + (q ? {24'd0, r} : 33'd0);
        hst = (p[31] || p[30] || t[32] || t[31]) ? 32'h8000_0000 : t[31:0];
    endfunction
    // шаг накопителя на целую ячейку: наклон × 256, с насыщением на 2^31
    function automatic [31:0] st8(input [30:0] q);
        st8 = q[30:23] != 8'd0 ? 32'h8000_0000 : {1'b0, q[22:0], 8'd0};
    endfunction

    // ==================================================================
    // 3. Обход ячеек: такт — ячейка
    // ==================================================================
    reg         w_act;
    reg  [14:0] wx, wx1, xlo, xhi;           // текущая точка, конец куска, пределы по x
    reg  [12:0] wy, wy1;
    reg  [6:0]  wcx;                         // ячейка: x 0…64 (64 — правая граница плитки)
    reg  [3:0]  wcy;
    reg  [1:0]  wsx;
    reg         wdir;
    // x на следующей горизонтали в 1/65536 точки, хранится со сдвигом +1/2 точки (+32768): тогда
    // округление до точки — просто старшие биты xacc[30:16], без сложения на пути обхода. Все
    // пределы (xlo, xhi) и начало сдвинуты так же, поэтому сравнения и прижатие дают те же точки
    // (сборка 18.12.2026, этап 8: сложение округления стояло в худшем пути clk_mem).
    reg  [30:0] xacc;
    reg  [28:0] yacc;                        // y на следующей вертикали
    reg  [31:0] kst, mst;                    // шаги накопителей на ячейку

    wire        pos  = wsx == 2'b01;
    wire        neg  = wsx == 2'b11;
    wire [4:0]  wcy1 = {1'b0, wcy} + 5'd1;
    wire [12:0] yn   = {wcy1, 8'd0};                         // следующая горизонталь
    wire        rend = wy1 <= yn;                            // кусок кончается в этой строке
    wire [14:0] xr   = xacc[30:16];                          // = ⌊x + 1/2⌋
    wire [14:0] xrm  = pos ? (xr < wx ? wx : xr) : neg ? (xr > wx ? wx : xr) : wx;
    wire [14:0] bx   = rend ? wx1 : xrm;                     // выход вниз (или конец куска)
    wire [12:0] by   = rend ? wy1 : yn;
    wire [6:0]  wcxn = pos ? wcx + 7'd1 : wcx;
    wire [14:0] xnl  = {wcxn, 8'd0};                         // следующая вертикаль
    wire        xcr  = (pos && bx > xnl) || (neg && bx < xnl);   // вертикаль раньше
    wire [12:0] yr   = 13'(({1'b0, yacc} + 30'd32768) >> 16);
    wire [12:0] yrm  = yr < wy ? wy : yr > by ? by : yr;
    wire [14:0] ex   = xcr ? xnl : bx;                       // выход из ячейки
    wire [12:0] ey   = xcr ? yrm : by;
    wire [5:0]  cxc  = wcx > 7'd63 ? 6'd63 : wcx[5:0];       // ячейка 64 — это край ячейки 63
    wire [14:0] cxb  = {1'b0, cxc, 8'd0};
    wire [8:0]  fa   = 9'(wx - cxb);
    wire [8:0]  fb   = 9'(ex - cxb);
    wire [8:0]  dys  = 9'(ey - wy);
    wire        wdone = ey == wy1;
    wire        acol = xcr || (wsx != 2'b00 && ex == xnl);    // перешли вертикаль
    wire        arow = ey == yn;                             // перешли горизонталь

    // следующие значения накопителей (с прижатием к куску)
    wire signed [33:0] xs  = $signed({3'd0, xacc}) + (pos ? $signed({2'd0, kst}) :
                                                      neg ? -$signed({2'd0, kst}) : 34'sd0);
    wire signed [33:0] xlw = $signed({3'd0, xlo, 16'h8000});        // пределы — тоже +1/2
    wire signed [33:0] xhw = $signed({3'd0, xhi, 16'h8000});
    wire [30:0] xacc_n = xs < xlw ? {xlo, 16'h8000} : xs > xhw ? {xhi, 16'h8000} : xs[30:0];
    wire [32:0] ys     = {4'd0, yacc} + {1'b0, mst};
    wire [28:0] yacc_n = ys > {4'd0, wy1, 16'd0} ? {wy1, 16'd0} : ys[28:0];

    // загрузка куска из подготовки: начала накопителей
    wire        w_load = dst == D_HOLD && !w_act;
    wire signed [33:0] xs0 = $signed({3'd0, pr_x0, 16'h8000}) +
                             (pr_sx == 2'b01 ? $signed({2'd0, pk}) :
                              pr_sx == 2'b11 ? -$signed({2'd0, pk}) : 34'sd0);
    wire [14:0] lo0 = pr_x0 < pr_x1 ? pr_x0 : pr_x1;
    wire [14:0] hi0 = pr_x0 < pr_x1 ? pr_x1 : pr_x0;
    // Начало накопителей прижимается к куску: x — к [lo0, hi0], y — не дальше конца. Вправо
    // xs0 = x0 + pk не бывает левее x0 = lo0, а правее x1 = hi0 выходит ровно тогда, когда
    // pk > adx; влево — наоборот, с тем же условием. Поэтому прижатие — сравнение pk с adx
    // (и pm с dy), которое идёт одновременно со сложением, а не после него: так путь от
    // делителя до накопителя короче на одно сравнение 34 бит (сборка 18.12.2026: этот путь
    // не укладывался в такт clk_mem). Значение — то же, что у прижатия суммы.
    wire        xcl0  = pr_sx[0] && pk > {1'b0, pr_adx, 16'd0};
    wire [30:0] xacc0 = xcl0 ? {pr_x1, 16'h8000} : xs0[30:0];
    wire [32:0] ys0   = {4'd0, pr_y0, 16'd0} + {1'b0, pm};
    wire [28:0] yacc0 = pm > {3'd0, pr_dy, 16'd0} ? {pr_y1, 16'd0} : ys0[28:0];

    // ==================================================================
    // 4. Площадь куска, слияние соседних кусков одной ячейки, сложение в накопитель
    // ==================================================================
    reg         a_v, a_dir;
    reg  [9:0]  a_addr;                      // {строка, ячейка}
    reg  [8:0]  a_dys;
    reg  [9:0]  a_fs;                        // fa + fb, 0…512
    reg         b_v;
    reg  [9:0]  b_addr;
    reg  signed [17:0] b_cov, b_area;
    wire [18:0] a_p  = a_dys * a_fs;                         // dy × (fa + fb), 1/65536 × 2
    wire [13:0] a_ar = 14'((a_p + 19'd16) >> 5);             // в 1/4096 точки², 0…4096

    reg         pv;                          // слияние: ячейка, которая ещё копится
    reg  [9:0]  p_addr;
    reg  signed [17:0] p_cov, p_area;
    reg         r_v;                         // сложение: прочитано тактом раньше, запись сейчас
    reg  [9:0]  r_addr;
    reg  signed [17:0] r_cov, r_area;
    wire        same  = b_v && pv && b_addr == p_addr;
    wire        flush = dst == D_CLOSE && !w_act && !a_v && !b_v && pv;
    wire        iss   = (b_v && pv && !same) || flush;

    // ==================================================================
    // 5. Накопители: две памяти 1024 × {cover [35:18], area [17:0]}
    // ==================================================================
    reg  [35:0] m0 [0:1023];
    reg  [35:0] m1 [0:1023];
    reg  [35:0] q0, q1;
    reg         abuf;                        // в какую копится
    reg         rbuf;                        // какую сворачивать следующей
    reg  [1:0]  rdy;                         // закрыта и ждёт свёртки (свёртке и принадлежит)
    reg  [26:0] inf0, inf1;                  // конец плитки: область и флаги
    reg  [15:0] dm0, dm1;                    // строки, в которые писали
    wire [9:0]  rs_ra;                       // адрес чтения свёртки
    reg         cl_v;                        // очистка ячейки, прочитанной свёрткой тактом раньше
    reg  [9:0]  cl_a;
    wire [35:0] qa     = abuf ? q1 : q0;
    wire [35:0] acc_wd = {qa[35:18] + r_cov, qa[17:0] + r_area};
    wire [9:0]  ra0 = rdy[0] ? rs_ra : p_addr;
    wire [9:0]  ra1 = rdy[1] ? rs_ra : p_addr;
    // обе могут быть закрыты (одна сворачивается, другая ждёт) — очистка только у сворачиваемой
    wire        we0 = sweep || (rdy[0] ? cl_v && !rbuf : r_v && !abuf);
    wire        we1 = sweep || (rdy[1] ? cl_v &&  rbuf : r_v &&  abuf);
    wire [9:0]  wa0 = sweep ? sw_n : rdy[0] ? cl_a : r_addr;
    wire [9:0]  wa1 = sweep ? sw_n : rdy[1] ? cl_a : r_addr;
    wire [35:0] wd0 = sweep || rdy[0] ? 36'd0 : acc_wd;
    wire [35:0] wd1 = sweep || rdy[1] ? 36'd0 : acc_wd;
    always_ff @(posedge clk) begin
        q0 <= m0[ra0];
        if (we0) m0[wa0] <= wd0;
        q1 <= m1[ra1];
        if (we1) m1[wa1] <= wd1;
    end

    // ==================================================================
    // 6. Свёртка: строки плитки слева направо, бегущая сумма, покрытие, перенос
    // ==================================================================
    typedef enum logic [1:0] {R_IDLE, R_ROW, R_RUN, R_END} rst_t;
    rst_t       rst;
    reg  [3:0]  rr;                          // строка
    reg  [6:0]  rx, rlast;                   // ячейка, последняя ячейка строки
    reg         rmode;                       // 1 — строку читать (в неё писали), 0 — только перенос
    reg         rvis;                        // строка видна
    reg  [6:0]  i_xa, i_xb;
    reg  [4:0]  i_ya, i_yb;
    reg         i_draw, i_eo;
    reg  [5:0]  cred;                        // свободные места FIFO с учётом точек в пути
    wire [26:0] inf = rbuf ? inf1 : inf0;
    wire [15:0] dmr = rbuf ? dm1 : dm0;
    wire        cvis = rvis && rx >= i_xa && rx < i_xb;
    wire        r_iss = rst == R_RUN && (!cvis || cred != 6'd0);
    wire        rowvis = i_draw && {1'b0, rr} >= i_ya && {1'b0, rr} < i_yb;
    assign rs_ra = {rr, rx[5:0]};

    // ступень данных: тактом позже чтения
    reg         t_v, t_rd, t_vis, t_first, t_last;
    reg  [3:0]  t_row;
    reg  signed [17:0] run;
    reg  signed [17:0] cmem [0:15];          // перенос по строкам
    reg  [15:0] cval;                        // перенос строки задан (иначе ноль)
    wire [35:0] qr   = rbuf ? q1 : q0;
    wire signed [17:0] base = t_first ? (cval[t_row] ? cmem[t_row] : 18'sd0) : run;
    wire signed [17:0] cvv  = t_rd ? $signed(qr[35:18]) : 18'sd0;
    wire signed [17:0] arv  = t_rd ? $signed(qr[17:0])  : 18'sd0;
    wire signed [17:0] nr   = base + cvv;
    wire signed [21:0] cov  = {nr, 4'd0} - {{4{arv[17]}}, arv};   // 1/4096 точки²

    // покрытие 0…256: nonzero — min(|c|, 1), even-odd — расстояние до чётного
    function automatic [8:0] fcov(input signed [21:0] c, input eo);
        logic [21:0] a;
        logic [12:0] m, t;
        m = c[12:0];
        a = c[21] ? 22'(-c) : c;
        if (eo) t = m > 13'd4096 ? 13'(14'd8192 - {1'b0, m}) : m;
        else    t = a > 22'd4096 ? 13'd4096 : a[12:0];
        fcov = 9'((t + 13'd8) >> 4);
    endfunction

    // FIFO покрытия
    reg  [8:0]  of [0:15];
    reg  [4:0]  of_w, of_r;
    reg         o_v;
    reg  [8:0]  o_c;
    wire        of_emp = of_w == of_r;
    always_ff @(posedge clk) if (o_v) of[of_w[3:0]] <= o_c;
    assign c_valid = !of_emp;
    assign c_data  = of[of_r[3:0]];

    assign idle = !sweep && sf_emp && !p0_v && dst == D_IDLE && !w_act && !a_v && !b_v && !pv &&
                  !r_v && rdy == 2'b00 && rst == R_IDLE && !t_v && !o_v && of_emp;

    // ------------------------------------------------------------------
    // Данные без сброса: подготовка, накопители обхода, ступени площади
    // ------------------------------------------------------------------
    always_ff @(posedge clk) begin
        // подготовка
        if (dst == D_IDLE && !sf_emp && !q_mk) begin
            pr_x0 <= o_x0; pr_y0 <= o_y0; pr_x1 <= o_x1; pr_y1 <= o_y1; pr_dy <= o_dy;
            pr_adx <= o_adx; pr_sx <= o_sx; pr_dir <= q_sw;
            pr_r <= 9'd256 - {1'b0, o_y0[7:0]};
            pr_s <= o_sx == 2'b11 ? (o_x0[7:0] == 8'd0 ? 9'd256 : {1'b0, o_x0[7:0]})
                                  : 9'd256 - {1'b0, o_x0[7:0]};
            pr_cx <= (o_sx == 2'b11 && o_x0[7:0] == 8'd0) ? o_x0[14:8] - 7'd1 : o_x0[14:8];
            dk_r <= '0; dm_r <= '0; kq <= '0; mq <= '0; pk <= '0; pm <= '0;
            kdv <= {o_adx, 16'd0};
            mdv <= {2'd0, o_dy, 16'd0};
            it  <= 5'd30;
        end else if (dst == D_DIV) begin
            dk_r <= rk2[14:0];  kq <= {kq[29:0], qk};  pk <= hst(pk, qk, pr_r);  kdv <= kdv << 1;
            dm_r <= rm2[14:0];  mq <= {mq[29:0], qm};  pm <= hst(pm, qm, pr_s);  mdv <= mdv << 1;
            it  <= it - 5'd1;
        end
        // обход
        if (w_load) begin
            wx <= pr_x0; wy <= pr_y0; wx1 <= pr_x1; wy1 <= pr_y1; xlo <= lo0; xhi <= hi0;
            wcx <= pr_cx; wcy <= pr_y0[11:8]; wsx <= pr_sx; wdir <= pr_dir;
            xacc <= xacc0; yacc <= yacc0; kst <= st8(kq); mst <= st8(mq);
        end else if (w_act) begin
            wx <= ex; wy <= ey;
            if (acol) begin wcx <= pos ? wcx + 7'd1 : wcx - 7'd1; yacc <= yacc_n; end
            if (arow) begin wcy <= wcy + 4'd1; xacc <= xacc_n; end
        end
        // кусок ячейки → площадь
        a_addr <= {wcy, cxc}; a_dir <= wdir; a_dys <= dys; a_fs <= {1'b0, fa} + {1'b0, fb};
        b_addr <= a_addr;
        b_cov  <= a_dir ? -$signed({9'd0, a_dys}) : $signed({9'd0, a_dys});
        b_area <= a_dir ? -$signed({4'd0, a_ar}) : $signed({4'd0, a_ar});
        // слияние и сложение
        if (b_v) begin
            if (same) begin p_cov <= p_cov + b_cov; p_area <= p_area + b_area; end
            else begin p_addr <= b_addr; p_cov <= b_cov; p_area <= b_area; end
        end
        r_addr <= p_addr; r_cov <= p_cov; r_area <= p_area;
        // свёртка: ступень данных
        if (t_v) begin
            run <= nr;
            if (t_last && t_rd) cmem[t_row] <= nr;
        end
        o_c  <= fcov(cov, i_eo);
        cl_a <= rs_ra;
    end

    // ------------------------------------------------------------------
    // Управление
    // ------------------------------------------------------------------
    wire drained = !w_act && !a_v && !b_v && !pv && !r_v;

    always_ff @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            sweep <= 1'b1; sw_n <= '0; p0 <= '0; p0_v <= 1'b0; sf_w <= '0; sf_r <= '0;
            dst <= D_IDLE; w_act <= 1'b0; a_v <= 1'b0; b_v <= 1'b0; pv <= 1'b0; r_v <= 1'b0;
            abuf <= 1'b0; rdy <= 2'b00; inf0 <= '0; inf1 <= '0; dm0 <= '0; dm1 <= '0; cl_v <= 1'b0;
            rst <= R_IDLE; rbuf <= 1'b0; rr <= '0; rx <= '0; rlast <= '0; rmode <= 1'b0; rvis <= 1'b0;
            i_xa <= '0; i_xb <= '0; i_ya <= '0; i_yb <= '0; i_draw <= 1'b0; i_eo <= 1'b0;
            cred <= 6'd16; t_v <= 1'b0; t_rd <= 1'b0; t_vis <= 1'b0; t_first <= 1'b0; t_last <= 1'b0;
            t_row <= '0; cval <= '0; of_w <= '0; of_r <= '0; o_v <= 1'b0;
        end else if (abort) begin
            sweep <= 1'b1; sw_n <= '0; p0_v <= 1'b0; sf_w <= '0; sf_r <= '0;
            dst <= D_IDLE; w_act <= 1'b0; a_v <= 1'b0; b_v <= 1'b0; pv <= 1'b0; r_v <= 1'b0;
            abuf <= 1'b0; rdy <= 2'b00; dm0 <= '0; dm1 <= '0; cl_v <= 1'b0;
            rst <= R_IDLE; rbuf <= 1'b0; cred <= 6'd16; t_v <= 1'b0; cval <= '0;
            of_w <= '0; of_r <= '0; o_v <= 1'b0;
        end else begin
            // ---- очистка ----
            if (sweep) begin
                sw_n <= sw_n + 10'd1;
                if (sw_n == 10'd1023) sweep <= 1'b0;
            end

            // ---- вход ----
            if (s_we) begin
                if (!p0_v) begin p0 <= {in_y, in_x}; p0_v <= 1'b1; end
                else p0_v <= 1'b0;
            end
            if (push) sf_w <= sf_w + 5'd1;

            // ---- подготовка ----
            case (dst)
            D_IDLE: if (!sf_emp && !sweep) begin
                if (q_mk) dst <= D_CLOSE;
                else begin
                    sf_r <= sf_r + 5'd1;
                    if (o_dy != '0) dst <= D_DIV;     // горизонтальный кусок ничего не меняет
                end
            end
            D_DIV:  if (it == 5'd0) dst <= D_HOLD;
            D_HOLD: if (w_load) dst <= D_IDLE;
            D_CLOSE: if (drained && !rdy[!abuf]) begin
                sf_r <= sf_r + 5'd1;
                rdy[abuf] <= 1'b1;
                if (abuf) inf1 <= sf_q[26:0]; else inf0 <= sf_q[26:0];
                abuf <= !abuf;
                dst  <= D_IDLE;
            end
            default: dst <= D_IDLE;
            endcase

            // ---- обход, площадь, слияние, сложение ----
            if (w_load) w_act <= 1'b1;
            else if (w_act && wdone) w_act <= 1'b0;
            a_v <= w_act;
            b_v <= a_v;
            if (b_v) pv <= 1'b1;
            else if (flush) pv <= 1'b0;
            r_v <= iss;
            if (r_v) begin
                if (abuf) dm1[r_addr[9:6]] <= 1'b1;
                else      dm0[r_addr[9:6]] <= 1'b1;
            end

            // ---- свёртка ----
            case (rst)
            R_IDLE: if (rdy[rbuf]) begin
                i_xa <= inf[6:0]; i_xb <= inf[13:7]; i_ya <= inf[18:14]; i_yb <= inf[23:19];
                i_draw <= inf[24]; i_eo <= inf[25];
                if (inf[26]) cval <= '0;
                rr  <= '0;
                rst <= R_ROW;
            end
            R_ROW: begin
                if (dmr[rr]) begin
                    rmode <= 1'b1; rx <= '0; rlast <= 7'd63; rvis <= rowvis; rst <= R_RUN;
                end else if (rowvis && i_xa < i_xb) begin
                    rmode <= 1'b0; rx <= i_xa; rlast <= i_xb - 7'd1; rvis <= 1'b1; rst <= R_RUN;
                end else if (rr == 4'd15) rst <= R_END;
                else rr <= rr + 4'd1;
            end
            R_RUN: if (r_iss) begin
                rx <= rx + 7'd1;
                if (rx == rlast) begin
                    if (rr == 4'd15) rst <= R_END;
                    else begin rr <= rr + 4'd1; rst <= R_ROW; end
                end
            end
            R_END: if (!t_v && !cl_v) begin
                rdy[rbuf] <= 1'b0;
                if (rbuf) dm1 <= '0; else dm0 <= '0;
                rbuf <= !rbuf;
                rst  <= R_IDLE;
            end
            default: rst <= R_IDLE;
            endcase
            t_v     <= r_iss;
            t_rd    <= rmode;
            t_vis   <= cvis;
            t_first <= rx == (rmode ? 7'd0 : i_xa);
            t_last  <= rx == rlast;
            t_row   <= rr;
            cl_v    <= r_iss && rmode;
            if (t_v && t_last && t_rd) cval[t_row] <= 1'b1;
            o_v <= t_v && t_vis;

            // ---- выход ----
            if (o_v) of_w <= of_w + 5'd1;
            if (c_pop && !of_emp) of_r <= of_r + 5'd1;
            cred <= cred - ((r_iss && cvis) ? 6'd1 : 6'd0) + ((c_pop && !of_emp) ? 6'd1 : 6'd0);
        end
    end
endmodule
