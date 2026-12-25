// SPDX-License-Identifier: Apache-2.0
//
// Быстрые пути 2D-ускорителя ядра ОС (GPU2D.md, раздел 9): заливка, копирование и выгрузка
// прямоугольника точек в SDRAM — без смешивания, точки пишутся как есть. Разбор команд, таблица
// поверхностей и отсечение — в os_gpu; сюда приходит уже отсечённый прямоугольник в байтах.
//
// БАЙТЫ, А НЕ ТОЧКИ. Точка бывает в 1, 2 или 4 байта (A8 и L8, RGB565 и ARGB4444, ARGB8888), а у
// масок A4 и A1 — по 2 и 8 точек в байте. Быстрым путям формат не важен: строка прямоугольника —
// это просто wb байтов подряд, начиная с байта dxb от начала строки поверхности. В 32-битном слове
// SDRAM четыре байта: байт с меньшим адресом — в младших разрядах [7:0] (как у точек RGB565: точка
// с чётным номером — в [15:0]).
//
// ПАКЕТЫ И МАСКИ. SDRAM читается и пишется пакетами по 8 слов, выровненными на 8 (так устроен
// sdram_burst); запрос — до 64 слов и не через строку SDRAM (256 слов). Строка прямоугольника
// пишется целыми пакетами от слова, выровненного вниз, до слова, выровненного вверх; лишние байты
// не пишутся — у каждого байта слова есть разряд маски (DQM SDRAM). Читать назначение не нужно.
//
// ТРИ БЛОКА РАБОТАЮТ ОДНОВРЕМЕННО (с 17.12.2026; раньше — по очереди, ~0,5 слова за такт):
//   L (подкачка) — строки источника: копирование — запросами чтения мосту, выгрузка — словами из
//                  очереди команд; слова ложатся в кольцо строк;
//   G (сборка)   — слова записи из кольца (или слово заливки) с масками байтов — в буфер записи;
//   W (запись)   — запросы записи мосту, мост забирает слова.
// Пока W пишет кусок k, G собирает кусок k + 1, а L уже читает следующие строки источника.
//
// ЗАПИСЬ ПОТОКОМ. Буфер записи — две половины по 32 слова: G заполняет одну, W отдаёт другую. Кусок
// — не больше 32 слов потому, что мост (sd_bridge) принимает запись, только когда в его FIFO записи
// (64 слова) есть место под все её слова: кусками по 64 каждая запись ждала бы, пока SDRAM запишет
// прошлую целиком, а по 32 — пока мост собирает одну, SDRAM пишет другую. Так заливка идёт почти
// словом за такт: две точки RGB565.
//
// КОЛЬЦО СТРОК — 2048 слов в двух банках памяти: слова с чётным местом — в банке E, с нечётным —
// в банке O. Соседние слова k и k + 1 всегда в разных банках, и оба читаются за один такт: слово
// записи при сдвиге собирается из двух слов источника, сдвинутых на 1–3 байта. Места в кольце
// считаются 13-битными счётчиками (по модулю 8192), место в памяти — младшие 11 разрядов.
//   lp  — сколько мест L уже заняла (запросила или взяла из очереди);
//   rcv — сколько слов уже пришло;
//   fr  — до какого места кольцо G больше не нужно (свободно).
// L занимает места только при lp + n − fr ≤ 2048: слова чтения мост выдаёт без остановки, поэтому
// место под каждое слово должно быть готово, когда запрос подан. G начинает строку, когда она
// пришла целиком, и освобождает места по мере сборки. Строка — до 2048 слов, так что кольцо не
// застревает: пока G собирает строку i, L может читать строку i + 1, а короткие строки — и дальше.
// Про каждую строку L сообщает G в очереди описаний (8 строк): где строка в кольце и с какого байта
// первого слова начинается.
//
// ПЕРЕКРЫТИЕ (копирование внутри одной поверхности). Копирование со сдвигом вниз (i_up) идёт снизу
// вверх, иначе сверху вниз. Мост выполняет запросы одного клиента по порядку приёма, поэтому
// чтение видит запись, принятую раньше него. Строка источника, которую L читает наперёд, никогда не
// совпадает со строкой, которую ещё предстоит записать раньше неё (направление выбрано так), а
// запись строки i подаётся только после того, как вся строка i прочитана (G ждёт её целиком), —
// значит, сдвиг внутри строки тоже безопасен: результат — как у memmove.
//
module os_fast (
    input  wire        clk,
    input  wire        rst_n,
    input  wire        abort,          // такт: прервать операцию

    input  wire        start,          // такт: начать операцию с параметрами ниже
    output wire        busy,

    input  wire [1:0]  i_mode,         // 0 — заливка, 1 — копирование, 2 — выгрузка
    input  wire [20:0] i_drow,         // назначение: начало первой записываемой строки (слово SDRAM;
                                       //   снизу вверх — последней), считает os_gpu
    input  wire [11:0] i_dstride,      //   шаг строки, слов
    input  wire [12:0] i_dxb,          //   байт первого записываемого места от начала строки
    input  wire [13:0] i_wb,           //   байтов записи в строке
    input  wire [11:0] i_rows,         //   строк записи (у выгрузки 0 — только забрать поток)
    input  wire [31:0] i_fill,         // заливка: слово с точкой, повторённой на все 4 байта
    input  wire [20:0] i_srow,         // копирование: начало строки источника для первой записи,
    input  wire [11:0] i_sstride,      //   шаг строки,
    input  wire [12:0] i_sxb,          //   байт первого места в строке источника,
    input  wire        i_up,           //   снизу вверх
    input  wire [10:0] i_rw,           // выгрузка: слов в строке потока,
    input  wire [11:0] i_h,            //   строк в потоке,
    input  wire [11:0] i_r0,           //   номер строки потока, которая пишется в строку i_dy,
    input  wire [12:0] i_uoff,         //   байт строки потока, первый записываемый

    // очередь команд (выгрузка берёт из неё строки точек)
    input  wire        q_valid,
    input  wire [31:0] q_data,
    output wire        q_pop,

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
    localparam logic [1:0] M_FILL = 2'd0, M_COPY = 2'd1, M_UPL = 2'd2;

    // параметры операции
    reg  [1:0]  mode;
    reg  [11:0] dstride, sstride;
    reg  [12:0] dxb, sxb, uoff;
    reg  [13:0] wb;
    reg  [11:0] rows, h, r0;
    reg  [10:0] rw;
    reg  [31:0] fill;
    reg         up;

    // операция целиком: ждать start, подготовка, работа L, G и W
    typedef enum logic [1:0] { T_IDLE, T_SETUP, T_RUN } tst_t;
    tst_t tst;

    // кусок до n слов: не через границу строки SDRAM
    function automatic [6:0] chunk_of(input [20:0] a, input [11:0] left, input [6:0] n);
        logic [8:0]  to_row;
        logic [11:0] c;
        to_row = 9'd256 - {1'b0, a[7:0]};
        c = left < {5'd0, n} ? left : {5'd0, n};
        if ({3'b0, to_row} < c) c = {3'b0, to_row};
        chunk_of = c[6:0];
    endfunction

    // ------------------------------------------------------------------
    // Кольцо строк: банки E и O по 1024 слова
    // ------------------------------------------------------------------
    reg  [31:0] bank_e [0:1023];
    reg  [31:0] bank_o [0:1023];
    reg         bw_v;
    reg  [12:0] bw_i;
    reg  [31:0] bw_d;
    reg  [31:0] qe, qo;
    reg  [12:0] lp, rcv, fr;

    // очередь описаний строк (L → G): {начало в кольце, конец, байт первого места, пишется}
    reg  [12:0] dq_rb [0:7];
    reg  [12:0] dq_re [0:7];
    reg  [12:0] dq_so [0:7];
    reg         dq_wr [0:7];
    reg  [3:0]  dq_w, dq_r;
    wire        dq_have = dq_w != dq_r;
    wire        dq_room = (dq_w - dq_r) != 4'd8;
    wire [12:0] h_rb = dq_rb[dq_r[2:0]];
    wire [12:0] h_re = dq_re[dq_r[2:0]];
    wire [12:0] h_so = dq_so[dq_r[2:0]];
    wire        h_wr = dq_wr[dq_r[2:0]];

    // ------------------------------------------------------------------
    // L — подкачка строк источника
    // ------------------------------------------------------------------
    typedef enum logic [2:0] { L_OFF, L_ROW, L_REQ, L_UPL, L_NEXT } lst_t;
    lst_t       lst;
    reg  [11:0] l_left_rows;             // строк ещё подкачать
    reg  [20:0] l_srow;                  // начало строки источника (слово)
    reg  [11:0] l_uri;                   // выгрузка: номер строки потока
    reg  [20:0] cur_s;                   // адрес следующего запроса чтения
    reg  [11:0] left_s;                  // слов строки ещё запросить (копирование) или взять (выгрузка)

    wire [6:0]  c_s     = chunk_of(cur_s, left_s, 7'd64);
    wire [12:0] l_used  = lp - fr;       // занятых мест (не больше 2048)
    // Место под кусок чтения (кольцо должно вмещать строку целиком — до 2048 слов: копирование
    // внутри строки с перекрытием пишет строку, только прочитав её). Проверка считается тактом раньше
    // в регистр — так короче путь до запроса моста. Верна она, если за прошлый такт кусок не
    // сменился: поэтому в первый такт L_REQ и в такт после подтверждения запроса (ack) запроса нет.
    // Освобождение мест (fr) за этот такт проверку только «запаздывает» — это безопасно.
    reg         r_sp_q, r_st_q;              // (считаются ниже, после r_ack)
    wire        r_space = r_sp_q && r_st_q;
    wire        u_space = l_used != 13'd2048;
    wire        r_want  = lst == L_REQ && r_space;
    assign      q_pop   = lst == L_UPL && q_valid && u_space;

    // ------------------------------------------------------------------
    // G — сборка слов записи
    // ------------------------------------------------------------------
    typedef enum logic [2:0] { G_OFF, G_ROW, G_GEN, G_NEXT, G_END } gst_t;
    gst_t       gst;
    reg  [11:0] g_left_rows;             // строк назначения (у выгрузки — строк потока) осталось
    reg  [20:0] d_row;                   // начало текущей строки назначения (слово)
    reg  [4:0]  doff;                    // байтов от слова начала записи до первого записываемого
    reg  signed [14:0] delta;            // байт источника минус байт назначения (на одном месте)
    reg  [12:0] g_rb, g_re;              // строка источника в кольце
    reg         g_wr;                    // строка пишется (у выгрузки — не всякая строка потока)
    reg  [20:0] cur_d;                   // адрес следующего куска записи
    reg  [11:0] left_d;                  // слов строки ещё собрать
    reg  [5:0]  gi;                      // слово куска
    reg         gh;                      // половина буфера записи, которую заполняет G
    reg  [12:0] g_pos;                   // место в кольце слова k (см. ниже) для текущего слова записи
    reg  signed [15:0] g_p;              // байт строки прямоугольника, который ляжет в байт 0 слова

    wire [6:0]  c_d = chunk_of(cur_d, left_d, 7'd32);

    // Ступень A (такт G_GEN): слово записи j (по порядку от начала записи строки). Его байт b — это
    // байт p = 4j + b − doff строки прямоугольника; байт источника для него — 4j + b + delta от
    // начала строки в кольце, то есть слово j записи — это слова кольца k = j + ⌊delta/4⌋ и k + 1,
    // сдвинутые вправо на (delta mod 4) байта. g_pos (место слова k) и g_p идут счётчиками: +1 и +4
    // на слово. Адреса банков — здесь, комбинационно; слова — к следующему такту.
    wire [12:0]        g_pn  = g_pos + 13'd1;
    // место чётное: k — в банке E, k + 1 — в банке O по тому же адресу;
    // нечётное: k — в банке O, k + 1 — в банке E по следующему адресу
    wire [9:0]         g_ae  = g_pos[0] ? g_pn[10:1] : g_pos[10:1];
    wire [9:0]         g_ao  = g_pos[10:1];
    wire signed [15:0] g_wb  = $signed({2'b00, wb});
    // После куска свободны места до g_pn — с него начинает следующий кусок. Но не раньше начала
    // строки (сдвиг назад: k бывает −1…−8) и не дальше её конца (там уже следующая строка).
    wire [12:0]        g_fr  = $signed(g_pn - g_rb) < 0 ? g_rb :
                               $signed(g_re - g_pn) < 0 ? g_re : g_pn;

    always_ff @(posedge clk) begin
        if (bw_v && !bw_i[0]) bank_e[bw_i[10:1]] <= bw_d;
        if (bw_v &&  bw_i[0]) bank_o[bw_i[10:1]] <= bw_d;
        qe <= bank_e[g_ae];
        qo <= bank_o[g_ao];
    end

    // ступень A → ступень B
    reg         a_v, a_kodd, a_last;
    reg  [1:0]  a_sh;
    reg  [3:0]  a_mask;
    reg  [5:0]  a_i;                     // {половина, слово}

    // ------------------------------------------------------------------
    // Буфер записи: две половины по 32 слова с масками. Половина: свободна → заполняется (G) →
    // готова (последнее слово записано) → свободна, когда мост забрал все слова (W).
    // ------------------------------------------------------------------
    localparam logic [1:0] H_FREE = 2'd0, H_FILL = 2'd1, H_READY = 2'd2;
    reg  [1:0]  hs     [0:1];
    reg  [20:0] h_addr [0:1];
    reg  [5:0]  h_n    [0:1];
    reg  [35:0] wbuf [0:63];
    reg         ww_v;
    reg  [5:0]  ww_i;
    reg  [35:0] ww_d;

    // ------------------------------------------------------------------
    // W — запись. Слово для следующего wr_take готовится заранее: wq всегда равно wbuf[wh, rp],
    // rp сдвигается с каждым wr_take.
    // ------------------------------------------------------------------
    typedef enum logic [1:0] { W_IDLE, W_REQ, W_X } wst_t;
    wst_t       wst;
    reg         wh;                      // половина, которую отдаёт W
    reg  [5:0]  taken;
    reg  [4:0]  rp;
    reg  [35:0] wq;
    wire [4:0]  rp_next = rp + {4'd0, wst == W_X && m_wr_take};
    always_ff @(posedge clk) begin
        if (ww_v) wbuf[ww_i] <= ww_d;
        wq <= wbuf[{wh, rp_next}];
    end
    assign m_wdata = wq[31:0];
    assign m_wmask = wq[35:32];

    // Мост принимает запрос в такте take и отвечает ack тактом позже: кто подал запрос в прошлом
    // такте — того и ack. Запись — первой: её половина ждёт, а чтение наперёд может подождать.
    wire        w_want = wst == W_REQ;
    reg         pres_w;
    wire        w_ack  = m_ack && pres_w;
    wire        r_ack  = m_ack && !pres_w;
    always_ff @(posedge clk) begin
        r_sp_q <= {1'b0, l_used} + {7'd0, c_s} <= 14'd2048;
        r_st_q <= lst == L_REQ && !r_ack;
    end
    assign m_req  = w_want || r_want;
    assign m_we   = w_want;
    assign m_addr = w_want ? h_addr[wh] : cur_s;
    assign m_len  = w_want ? 3'((h_n[wh] - 6'd1) >> 3) : 3'((c_s - 7'd1) >> 3);
    assign busy   = tst != T_IDLE;

    always_ff @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            tst <= T_IDLE;
            mode <= M_FILL; dstride <= '0; sstride <= '0;
            dxb <= '0; sxb <= '0; uoff <= '0; wb <= '0; rows <= '0;
            h <= '0; r0 <= '0; rw <= '0; fill <= '0; up <= 1'b0;
            bw_v <= 1'b0; bw_i <= '0; bw_d <= '0; lp <= '0; rcv <= '0; fr <= '0;
            for (int e = 0; e < 8; e++) begin dq_rb[e] <= '0; dq_re[e] <= '0; dq_so[e] <= '0; dq_wr[e] <= 1'b0; end
            dq_w <= '0; dq_r <= '0;
            lst <= L_OFF; l_left_rows <= '0; l_srow <= '0; l_uri <= '0; cur_s <= '0; left_s <= '0;
            gst <= G_OFF; g_left_rows <= '0; d_row <= '0; doff <= '0; delta <= '0; g_rb <= '0; g_re <= '0;
            g_wr <= 1'b0; cur_d <= '0; left_d <= '0; gi <= '0; gh <= 1'b0; g_pos <= '0; g_p <= '0;
            a_v <= 1'b0; a_kodd <= 1'b0; a_last <= 1'b0; a_sh <= '0; a_mask <= '0; a_i <= '0;
            hs[0] <= H_FREE; hs[1] <= H_FREE; h_addr[0] <= '0; h_addr[1] <= '0; h_n[0] <= '0; h_n[1] <= '0;
            ww_v <= 1'b0; ww_i <= '0; ww_d <= '0;
            wst <= W_IDLE; wh <= 1'b0; taken <= '0; rp <= '0; pres_w <= 1'b0;
        end else if (abort) begin
            tst <= T_IDLE; lst <= L_OFF; gst <= G_OFF; wst <= W_IDLE;
            bw_v <= 1'b0; ww_v <= 1'b0; a_v <= 1'b0; rp <= '0; pres_w <= 1'b0;
            hs[0] <= H_FREE; hs[1] <= H_FREE; dq_w <= '0; dq_r <= '0;
        end else begin
            bw_v   <= 1'b0;
            ww_v   <= 1'b0;
            a_v    <= 1'b0;
            pres_w <= w_want;
            rp     <= (wst == W_X) ? rp_next : 5'd0;

            // ==== операция ====
            case (tst)
            T_IDLE: if (start) begin
                mode <= i_mode; dstride <= i_dstride; dxb <= i_dxb; wb <= i_wb;
                rows <= i_rows; fill <= i_fill; sstride <= i_sstride;
                sxb <= i_sxb; up <= i_up && i_mode == M_COPY; rw <= i_rw; h <= i_h; r0 <= i_r0; uoff <= i_uoff;
                d_row  <= i_drow;
                l_srow <= i_srow;
                tst <= T_SETUP;
            end
            T_SETUP: begin
                lp <= '0; rcv <= '0; fr <= '0; dq_w <= '0; dq_r <= '0;
                l_uri <= '0;
                gh <= 1'b0; wh <= 1'b0;
                if (mode == M_UPL) begin
                    // выгрузка забирает весь поток, даже если писать нечего
                    if (h == '0 || rw == '0) tst <= T_IDLE;
                    else begin
                        tst <= T_RUN;
                        lst <= L_ROW; l_left_rows <= h;
                        gst <= G_ROW; g_left_rows <= h;
                    end
                end else if (rows == '0 || wb == '0) begin
                    tst <= T_IDLE;
                end else begin
                    tst <= T_RUN;
                    if (mode == M_COPY) lst <= L_ROW; else lst <= L_OFF;
                    l_left_rows <= rows;
                    gst <= G_ROW; g_left_rows <= rows;
                end
            end
            T_RUN: if (lst == L_OFF && gst == G_END && wst == W_IDLE &&
                       hs[0] == H_FREE && hs[1] == H_FREE) begin
                gst <= G_OFF;
                tst <= T_IDLE;
            end
            default: tst <= T_IDLE;
            endcase

            // ==== L: подкачка ====
            // слова чтения (копирование) — в кольцо по порядку прихода
            if (m_rd_valid) begin
                bw_v <= 1'b1;
                bw_i <= rcv;
                bw_d <= m_rd_data;
                rcv  <= rcv + 13'd1;
            end
            case (lst)
            L_ROW: if (dq_room) begin : lrow
                logic [22:0] sbb;
                logic [13:0] sspan;
                sbb   = {l_srow, 2'b00} + {10'd0, sxb};
                sspan = ({9'd0, sbb[4:0]} + wb + 14'd3) >> 2;            // слов, задетых строкой
                dq_rb[dq_w[2:0]] <= lp;
                if (mode == M_COPY) begin
                    dq_re[dq_w[2:0]] <= lp + 13'((sspan + 14'd7) & ~14'd7);
                    dq_so[dq_w[2:0]] <= {8'd0, sbb[4:0]};
                    dq_wr[dq_w[2:0]] <= 1'b1;
                    cur_s  <= {sbb[22:5], 3'b000};
                    left_s <= 12'((sspan + 14'd7) & ~14'd7);
                    lst    <= L_REQ;
                end else begin
                    // строка выгрузки пишется, если её номер — в [r0, r0 + rows)
                    dq_re[dq_w[2:0]] <= lp + {2'd0, rw};
                    dq_so[dq_w[2:0]] <= uoff;
                    dq_wr[dq_w[2:0]] <= l_uri >= r0 && l_uri - r0 < rows && wb != '0;
                    left_s <= {1'b0, rw};
                    lst    <= L_UPL;
                end
                dq_w <= dq_w + 4'd1;
            end
            L_REQ: if (r_ack) begin
                cur_s  <= cur_s + {14'd0, c_s};
                left_s <= left_s - {5'd0, c_s};
                lp     <= lp + {6'd0, c_s};
                if (left_s == {5'd0, c_s}) lst <= L_NEXT;
            end
            L_UPL: if (q_pop) begin
                bw_v   <= 1'b1;
                bw_i   <= lp;
                bw_d   <= q_data;
                lp     <= lp + 13'd1;
                rcv    <= lp + 13'd1;
                left_s <= left_s - 12'd1;
                if (left_s == 12'd1) lst <= L_NEXT;
            end
            L_NEXT: begin
                l_left_rows <= l_left_rows - 12'd1;
                l_uri       <= l_uri + 12'd1;
                l_srow      <= up ? l_srow - {9'd0, sstride} : l_srow + {9'd0, sstride};
                if (l_left_rows == 12'd1) lst <= L_OFF; else lst <= L_ROW;
            end
            default: ;
            endcase

            // ==== G: сборка ====
            case (gst)
            G_ROW: begin : grow
                logic [22:0] db;
                logic [13:0] dspan;
                logic signed [14:0] dl;
                logic        ready;
                db    = {d_row, 2'b00} + {10'd0, dxb};
                dspan = ({9'd0, db[4:0]} + wb + 14'd3) >> 2;
                dl    = $signed({2'b00, h_so}) - $signed({10'd0, db[4:0]});
                doff   <= db[4:0];
                cur_d  <= {db[22:5], 3'b000};
                left_d <= 12'((dspan + 14'd7) & ~14'd7);
                gi     <= '0;
                delta  <= dl;
                g_rb   <= h_rb;
                g_re   <= h_re;
                g_pos  <= h_rb + 13'(dl >>> 2);
                g_p    <= -$signed({11'd0, db[4:0]});
                g_wr   <= mode != M_UPL || h_wr;
                // строка источника пришла целиком (у заливки источника нет)
                ready = mode == M_FILL || (dq_have && $signed(rcv - h_re) >= 0);
                if (ready) begin
                    if (mode != M_FILL) dq_r <= dq_r + 4'd1;
                    if (mode == M_UPL && !h_wr) begin
                        fr  <= h_re;                        // строка потока мимо назначения
                        gst <= G_NEXT;
                    end else begin
                        gst <= G_GEN;
                    end
                end
            end
            G_GEN: if (gi != 6'd0 || hs[gh] == H_FREE) begin : gen
                for (int b = 0; b < 4; b++) begin
                    logic signed [15:0] p;
                    p = g_p + 16'(b);
                    a_mask[b] <= p >= 0 && p < g_wb;
                end
                a_kodd <= g_pos[0];
                a_sh   <= delta[1:0];
                g_pos  <= g_pn;
                g_p    <= g_p + 16'sd4;
                a_i    <= {gh, gi[4:0]};
                a_last <= gi + 6'd1 == c_d[5:0];
                a_v    <= 1'b1;
                if (gi == 6'd0) begin
                    hs[gh]     <= H_FILL;
                    h_addr[gh] <= cur_d;
                    h_n[gh]    <= c_d[5:0];
                end
                if (gi + 6'd1 == c_d[5:0]) begin
                    // кусок собран: следующий — в другую половину
                    gi     <= '0;
                    gh     <= ~gh;
                    cur_d  <= cur_d + {14'd0, c_d};
                    left_d <= left_d - {5'd0, c_d};
                    // места кольца до слова, нужного следующему куску, свободны
                    if (mode != M_FILL) fr <= g_fr;
                    if (left_d == {5'd0, c_d}) gst <= G_NEXT;
                end else begin
                    gi <= gi + 6'd1;
                end
            end
            G_NEXT: begin
                if (mode != M_FILL) fr <= g_re;
                g_left_rows <= g_left_rows - 12'd1;
                // строка назначения — дальше (у выгрузки — только если эта строка писалась)
                if (g_wr)
                    d_row <= up ? d_row - {9'd0, dstride} : d_row + {9'd0, dstride};
                if (g_left_rows == 12'd1) gst <= G_END; else gst <= G_ROW;
            end
            default: ;
            endcase

            // ступень B: слово из банков (или заливка) с маской — в буфер записи
            if (a_v) begin : stage_b
                logic [31:0] wk, wk1, d;
                logic [63:0] two;
                wk  = a_kodd ? qo : qe;
                wk1 = a_kodd ? qe : qo;
                two = {wk1, wk} >> {a_sh, 3'b000};       // сдвиг на 0–3 байта
                d   = mode == M_FILL ? fill : two[31:0];
                ww_v <= 1'b1;
                ww_i <= a_i;
                ww_d <= {a_mask, d};
                if (a_last) hs[a_i[5]] <= H_READY;
            end

            // ==== W: запись ====
            case (wst)
            W_IDLE: if (hs[wh] == H_READY) wst <= W_REQ;
            W_REQ:  if (w_ack) begin taken <= '0; wst <= W_X; end
            W_X: if (m_wr_take) begin
                taken <= taken + 6'd1;
                if (taken + 6'd1 == h_n[wh]) begin
                    hs[wh] <= H_FREE;
                    wh     <= ~wh;
                    // следующая половина уже готова — запрос сразу, без такта ожидания
                    if (hs[~wh] == H_READY) wst <= W_REQ; else wst <= W_IDLE;
                end
            end
            default: wst <= W_IDLE;
            endcase
        end
    end
endmodule
