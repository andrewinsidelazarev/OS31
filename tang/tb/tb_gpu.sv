`timescale 1ns/1ps
//
// Стенд 2D-ускорителя ядра ОС (os_gpu с os_fast, os_draw, os_sdf, os_path и os_paint), этапы 2–5
// (с картинкой 1 : 1 — IMAGE). Без LINK, PLL и
// вывода — только
// очередь команд, ускоритель и модель моста SDRAM: так быстрые случайные проверки идут секундами.
//
// МОДЕЛЬ МОСТА — по правилам sd_bridge: запрос принимается (take) не всегда сразу, ack — тактом
// позже; слова записи мост забирает (wr_take) подряд со следующего такта, пока собирает запись — не
// принимает ни чтений, ни записей; слова чтения приходят по порядку, через 10–25 тактов, с
// пропусками (так их делит с выводом настоящий мост); чтений в пути — не больше 8. Чтение видит
// память на момент приёма: всё, что принято раньше, уже записано.
//
// ЭТАЛОН — та же сцена, нарисованная стендом своей моделью (ref_*): отсечение, заливка,
// копирование как memmove, выгрузка, покрытие прямоугольника, маски, круглой фигуры (модель
// os_sdf — tb/sdf_model.svh, она же у стенда tb_sdf) и контура (модель os_path и разрезка на
// плитки — tb/path_model.svh, они же у стенда tb_path), краска (сплошная или градиент — модель
// os_paint, tb/paint_model.svh; номер слова таблицы сверяется и с точным; картинка IMAGE — точка
// источника, раскрытая в ARGB8888, × общая прозрачность), 22 режима, смесь с
// покрытием, упаковка в формат — по тем же целочисленным формулам, что в os_draw (они сверены на ПК
// с формулами W3C в вещественных числах). После каждой пачки команд память сверяется с эталоном
// побайтно.
//
// Запуск: sh tang/scripts/run_gpu_sim.sh [+seed=N] [+rounds=N]
//
module tb_gpu;
    localparam real TCLK = 16.461;              // clk_mem 60,75 МГц
    reg clk = 1'b0;
    always #(TCLK / 2.0) clk = ~clk;
    reg rst_n = 1'b0;
    reg abort = 1'b0;

    integer errors = 0;
    task automatic err(input string msg);
        begin
            if (errors < 40) $display("[%0t] ОШИБКА: %0s", $time, msg);
            errors = errors + 1;
        end
    endtask

    // ------------------------------------------------------------------
    // Очередь команд и ускоритель
    // ------------------------------------------------------------------
    reg         push = 1'b0;
    reg  [31:0] push_data = '0;
    wire [9:0]  used;
    wire        q_valid, q_pop, q_ovf;
    wire [31:0] q_data;
    os_cmdq #(.AW(9)) cq (
        .clk(clk), .rst_n(rst_n), .flush(abort), .push(push), .push_data(push_data),
        .overflow(q_ovf), .used(used), .q_valid(q_valid), .q_data(q_data), .q_pop(q_pop)
    );

    wire        m_req, m_we;
    wire [20:0] m_addr;
    wire [2:0]  m_len;
    reg         m_ack = 1'b0, m_wr_take = 1'b0, m_rd_valid = 1'b0;
    wire [31:0] m_wdata;
    wire [3:0]  m_wmask;
    reg  [31:0] m_rd_data = '0;
    wire        flip_set, g_idle, g_err;
    wire [20:0] flip_base;
    wire [11:0] flip_stride;
    wire [31:0] g_mark;
    reg         flip_pend = 1'b0;

    os_gpu dut (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .q_valid(q_valid), .q_data(q_data), .q_pop(q_pop),
        .flip_set(flip_set), .flip_base(flip_base), .flip_stride(flip_stride), .flip_pend(flip_pend),
        .mark(g_mark), .idle(g_idle), .err(g_err),
        // слои вывода (PLANE) здесь не проверяются (стенд tb_os): окно гашения открыто всегда
        .pl_win(1'b1), .pl_we(), .pl_k(), .pl_on(), .pl_fmt(), .pl_opac(), .pl_start(), .pl_sub(),
        .pl_stride(), .pl_dx(), .pl_dy(), .pl_w(), .pl_h(),
        .m_req(m_req), .m_we(m_we), .m_addr(m_addr), .m_len(m_len), .m_ack(m_ack),
        .m_wr_take(m_wr_take), .m_wdata(m_wdata), .m_wmask(m_wmask),
        .m_rd_valid(m_rd_valid), .m_rd_data(m_rd_data)
    );

    // смена кадра: «гашение» через 50 тактов
    always @(posedge clk) begin
        if (flip_set) flip_pend <= 1'b1;
        else if (flip_pend && (brnd() % 50) == 0) flip_pend <= 1'b0;
    end

    // ------------------------------------------------------------------
    // Память и модель моста SDRAM (tb/sdram_bridge_model.svh)
    // ------------------------------------------------------------------
    localparam int MW = 1 << 21;
    logic [31:0] mem  [0:MW-1];                 // память «SDRAM» (её пишет ускоритель)
    bit   [31:0] refm [0:MW-1];                 // эталон

    `include "sdram_bridge_model.svh"

    // Счёт геометрии в os_gpu идёт в два такта: слагаемые шага читаются, пока исполняется прошлый.
    // Поэтому шаг не должен брать регистр, который пишет шаг прямо перед ним, а произведение (BM)
    // готово через шаг после заказа (MUL_*). Программы так составлены; здесь это проверяется на
    // каждом шаге: регистр — по номерам, произведение — по тому, на чей шаг строки оно умножено
    // (адрес строки назначения — на шаг назначения, источника и маски — на свой).
    // сумма канала смешения u + v + a − n (os_draw, S4 → S5) — в пределах 0 … 2^18: на этом стоит
    // её счёт без знакового разряда
    always @(posedge clk) if (rst_n && dut.draw.s4_v) begin : sum_chk
        longint x;
        x = longint'(dut.draw.s4_ur) + dut.draw.s4_vr + dut.draw.s4_ar - longint'(dut.draw.s4_nr);
        if (x < 0 || x >= 2**18) err($sformatf("сумма канала R вне 0…2^18: %0d", x));
        x = longint'(dut.draw.s4_ug) + dut.draw.s4_vg + dut.draw.s4_ag - longint'(dut.draw.s4_ng);
        if (x < 0 || x >= 2**18) err($sformatf("сумма канала G вне 0…2^18: %0d", x));
        x = longint'(dut.draw.s4_ub) + dut.draw.s4_vb + dut.draw.s4_ab - longint'(dut.draw.s4_nb);
        if (x < 0 || x >= 2**18) err($sformatf("сумма канала B вне 0…2^18: %0d", x));
    end
    // кольцо строк os_fast (2048 слов) не переполняется: подкачка ждёт места под кусок
    always @(posedge clk) if (rst_n && dut.fast.l_used > 13'd2048)
        err($sformatf("кольцо строк os_fast переполнено: %0d слов", dut.fast.l_used));
    reg [1:0] chk_ms;
    always @(posedge clk) chk_ms <= dut.mul_s;
    always @(posedge clk) if (rst_n && dut.u_go) begin
        if (!dut.u_last && dut.u_we &&
            ((!dut.n_asel && dut.n_a[3:0] == dut.u_rd) || (dut.n_bsel == 3'd0 && dut.n_rb == dut.u_rd)))
            err($sformatf("программа %0d, шаг %0d: берёт регистр %0d, который пишет прошлый шаг",
                          dut.prog, dut.sq - 5'd1, dut.u_rd));
        if (dut.u_bsel == 3'd4 && (dut.u_oc == 4'd11) != (chk_ms == 2'd1))
            err($sformatf("программа %0d, шаг %0d: не то произведение", dut.prog, dut.sq - 5'd2));
    end

    // ------------------------------------------------------------------
    // Подача команд: слова копятся в cmdbuf, в очередь — по слову за такт, пока есть место
    // ------------------------------------------------------------------
    reg [31:0] cmdbuf [0:262143];
    integer    c_wr = 0, c_rd = 0;
    task automatic put(input [31:0] v);
        begin cmdbuf[c_wr % 262144] = v; c_wr = c_wr + 1; end
    endtask
    always @(posedge clk) begin
        push <= 1'b0;
        if (rst_n && !abort && c_rd < c_wr && used < 10'd500 && !push) begin
            push      <= 1'b1;
            push_data <= cmdbuf[c_rd % 262144];
            c_rd = c_rd + 1;
        end
    end

    // ------------------------------------------------------------------
    // Эталон: поверхности и точки
    // ------------------------------------------------------------------
    integer sb [0:63], ss [0:63], sw [0:63], sh [0:63], sf [0:63];
    integer T = 0, S = 0;                       // назначение и источник
    string  last = "";                          // последняя команда (для отладки)
    integer cx0, cy0, cx1, cy1;                 // отсечение (точки)
    integer f_tab = 0, f_cnt = 0, f_at = 0;      // шрифт
    integer paint_c = 32'hFFFFFFFF, opac = 255, mode = 0;
    integer psa = 255, psr = 255, psg = 255, psb = 255;

    function automatic integer lbits(input integer f);
        case (f)
            0, 2: lbits = 4;
            1:    lbits = 5;
            3, 4: lbits = 3;
            5:    lbits = 2;
            default: lbits = 0;
        endcase
    endfunction
    function automatic integer fbits(input integer f);
        fbits = 1 << lbits(f);
    endfunction

    function automatic [31:0] ref_get(input integer s, input integer x, input integer y);
        longint ba;
        integer b;
        reg [63:0] two;
        begin
            b   = fbits(sf[s]);
            ba  = (longint'(sb[s]) + longint'(y) * ss[s]) * 32 + longint'(x) * b;
            two = {refm[(ba >> 5) + 1], refm[ba >> 5]};
            two = two >> (ba % 32);
            ref_get = b == 32 ? two[31:0] : two[31:0] & ((32'd1 << b) - 1);
        end
    endfunction
    task automatic ref_set(input integer s, input integer x, input integer y, input [31:0] v);
        longint ba;
        integer b, i;
        begin
            b  = fbits(sf[s]);
            ba = (longint'(sb[s]) + longint'(y) * ss[s]) * 32 + longint'(x) * b;
            for (i = 0; i < b; i = i + 1)
                refm[(ba + i) >> 5][(ba + i) % 32] = v[i];
        end
    endtask

    // модель градиента — раньше эталона краски: c_paint снимает gm_on
    `include "paint_model.svh"

    // ------------------------------------------------------------------
    // Эталон: арифметика точки (как в os_draw)
    // ------------------------------------------------------------------
    function automatic integer d255(input integer x);
        integer y;
        begin y = x + 128; d255 = (y + (y >> 8)) >> 8; end
    endfunction
    function automatic integer lim(input integer s);
        lim = s < 0 ? 0 : (s > 65025 ? 65025 : s);
    endfunction
    function automatic integer chan(input integer m, input integer cs, input integer as_,
                                    input integer cd, input integer ad, input integer alpha);
        integer Sx, Dx, P1, P2, P3, Q, fs, fd, u, v, t;
        begin
            Sx = cs * 255; Dx = cd * 255; P1 = cs * ad; P2 = cd * as_; P3 = cs * cd; Q = as_ * ad;
            fs = 0; fd = 0; u = 0; v = 0; t = 0;
            if (m >= 16 && alpha) m = 0;                       // альфа смешения — как SRC_OVER
            case (m)
                0: begin fs = 1; fd = 3; end   1: begin fs = 1; fd = 0; end
                2: begin fs = 0; fd = 1; end   3: begin fs = 3; fd = 1; end
                4: begin fs = 2; fd = 0; end   5: begin fs = 0; fd = 2; end
                6: begin fs = 3; fd = 0; end   7: begin fs = 0; fd = 3; end
                8: begin fs = 2; fd = 3; end   9: begin fs = 3; fd = 2; end
                10: begin fs = 3; fd = 3; end  11: begin fs = 0; fd = 0; end
                12: begin fs = 1; fd = 1; end
                default: ;
            endcase
            if (m <= 12) begin
                u = fs == 0 ? 0 : fs == 1 ? Sx : fs == 2 ? P1 : Sx - P1;
                v = fd == 0 ? 0 : fd == 1 ? Dx : fd == 2 ? P2 : Dx - P2;
            end else if (m == 13) begin
                u = P3;
            end else begin
                u = Sx - P1; v = Dx - P2;
                case (m)
                    16: t = P3;
                    17: t = P1 + P2 - P3;
                    18: t = 2 * cd <= ad ? 2 * P3 : 2 * P1 + 2 * P2 - 2 * P3 - Q;
                    19: t = P1 < P2 ? P1 : P2;
                    20: t = P1 < P2 ? P2 : P1;
                    21: t = P1 < P2 ? P2 - P1 : P1 - P2;
                    22: t = P1 + P2 - 2 * P3;
                    default: t = 2 * cs <= as_ ? 2 * P3 : 2 * P1 + 2 * P2 - 2 * P3 - Q;
                endcase
            end
            chan = d255(lim(u + v + t));
        end
    endfunction
    // точка назначения (формат f) после смеси с краской при покрытии c
    function automatic [31:0] blend_px(input integer f, input [31:0] dp, input integer c);
        integer da, dr, dg, db, ba, br, bg, bb, ra, rr, rg, rb;
        begin
            case (f)
                0: begin da = 255; dr = {dp[15:11], dp[15:13]}; dg = {dp[10:5], dp[10:9]}; db = {dp[4:0], dp[4:2]}; end
                1: begin da = dp[31:24]; dr = dp[23:16]; dg = dp[15:8]; db = dp[7:0]; end
                default: begin da = dp[7:0]; dr = 0; dg = 0; db = 0; end
            endcase
            ba = chan(mode, psa, psa, da, da, 1);
            br = chan(mode, psr, psa, dr, da, 0);
            bg = chan(mode, psg, psa, dg, da, 0);
            bb = chan(mode, psb, psa, db, da, 0);
            ra = d255(da * 255 + c * (ba - da));
            rr = d255(dr * 255 + c * (br - dr));
            rg = d255(dg * 255 + c * (bg - dg));
            rb = d255(db * 255 + c * (bb - db));
            case (f)
                0: blend_px = {16'd0, 5'(d255(rr * 31)), 6'(d255(rg * 63)), 5'(d255(rb * 31))};
                1: blend_px = {8'(ra), 8'(rr), 8'(rg), 8'(rb)};
                default: blend_px = {24'd0, 8'(ra)};
            endcase
        end
    endfunction

    // ------------------------------------------------------------------
    // Команды стенда: слова в очередь и то же действие в эталоне
    // ------------------------------------------------------------------
    function automatic integer imax(input integer a, input integer b); imax = a > b ? a : b; endfunction
    function automatic integer imin(input integer a, input integer b); imin = a < b ? a : b; endfunction
    // точки на байт у A4 и A1 (отсечение быстрых путей — внутрь до границы байта)
    function automatic integer ppb(input integer f); ppb = f == 5 ? 2 : (f == 6 ? 8 : 1); endfunction
    function automatic integer fdiv(input integer a, input integer b);   // вниз
        fdiv = a >= 0 ? a / b : -((-a + b - 1) / b);
    endfunction

    task automatic c_surface(input integer n, input integer base, input integer stride,
                             input integer f, input integer w, input integer h);
        begin
            put(32'h0300_0000 | n); put(base); put((f << 16) | stride); put((h << 16) | w);
            sb[n] = base; ss[n] = stride; sf[n] = f; sw[n] = w; sh[n] = h;
        end
    endtask
    task automatic c_target(input integer n);
        begin put(32'h0100_0000 | n); T = n; cx0 = 0; cy0 = 0; cx1 = sw[n]; cy1 = sh[n]; end
    endtask
    task automatic c_source(input integer n);
        begin put(32'h0200_0000 | n); S = n; end
    endtask
    task automatic c_clip(input integer x0, input integer y0, input integer x1, input integer y1);
        begin
            put(32'h0400_0000); put({y0[15:0], x0[15:0]}); put({y1[15:0], x1[15:0]});
            cx0 = imin(imax(x0, 0), sw[T]); cy0 = imin(imax(y0, 0), sh[T]);
            cx1 = imin(imax(x1, 0), sw[T]); cy1 = imin(imax(y1, 0), sh[T]);
        end
    endtask
    task automatic c_paint(input [31:0] argb);
        integer a2;
        begin
            put(32'h3000_0000); put(argb); paint_c = argb; gm_on = 0;
            a2 = d255(argb[31:24] * opac);
            psa = a2; psr = d255(argb[23:16] * a2); psg = d255(argb[15:8] * a2); psb = d255(argb[7:0] * a2);
        end
    endtask
    task automatic c_opacity(input integer o);
        reg [31:0] p;
        integer a2;
        begin
            put(32'h3100_0000 | o); opac = o; p = paint_c;
            a2 = d255(p[31:24] * opac);
            psa = a2; psr = d255(p[23:16] * a2); psg = d255(p[15:8] * a2); psb = d255(p[7:0] * a2);
        end
    endtask
    task automatic c_blend(input integer m);
        begin put(32'h3200_0000 | m); mode = m; end
    endtask
    task automatic c_mark(input [31:0] m);
        begin put(32'h2100_0000); put(m); end
    endtask

    // отсечённая область быстрого пути в точках назначения
    task automatic raw_clip(input integer x, input integer y, input integer w, input integer h,
                            input integer src, input integer sx, input integer sy,
                            output integer xa, output integer xb, output integer ya, output integer yb);
        integer p;
        begin
            p  = ppb(sf[T]);
            xa = imax(x, fdiv(cx0 + p - 1, p) * p);
            xb = imin(x + w, fdiv(cx1, p) * p);
            ya = imax(y, cy0);
            yb = imin(y + h, cy1);
            if (src) begin
                xa = imax(xa, x - sx);
                xb = imin(xb, x - sx + fdiv(sw[S], p) * p);
                ya = imax(ya, y - sy);
                yb = imin(yb, y - sy + sh[S]);
            end
        end
    endtask

    task automatic c_fill(input [31:0] v, input integer x, input integer y, input integer w, input integer h);
        integer xa, xb, ya, yb, i, j;
        reg [31:0] pv;
        begin
            put(32'h1000_0000); put(v); put({y[15:0], x[15:0]}); put({h[15:0], w[15:0]});
            last = $sformatf("FILL %08h (%0d,%0d) %0d×%0d в %0d (формат %0d), отсечение (%0d,%0d)-(%0d,%0d)", v, x, y, w, h, T, sf[T], cx0, cy0, cx1, cy1);
            raw_clip(x, y, w, h, 0, 0, 0, xa, xb, ya, yb);
            pv = fbits(sf[T]) == 32 ? v : v & ((32'd1 << fbits(sf[T])) - 1);
            for (j = ya; j < yb; j = j + 1)
                for (i = xa; i < xb; i = i + 1) ref_set(T, i, j, pv);
        end
    endtask
    reg [31:0] tmp_px [0:1048575];
    task automatic c_copy(input integer sx, input integer sy, input integer dx, input integer dy,
                          input integer w, input integer h);
        integer xa, xb, ya, yb, i, j, k;
        begin
            put(32'h1100_0000); put({sy[15:0], sx[15:0]}); put({dy[15:0], dx[15:0]}); put({h[15:0], w[15:0]});
            last = $sformatf("COPY (%0d,%0d) из %0d → (%0d,%0d) в %0d %0d×%0d (форматы %0d/%0d), отсечение (%0d,%0d)-(%0d,%0d)", sx, sy, S, dx, dy, T, w, h, sf[S], sf[T], cx0, cy0, cx1, cy1);
            raw_clip(dx, dy, w, h, 1, sx, sy, xa, xb, ya, yb);
            k = 0;
            for (j = ya; j < yb; j = j + 1)
                for (i = xa; i < xb; i = i + 1) begin tmp_px[k] = ref_get(S, i - dx + sx, j - dy + sy); k = k + 1; end
            k = 0;
            for (j = ya; j < yb; j = j + 1)
                for (i = xa; i < xb; i = i + 1) begin ref_set(T, i, j, tmp_px[k]); k = k + 1; end
        end
    endtask
    // выгрузка: точка (i, j) потока — случайная, слова строки упакованы по формату
    task automatic c_upload(input integer x, input integer y, input integer w, input integer h);
        integer xa, xb, ya, yb, i, j, b, rw, bit_i, k;
        reg [31:0] row [0:2047];
        reg [31:0] v;
        begin
            put(32'h1200_0000); put({y[15:0], x[15:0]}); put({h[15:0], w[15:0]});
            last = $sformatf("UPLOAD (%0d,%0d) %0d×%0d в %0d (формат %0d), отсечение (%0d,%0d)-(%0d,%0d)", x, y, w, h, T, sf[T], cx0, cy0, cx1, cy1);
            raw_clip(x, y, w, h, 0, 0, 0, xa, xb, ya, yb);
            b  = fbits(sf[T]);
            rw = (w * b + 31) / 32;
            for (j = 0; j < h; j = j + 1) begin
                for (k = 0; k < rw; k = k + 1) row[k] = $urandom;
                for (k = 0; k < rw; k = k + 1) put(row[k]);
                if (j + y >= ya && j + y < yb)
                    for (i = xa; i < xb; i = i + 1) begin
                        bit_i = (i - x) * b;
                        v = ({row[bit_i / 32 + 1], row[bit_i / 32]} >> (bit_i % 32));
                        if (b != 32) v = v & ((32'd1 << b) - 1);
                        ref_set(T, i, j + y, v);
                    end
            end
        end
    endtask

    // рисование: покрытие точки
    `include "sdf_model.svh"
    `include "path_model.svh"
    integer k_kind;                             // 0 — прямоугольник, 1 — маска (источник ms), 2 — фигура,
                                                // 3 — плитка контура, 4 — картинка (источник ms)
    integer pc_cov [0:1023];                    // покрытие плитки контура по модели: 16 строк × 64
    integer pc_ox, pc_oy;                       // угол плитки в точках
    integer rx0, rx1, ry0, ry1, ms, mox, moy;
    function automatic integer cov(input integer x, input integer y);
        integer lo, hi, ox, oy, mv;
        begin
            if (k_kind == 0) begin
                lo = imax(x * 256, rx0); hi = imin(x * 256 + 256, rx1); ox = imin(imax(hi - lo, 0), 256);
                lo = imax(y * 256, ry0); hi = imin(y * 256 + 256, ry1); oy = imin(imax(hi - lo, 0), 256);
                cov = (ox * oy * 255 + 32768) >> 16;
            end else if (k_kind == 2) begin
                cov = (sm_cov(x, y) * 65280 + 32768) >> 16;   // покрытие столбца × строки 256, как в os_draw
            end else if (k_kind == 3) begin
                cov = (pc_cov[(y - pc_oy) * 64 + (x - pc_ox)] * 65280 + 32768) >> 16;
            end else if (k_kind == 4) begin
                cov = 255;                                    // картинка: покрытие полное
            end else begin
                mv = ref_get(ms, x - mox, y - moy);
                cov = sf[ms] == 4 ? mv : (sf[ms] == 5 ? mv * 17 : mv * 255);
            end
        end
    endfunction
    // точка картинки (поверхность s, формат 0…3) в ARGB8888 × прозрачность o — как ipix и S2 в os_draw
    function automatic [31:0] img_px(input integer s, input integer x, input integer y, input integer o);
        logic [31:0] p;
        integer a, r, g, b;
        begin
            p = ref_get(s, x, y);
            case (sf[s])
                0: begin a = 255; r = {p[15:11], p[15:13]}; g = {p[10:5], p[10:9]}; b = {p[4:0], p[4:2]}; end
                1: begin a = p[31:24]; r = p[23:16]; g = p[15:8]; b = p[7:0]; end
                2: begin a = p[15:12] * 17; r = p[11:8] * 17; g = p[7:4] * 17; b = p[3:0] * 17; end
                default: begin a = 255; r = p[7:0]; g = p[7:0]; b = p[7:0]; end
            endcase
            img_px = {8'(d255(a * o)), 8'(d255(r * o)), 8'(d255(g * o)), 8'(d255(b * o))};
        end
    endfunction
    integer gm_pts = 0, gm_off1 = 0, gm_off2 = 0;    // точек градиента; номер слова не тот, что точный; дальше 1
    task automatic draw_area(input integer xa, input integer xb, input integer ya, input integer yb);
        integer i, j, c, sa, sr, sg, sb_, gi, gd;
        logic [31:0] gp;
        begin
            sa = psa; sr = psr; sg = psg; sb_ = psb;
            for (j = ya; j < yb; j = j + 1)
                for (i = xa; i < xb; i = i + 1) begin
                    c = cov(i, j);
                    if (k_kind == 4) begin               // картинка: краска — точка источника
                        gp = img_px(ms, i - mox, j - moy, opac);
                        psa = gp[31:24]; psr = gp[23:16]; psg = gp[15:8]; psb = gp[7:0];
                    end else if (gm_on) begin            // градиент: краска своя у каждой точки
                        gp = gm_px(i, j, opac);
                        psa = gp[31:24]; psr = gp[23:16]; psg = gp[15:8]; psb = gp[7:0];
                        // сверка с точным номером — там, где u, v радиального ещё не ограничены (±32)
                        if (gm_inrange(i, j)) begin
                            gi = gm_index(i, j); gd = gm_ideal(i, j);
                            gm_pts = gm_pts + 1;
                            if (gi != gd) begin
                                gm_off1 = gm_off1 + 1;
                                if ((gi - gd + 256) % 256 > 1 && (gd - gi + 256) % 256 > 1) gm_off2 = gm_off2 + 1;
                            end
                        end
                    end
                    if (c != 0) ref_set(T, i, j, blend_px(sf[T], ref_get(T, i, j), c));
                end
            psa = sa; psr = sr; psg = sg; psb = sb_;
        end
    endtask
    // ---- градиенты (этап 5) ----
    // таблица: n слов gm_nt[0…n−1] — в слова i0… (по кругу)
    task automatic c_gtable(input integer i0, input integer n);
        integer k;
        begin
            put(32'h3300_0000 | ((i0 & 255) << 16) | n);
            for (k = 0; k < n; k = k + 1) begin put(gm_nt[k]); gm_tab[(i0 + k) & 255] = gm_nt[k]; end
        end
    endtask
    task automatic c_pgrad(input integer rad, input integer rp, input longint a, input longint b, input longint c,
                           input longint d, input longint e, input longint f);
        begin
            put(32'h3400_0000 | (rp << 1) | rad);
            put(a & 32'h3FFFF); put(b & 32'h3FFFF); put(c);
            if (rad) begin put(d & 32'h3FFFF); put(e & 32'h3FFFF); put(f); end
            gm_on = 1; gm_rad = rad; gm_rep = rp;
            gm_a = a; gm_b = b; gm_c = c; gm_d = rad ? d : 0; gm_e = rad ? e : 0; gm_f = rad ? f : 0;
        end
    endtask
    function automatic longint lim17(input real r);
        longint q;
        begin q = longint'(r); lim17 = q > 131071 ? 131071 : (q < -131071 ? -131071 : q); end
    endfunction
    // случайный градиент около области ширины w и высоты h: линейный под любым углом или
    // радиальный (круг, эллипс, повёрнутый), длина перехода — от 8 точек; иногда — крайние числа
    task automatic c_rnd_grad(input integer w, input integer h);
        real th, ln, x0, y0, rx, ry, cs, sn;
        integer rad, rp;
        begin
            rad = rnd(0, 1); rp = rnd(0, 2);
            if (rnd(0, 7) == 0) begin
                c_pgrad(rad, rp, rnd(-131071, 131071), rnd(-131071, 131071), $signed($urandom),
                        rnd(-131071, 131071), rnd(-131071, 131071), $signed($urandom));
            end else begin
                th = rnd(0, 6283) / 1000.0; cs = $cos(th); sn = $sin(th);
                x0 = rnd(-40, w + 40) + rnd(0, 255) / 256.0; y0 = rnd(-40, h + 40) + rnd(0, 255) / 256.0;
                if (!rad) begin
                    ln = rnd(0, 3) == 0 ? rnd(8, 30) : rnd(8, 2 * (w + h));
                    c_pgrad(0, rp, lim17(1048576.0 * cs / ln), lim17(1048576.0 * sn / ln),
                            longint'(1048576.0 * ((0.5 - x0) * cs + (0.5 - y0) * sn) / ln), 0, 0, 0);
                end else begin
                    rx = rnd(8, w + h); ry = rnd(0, 2) == 0 ? rx : rnd(8, w + h);
                    c_pgrad(1, rp, lim17(1048576.0 * cs / rx), lim17(1048576.0 * sn / rx),
                            longint'(1048576.0 * ((0.5 - x0) * cs + (0.5 - y0) * sn) / rx),
                            lim17(-1048576.0 * sn / ry), lim17(1048576.0 * cs / ry),
                            longint'(1048576.0 * (-(0.5 - x0) * sn + (0.5 - y0) * cs) / ry));
                end
            end
        end
    endtask
    task automatic c_rect(input integer x0, input integer y0, input integer x1, input integer y1);
        begin
            put(32'h4000_0000); put(x0); put(y0); put(x1); put(y1);
            last = $sformatf("RECT %0d,%0d - %0d,%0d (1/256) в %0d (формат %0d), режим %0d, краска %02h%02h%02h%02h, отсечение (%0d,%0d)-(%0d,%0d)", x0, y0, x1, y1, T, sf[T], mode, psa, psr, psg, psb, cx0, cy0, cx1, cy1);
            k_kind = 0; rx0 = x0; rx1 = x1; ry0 = y0; ry1 = y1;
            draw_area(imax(x0 >>> 8, cx0), imin((x1 + 255) >>> 8, cx1), imax(y0 >>> 8, cy0), imin((y1 + 255) >>> 8, cy1));
        end
    endtask
    // SHAPE: фигура — в параметрах модели (sm_*), рамка — в 24.8
    task automatic c_shape(input integer x0, input integer y0, input integer x1, input integer y1);
        begin
            put(32'h4300_0000 | {sm_gauss, sm_reflex, sm_wedge, sm_ring});
            put(x0); put(y0); put(x1); put(y1);
            put(sm_cx); put(sm_cy); put(sm_a); put(sm_b); put(sm_c); put(sm_d);
            put((sm_by << 16) | (sm_bx & 16'hFFFF));
            put((sm_r[1] << 16) | (sm_r[0] & 16'hFFFF));
            put((sm_r[3] << 16) | (sm_r[2] & 16'hFFFF));
            put((sm_tk << 16) | (sm_kw & 16'hFFFF));
            last = $sformatf("SHAPE %0d%0d%0d%0d рамка %0d,%0d - %0d,%0d (1/256), центр %0d,%0d, A…D %0d %0d %0d %0d, b %0d,%0d, r %0d %0d %0d %0d, t %0d, k %0d в %0d (формат %0d), режим %0d, отсечение (%0d,%0d)-(%0d,%0d)",
                             sm_gauss, sm_reflex, sm_wedge, sm_ring, x0, y0, x1, y1, sm_cx, sm_cy, sm_a, sm_b, sm_c, sm_d,
                             sm_bx, sm_by, sm_r[0], sm_r[1], sm_r[2], sm_r[3], sm_tk, sm_kw, T, sf[T], mode, cx0, cy0, cx1, cy1);
            k_kind = 2;
            draw_area(imax(x0 >>> 8, cx0), imin((x1 + 255) >>> 8, cx1), imax(y0 >>> 8, cy0), imin((y1 + 255) >>> 8, cy1));
        end
    endtask
    // случайная фигура около (x, y) точек, до sz точек; рамка — по фигуре, иногда урезана
    task automatic c_rnd_shape(input integer x, input integer y, input integer sz);
        integer x0, y0, x1, y1;
        begin
            sm_cx = x * 256 + rnd(0, 255); sm_cy = y * 256 + rnd(0, 255);
            sm_rnd_shape(sz);
            sm_bbox(x0, y0, x1, y1);
            if (rnd(0, 3) == 0) begin x0 = x0 + rnd(0, 20 * 256); y1 = y1 - rnd(0, 20 * 256); end
            c_shape(x0, y0, x1, y1);
        end
    endtask
    // TILE: плитка (tx, ty) с кусками из pt_pieces этой плитки. Модель считает покрытие всей плитки
    // (перенос и очистка ячеек от видимой части не зависят), эталон рисует видимую часть.
    task automatic c_tile(input integer tx, input integer ty, input bit eo, input bit nw);
        integer n;
        begin
            n = 0;
            foreach (pt_pieces[i]) if (pc_tx(pt_pieces[i]) == tx && pc_ty(pt_pieces[i]) == ty) n = n + 1;
            put(32'h4400_0000 | {8'd0, eo, nw, 10'd0, 12'(n)});
            put({ty[15:0], tx[15:0]});
            foreach (pt_pieces[i]) if (pc_tx(pt_pieces[i]) == tx && pc_ty(pt_pieces[i]) == ty) begin
                put({3'd0, 13'(pc_y0(pt_pieces[i])), 1'b0, 15'(pc_x0(pt_pieces[i]))});
                put({3'd0, 13'(pc_y1(pt_pieces[i])), 1'b0, 15'(pc_x1(pt_pieces[i]))});
                pm_seg(pc_x0(pt_pieces[i]), pc_y0(pt_pieces[i]), pc_x1(pt_pieces[i]), pc_y1(pt_pieces[i]));
            end
            pm_out.delete();
            pm_resolve(0, 64, 0, 16, 1'b1, eo, nw);
            for (int k = 0; k < 1024; k++) pc_cov[k] = pm_out[k];
            pm_out.delete();
            last = $sformatf("TILE %0d,%0d (%0d кусков, %s%s) в %0d (формат %0d), режим %0d, краска %02h%02h%02h%02h, отсечение (%0d,%0d)-(%0d,%0d)",
                             tx, ty, n, eo ? "even-odd" : "nonzero", nw ? ", новая полоса" : "", T, sf[T], mode,
                             psa, psr, psg, psb, cx0, cy0, cx1, cy1);
            k_kind = 3; pc_ox = tx * 64; pc_oy = ty * 16;
            draw_area(imax(tx * 64, cx0), imin(tx * 64 + 64, cx1), imax(ty * 16, cy0), imin(ty * 16 + 16, cy1));
        end
    endtask
    // контур из pt_pieces — плитками полосами, слева направо
    task automatic c_path(input bit eo);
        integer ty0, ty1, tx0, tx1;
        begin
            ty0 = 1 << 30; ty1 = -(1 << 30);
            foreach (pt_pieces[i]) begin
                ty0 = imin(ty0, pc_ty(pt_pieces[i])); ty1 = imax(ty1, pc_ty(pt_pieces[i]));
            end
            for (int ty = ty0; ty <= ty1; ty++) begin
                tx0 = 1 << 30; tx1 = -(1 << 30);
                foreach (pt_pieces[i]) if (pc_ty(pt_pieces[i]) == ty) begin
                    tx0 = imin(tx0, pc_tx(pt_pieces[i])); tx1 = imax(tx1, pc_tx(pt_pieces[i]));
                end
                for (int tx = tx0; tx <= tx1; tx++) c_tile(tx, ty, eo, tx == tx0);
            end
        end
    endtask
    // случайный контур около (x, y) точек, до sz точек от центра: многоугольник (может пересекать
    // себя), звезда или «круг» из 48 отрезков; один-два вместе
    integer pv_x [0:63], pv_y [0:63];
    task automatic c_rnd_path(input integer x, input integer y, input integer sz, input bit eo);
        integer n, kind;
        real a0, a, rx, ry, fk;
        begin
            pt_pieces.delete();
            repeat (rnd(1, 2)) begin
                kind = rnd(0, 2);
                n = kind == 0 ? rnd(3, 10) : kind == 1 ? 2 * rnd(4, 8) : 48;
                rx = rnd(1, sz) * 256.0; ry = rnd(1, sz) * 256.0;
                a0 = rnd(0, 6283) / 1000.0;
                for (int k = 0; k < n; k++) begin
                    if (kind == 0) begin
                        pv_x[k] = x * 256 + rnd(0, 2 * sz * 256) - sz * 256;
                        pv_y[k] = y * 256 + rnd(0, 2 * sz * 256) - sz * 256;
                    end else begin
                        a  = a0 + 6.2831853 * k / n;
                        fk = (kind == 1 && k % 2 == 1) ? 0.45 : 1.0;
                        pv_x[k] = x * 256 + int'(fk * rx * $cos(a));
                        pv_y[k] = y * 256 + int'(fk * ry * $sin(a));
                    end
                end
                for (int k = 0; k < n; k++) pt_cut(pv_x[k], pv_y[k], pv_x[(k + 1) % n], pv_y[(k + 1) % n]);
            end
            c_path(eo);
        end
    endtask
    task automatic c_mask(input integer sx, input integer sy, input integer dx, input integer dy,
                          input integer w, input integer h);
        begin
            put(32'h4100_0000); put({sy[15:0], sx[15:0]}); put({dy[15:0], dx[15:0]}); put({h[15:0], w[15:0]});
            last = $sformatf("MASK (%0d,%0d) из %0d (формат %0d) → (%0d,%0d) в %0d (формат %0d) %0d×%0d, режим %0d, отсечение (%0d,%0d)-(%0d,%0d)", sx, sy, S, sf[S], dx, dy, T, sf[T], w, h, mode, cx0, cy0, cx1, cy1);
            k_kind = 1; ms = S; mox = dx - sx; moy = dy - sy;
            draw_area(imax(imax(dx, cx0), mox), imin(imin(dx + w, cx1), mox + sw[S]),
                      imax(imax(dy, cy0), moy), imin(imin(dy + h, cy1), moy + sh[S]));
        end
    endtask
    // картинка 1 : 1 (IMAGE) из источника S (RGB565, ARGB8888, ARGB4444, L8)
    task automatic c_image(input integer sx, input integer sy, input integer dx, input integer dy,
                           input integer w, input integer h);
        begin
            put(32'h4500_0000); put({sy[15:0], sx[15:0]}); put({dy[15:0], dx[15:0]}); put({h[15:0], w[15:0]});
            last = $sformatf("IMAGE (%0d,%0d) из %0d (формат %0d) → (%0d,%0d) в %0d (формат %0d) %0d×%0d, режим %0d, прозрачность %0d, отсечение (%0d,%0d)-(%0d,%0d)", sx, sy, S, sf[S], dx, dy, T, sf[T], w, h, mode, opac, cx0, cy0, cx1, cy1);
            k_kind = 4; ms = S; mox = dx - sx; moy = dy - sy;
            draw_area(imax(imax(dx, cx0), mox), imin(imin(dx + w, cx1), mox + sw[S]),
                      imax(imax(dy, cy0), moy), imin(imin(dy + h, cy1), moy + sh[S]));
        end
    endtask
    task automatic c_font(input integer atlas, input integer tab, input integer cnt);
        begin put(32'h0500_0000 | atlas); put(tab); put(cnt); f_at = atlas; f_tab = tab; f_cnt = cnt; end
    endtask
    // FONT с разрядом «таблица изменилась» (кэш знаков — заново)
    task automatic c_font_r(input integer atlas, input integer tab, input integer cnt);
        begin put(32'h0500_0000 | atlas); put(tab); put(32'h8000_0000 | cnt); f_at = atlas; f_tab = tab; f_cnt = cnt; end
    endtask
    task automatic c_text(input integer n, input integer px0, input integer py0, input integer seed_idx);
        integer g, idx, px, py, gx, gy, ax, ay, gw, gh, bx, by, adv, pen;
        reg [15:0] ids [0:1023];
        begin
            put(32'h4200_0000 | n); put(px0); put(py0);
            last = $sformatf("TEXT %0d знаков с (%0d,%0d)/256 в %0d (формат %0d), атлас %0d, режим %0d", n, px0, py0, T, sf[T], f_at, mode);
            for (g = 0; g < n; g = g + 1) ids[g] = (seed_idx >= 0) ? 16'((seed_idx + g * 7) % (f_cnt + 3)) : 16'($urandom % (f_cnt + 3));
            for (g = 0; g < n; g = g + 2) put({(g + 1 < n) ? ids[g + 1] : 16'hFFFF, ids[g]});
            pen = px0;
            for (g = 0; g < n; g = g + 1) begin
                idx = ids[g];
                if (idx < f_cnt) begin
                    ax = refm[f_tab + idx * 4][15:0];  ay = refm[f_tab + idx * 4][31:16];
                    gw = refm[f_tab + idx * 4 + 1][15:0]; gh = refm[f_tab + idx * 4 + 1][31:16];
                    bx = $signed(refm[f_tab + idx * 4 + 2][15:0]); by = $signed(refm[f_tab + idx * 4 + 2][31:16]);
                    adv = refm[f_tab + idx * 4 + 3];
                    px = (pen + 128) >>> 8; py = (py0 + 128) >>> 8;
                    gx = px + bx; gy = py - by;
                    k_kind = 1; ms = f_at; mox = gx - ax; moy = gy - ay;
                    draw_area(imax(imax(gx, cx0), mox), imin(imin(gx + gw, cx1), mox + sw[f_at]),
                              imax(imax(gy, cy0), moy), imin(imin(gy + gh, cy1), moy + sh[f_at]));
                    pen = pen + adv;
                end
            end
        end
    endtask

    // ------------------------------------------------------------------
    // Ожидание и сверка
    // ------------------------------------------------------------------
    integer mark_n = 1;
    longint t_cmd0;
    task automatic sync(output longint cycles);
        longint t0;
        integer t;
        begin
            t0 = cyc;
            c_mark(mark_n);
            t = 0;
            while ((g_mark !== mark_n || c_rd < c_wr || q_valid || used != 0 || !bridge_idle()) && t < 2_000_000 && !g_err) begin
                @(posedge clk); t = t + 1;
            end
            if (g_err) err("ускоритель остановился с ошибкой команды");
            else if (g_mark !== mark_n) err($sformatf("MARK %0d не дошла за 2 млн тактов: ускоритель стоит", mark_n));
            if (q_ovf) err("очередь переполнилась");
            // ускоритель встал — дальше сверять нечего
            if (g_mark !== mark_n && !g_err) begin
                $display("  последняя команда: %0s", last);
                $display("ошибок: %0d", errors);
                $finish;
            end
            cycles = cyc - t0;
            mark_n = mark_n + 1;
        end
    endtask
    integer mem_top = 0;
    task automatic compare(input string what);
        integer a, bad;
        begin
            bad = 0;
            for (a = 0; a < mem_top; a = a + 1)
                if (mem[a] !== refm[a]) begin
                    if (bad < 6) err($sformatf("%0s: слово %06h = %08h, ожидалось %08h", what, a, mem[a], refm[a]));
                    bad = bad + 1;
                end
            if (bad != 0) $display("  %0s: несовпавших слов %0d", what, bad);
        end
    endtask

    // ------------------------------------------------------------------
    // Сцена
    // ------------------------------------------------------------------
    integer seed, rounds, r, i, n, op, x, y, w, h, s_, f, base, stride, ok, each;
    longint cyc_op;

    function automatic integer rnd(input integer lo, input integer hi);
        rnd = lo + $urandom % (hi - lo + 1);
    endfunction
    // A4 и A1: x и w быстрых путей — на границе байта
    function automatic integer al(input integer v);
        al = fdiv(v, ppb(sf[T])) * ppb(sf[T]);
    endfunction

    task automatic alloc(input integer n_, input integer f_, input integer w_, input integer h_);
        integer st;
        begin
            st = (w_ * fbits(f_) + 31) / 32 + rnd(0, 3);
            if (st == 0) st = 1;
            mem_top = (mem_top + 7) / 8 * 8;            // таблица знаков — кратно 4 словам
            c_surface(n_, mem_top, st, f_, w_, h_);
            mem_top = mem_top + st * h_ + 8;
        end
    endtask

    // атлас знаков и таблица знаков для шрифта номер k
    integer at_w [0:3];
    task automatic make_font(input integer atlas, input integer tabs, input integer ng);
        integer g, ax, ay, gw, gh;
        begin
            // таблица — поверхность ARGB8888 шириной 4·ng (слова записываются выгрузкой)
            c_target(tabs);
            put(32'h1200_0000); put(32'h0000_0000); put((1 << 16) | (4 * ng));
            for (g = 0; g < ng; g = g + 1) begin
                gw = rnd(1, 20); gh = rnd(1, 24);
                ax = rnd(0, sw[atlas] - 1); ay = rnd(0, sh[atlas] - 1);
                put({ay[15:0], ax[15:0]}); refm[sb[tabs] + g * 4]     = {ay[15:0], ax[15:0]};
                put({gh[15:0], gw[15:0]}); refm[sb[tabs] + g * 4 + 1] = {gh[15:0], gw[15:0]};
                x = rnd(-3, 4); y = rnd(-2, 20);
                put({y[15:0], x[15:0]});   refm[sb[tabs] + g * 4 + 2] = {y[15:0], x[15:0]};
                x = rnd(-512, 18 * 256);
                put(x);                    refm[sb[tabs] + g * 4 + 3] = x;
            end
        end
    endtask

    initial begin
        if (!$value$plusargs("seed=%d", seed)) seed = 1;
        if (!$value$plusargs("rounds=%d", rounds)) rounds = 6;
        each = $test$plusargs("each");
        $display("=== ускоритель ядра ОС, этапы 2–5: seed %0d, пачек %0d", seed, rounds);
        r = $urandom(seed);
        sm_load_tables;
        gm_load_table;
        for (i = 0; i < MW; i = i + 1) begin mem[i] = $urandom; refm[i] = mem[i]; end
        repeat (5) @(posedge clk);
        rst_n = 1'b1;
        repeat (5) @(posedge clk);

        // ---- поверхности ----
        mem_top = 16;
        alloc(0, 0, 300, 120);      // RGB565
        alloc(1, 1, 150, 90);       // ARGB8888
        alloc(2, 4, 200, 70);       // A8
        alloc(3, 5, 96, 60);        // A4
        alloc(4, 6, 160, 40);       // A1
        alloc(5, 0, 130, 70);       // RGB565, второй
        alloc(6, 1, 1280, 6);       // ARGB8888, длинные строки (через строки SDRAM)
        alloc(7, 4, 64, 64);        // A8 — атлас знаков
        alloc(8, 1, 4 * 40, 1);     // таблица знаков (40 знаков по 4 слова)
        alloc(9, 6, 64, 32);        // A1 — второй атлас
        alloc(10, 1, 4 * 12, 1);    // таблица второго шрифта
        alloc(11, 0, 1280, 8);      // RGB565, длинные строки
        // ARGB8888 наибольшей ширины, шаг 2043 слова: строки начинаются не на границе 8 слов, и строка
        // копирования во всю ширину занимает кольцо целиком — 2048 слов
        mem_top = (mem_top + 7) / 8 * 8;
        c_surface(12, mem_top, 2043, 1, 2040, 4);
        mem_top = mem_top + 2043 * 4 + 8;
        alloc(13, 2, 100, 40);      // ARGB4444 — источник картинок
        alloc(14, 3, 120, 30);      // L8 — источник картинок
        $display("  памяти под поверхности: %0d слов", mem_top);
        make_font(7, 8, 40);
        make_font(9, 10, 12);
        c_target(0);
        gm_rnd_table; c_gtable(0, 256);              // таблица градиента — целиком, до первого градиента
        sync(cyc_op);
        compare("таблицы знаков");

        for (r = 0; r < rounds; r = r + 1) begin
            n = rnd(25, 45);
            for (i = 0; i < n; i = i + 1) begin
                op = rnd(0, 20);
                case (op)
                    0: begin                                // назначение и отсечение
                        s_ = rnd(0, 11); if (s_ == 8 || s_ == 10) s_ = 0;
                        c_target(s_);
                        if (rnd(0, 2) == 0)
                            c_clip(rnd(-20, sw[T]), rnd(-20, sh[T]), rnd(-20, sw[T] + 20), rnd(-20, sh[T] + 20));
                    end
                    1: c_fill($urandom, al(rnd(-40, sw[T])), rnd(-20, sh[T]), al(rnd(0, sw[T] + 30)), rnd(0, 50));
                    2, 3: begin                             // копирование: источник с тем же числом бит
                        s_ = rnd(0, 11);
                        if (lbits(sf[s_]) == lbits(sf[T]) && s_ != 8 && s_ != 10) begin
                            c_source(s_);
                            w = al(rnd(0, 120)); h = rnd(0, 50);
                            x = al(rnd(-30, sw[T])); y = rnd(-20, sh[T]);
                            if (s_ == T && rnd(0, 1)) begin  // перекрытие
                                c_copy(x, y, x + al(rnd(-9, 9)), y + rnd(-5, 5), w, h);
                            end else begin
                                c_copy(al(rnd(-20, sw[S])), rnd(-10, sh[S]), x, y, w, h);
                            end
                        end
                    end
                    4: c_upload(al(rnd(-30, sw[T])), rnd(-10, sh[T]), imax(al(rnd(1, 90)), 8), rnd(1, 12));
                    5, 6, 7: if (sf[T] == 0 || sf[T] == 1 || sf[T] == 4) begin   // прямоугольник
                        x = rnd(-3000, sw[T] * 256); y = rnd(-1500, sh[T] * 256);
                        c_rect(x, y, x + rnd(-200, 70 * 256), y + rnd(-200, 30 * 256));
                    end
                    8, 9: if (sf[T] == 0 || sf[T] == 1 || sf[T] == 4) begin      // маска
                        s_ = rnd(2, 4); if (rnd(0, 2) == 0) s_ = rnd(0, 1) ? 7 : 9;
                        if (s_ == T) s_ = 3;                  // источник ≠ назначение (os_gpu.sv)
                        c_source(s_);
                        c_mask(rnd(-10, sw[S]), rnd(-5, sh[S]), rnd(-20, sw[T]), rnd(-10, sh[T]),
                               rnd(0, 100), rnd(0, 40));
                    end
                    10, 11: if (sf[T] == 0 || sf[T] == 1 || sf[T] == 4) begin    // текст
                        if (rnd(0, 1) && T != 7) c_font(7, sb[8], 40); else c_font(9, sb[10], 12);
                        c_text(rnd(1, 14), rnd(-20 * 256, sw[T] * 256), rnd(0, (sh[T] + 20) * 256), -1);
                    end
                    16, 17: if (sf[T] == 0 || sf[T] == 1 || sf[T] == 4)          // круглая фигура
                        c_rnd_shape(rnd(-20, sw[T] + 20), rnd(-20, sh[T] + 20), rnd(0, 3) == 0 ? 80 : 20);
                    12: c_paint($urandom);
                    18: c_rnd_grad(sw[T], sh[T]);           // градиент вместо краски
                    20: if (sf[T] == 0 || sf[T] == 1 || sf[T] == 4) begin    // картинка 1 : 1
                        case (rnd(0, 5)) 0: s_ = 0; 1: s_ = 1; 2: s_ = 5; 3: s_ = 13; 4: s_ = 14; default: s_ = 6; endcase
                        if (s_ == T) s_ = 13;                 // источник ≠ назначение
                        c_source(s_);
                        c_image(rnd(-10, sw[S]), rnd(-5, sh[S]), rnd(-20, sw[T]), rnd(-10, sh[T]),
                                rnd(0, 150), rnd(0, 40));
                    end
                    19: begin                               // таблица градиента — заново, часть
                        gm_rnd_table; c_gtable(rnd(0, 255), rnd(1, 256));
                    end
                    13: c_opacity(rnd(0, 3) == 0 ? 255 : rnd(0, 255));
                    14: begin
                        f = rnd(0, 21); c_blend(f <= 13 ? f : f + 2);
                    end
                    default: begin                          // непрозрачная краска, обычный режим
                        c_paint({8'hFF, 24'($urandom)}); c_blend(rnd(0, 1));
                    end
                endcase
                if (each) begin
                    sync(cyc_op);
                    compare(last);
                    if (errors != 0) begin
                        $display("  команда: %0s", last);
                        $finish;
                    end
                end
            end
            sync(cyc_op);
            compare($sformatf("пачка %0d", r));
            $display("  пачка %0d: %0d команд, %0d тактов, ошибок пока %0d", r, n, cyc_op, errors);
        end

        // ---- все режимы на всех форматах назначения ----
        for (s_ = 0; s_ < 3; s_ = s_ + 1) begin
            for (f = 0; f < 22; f = f + 1) begin
                c_target(s_);
                c_blend(f <= 13 ? f : f + 2);
                c_opacity(rnd(0, 1) ? 255 : rnd(0, 255));
                c_paint(rnd(0, 2) == 0 ? {8'hFF, 24'($urandom)} : $urandom);
                x = rnd(-500, sw[T] * 128); y = rnd(-500, sh[T] * 128);
                c_rect(x, y, x + rnd(256, 60 * 256), y + rnd(256, 25 * 256));
                c_source(rnd(0, 1) && s_ != 2 ? 2 : rnd(3, 4));
                c_mask(rnd(0, 40), rnd(0, 20), rnd(-5, sw[T] - 10), rnd(-5, sh[T] - 10), rnd(10, 60), rnd(5, 30));
                c_font(7, sb[8], 40);
                c_text(rnd(2, 6), rnd(0, sw[T] * 200), rnd(10 * 256, sh[T] * 256), -1);
                if (each) begin
                    sync(cyc_op); compare(last);
                    if (errors != 0) begin $display("  команда: %0s", last); $finish; end
                end
            end
            sync(cyc_op);
            compare($sformatf("режимы, поверхность %0d", s_));
        end
        $display("  режимы: 22 × 3 формата назначения, ошибок пока %0d", errors);

        // ---- кольцо строк копирования ----
        // Строка в 2040 слов занимает почти всё кольцо (2048): подкачка (L) читает следующую строку,
        // как только сборка (G) освобождает места, — без счёта свободных мест она затёрла бы ещё
        // не собранные слова. Затем — запись намного медленнее чтения.
        c_target(12); c_source(12);
        for (i = 0; i < 6; i = i + 1) begin
            w = rnd(1700, 2040); x = rnd(0, 2040 - w); y = rnd(0, 1);
            c_copy(x, y, rnd(0, 2040 - w), y + rnd(0, 2), w, rnd(2, 4));
            c_copy(0, rnd(0, 1), 0, rnd(0, 1), 2040, 3);    // во всю ширину
        end
        c_source(1);
        c_copy(0, 0, 3, 0, 150, 4);
        c_source(6);
        c_copy(0, 0, rnd(0, 700), 0, 1280, 4);
        sync(cyc_op);
        compare("кольцо строк, строки 2040 слов");
        wr_slow = 12;
        for (i = 0; i < 6; i = i + 1) begin
            s_ = (i % 2) ? 6 : 11;
            c_target(s_); c_source(s_);
            w = al(rnd(sw[T] * 3 / 4, sw[T] - 8)); h = rnd(3, sh[T] - 1);
            x = al(rnd(0, 4)); y = rnd(0, 1);
            c_copy(x, y, x + al(rnd(-4, 4)), y + rnd(0, 1), w, h);
            c_source(s_ == 6 ? 1 : 0);                 // из другой поверхности с тем же числом бит
            c_copy(0, rnd(0, 10), al(rnd(0, 8)), 0, al(rnd(8, sw[S])), sh[T]);
        end
        // длинные строки при медленной записи: подкачка обгоняет сборку, и следующая строка ложится
        // на места текущей. Освободи сборка места строки раньше, чем собрала их слова, — подкачка
        // затёрла бы ещё не собранные слова той же строки. Строки поверхности — сначала случайные:
        // после прошлых копирований во всю ширину они почти одинаковы, и затёртое слово совпало бы
        c_target(12); c_source(12);
        wr_slow = 0;
        c_upload(0, 0, 2040, 4);
        wr_slow = 12;
        for (i = 0; i < 3; i = i + 1) begin
            w = rnd(1100, 2040); x = rnd(0, 2040 - w);
            c_copy(x, 0, rnd(0, 2040 - w), rnd(0, 1), w, 3);
        end
        // Выгрузка при медленной записи. Копирование так не проверить: мост, занятый записью, не
        // принимает и чтений, и подкачка стоит вместе со сборкой. А выгрузка берёт слова из очереди
        // команд — подкачка обгоняет сборку, и следующая строка ложится на места текущей (стенд
        // 18.12.2026: без этого порча «места свободны до конца строки» в os_fast не ловилась).
        c_upload(0, 0, 2040, 3);
        sync(cyc_op);
        wr_slow = 0;
        compare("кольцо строк при медленной записи");
        $display("  кольцо строк при медленной записи: ошибок пока %0d", errors);

        // ---- выгрузка с обрезкой сверху: строки потока выше назначения пропускаются ----
        for (i = 0; i < 8; i = i + 1) begin
            s_ = i % 6; if (s_ == 4) s_ = 3;
            c_target(s_);
            if (i % 2) c_clip(0, rnd(1, 6), sw[T], sh[T]);
            c_upload(al(rnd(0, sw[T] / 2)), rnd(-6, 2), imax(al(rnd(8, 60)), 8), rnd(4, 12));
        end
        sync(cyc_op);
        compare("выгрузка с обрезкой сверху");
        $display("  выгрузка с обрезкой сверху: ошибок пока %0d", errors);

        // ---- шрифт, заменённый на месте: та же таблица, новые слова, FONT с разрядом 31 ----
        c_font(9, sb[10], 12); c_target(0); c_paint(32'hFFE0C040); c_blend(0); c_opacity(255);
        c_text(30, 5 * 256, 40 * 256, 0);
        make_font(9, 10, 12);
        c_font_r(9, sb[10], 12); c_target(0);
        c_text(30, 5 * 256, 70 * 256, 0);
        c_font(9, sb[10], 12);                       // та же таблица без разряда: кэш остаётся
        c_text(30, 5 * 256, 100 * 256, 3);
        sync(cyc_op);
        compare("шрифт, заменённый на месте");
        $display("  шрифт, заменённый на месте: ошибок пока %0d", errors);

        // ---- копирование внутри поверхности во все стороны ----
        for (s_ = 0; s_ < 12; s_ = s_ + 1) if (s_ != 8 && s_ != 10) begin
            c_target(s_); c_source(s_);
            for (i = 0; i < 9; i = i + 1) begin
                w = al(rnd(8, sw[T])); h = rnd(1, sh[T]);
                x = al(rnd(0, sw[T] / 3)); y = rnd(0, sh[T] / 3);
                c_copy(x, y, x + al((i % 3 - 1) * rnd(1, 9)), y + (i / 3 - 1) * rnd(1, 5), w, h);
            end
            sync(cyc_op);
            compare($sformatf("копирование внутри поверхности %0d", s_));
        end
        $display("  копирование внутри поверхностей: ошибок пока %0d", errors);

        // ---- узкие случаи счёта геометрии (os_gpu) и покрытия краёв (os_draw) ----
        // RECT уже одной точки и ниже одной строки: оба дробных края — в одном столбце или строке
        // (покрытие = x1 − x0), край ровно на границе точки, край, срезанный отсечением
        for (s_ = 0; s_ < 3; s_ = s_ + 1) begin
            c_target(s_); c_blend(s_ == 1 ? 0 : 16 + s_ * 3); c_opacity(255); c_paint(32'hC0806040);
            for (i = 0; i < 18; i = i + 1) begin
                x = rnd(0, sw[T] - 2); y = rnd(0, sh[T] - 4); f = rnd(0, 254);
                case (i % 3)
                    0: c_rect(x * 256 + f, y * 256 + rnd(0, 255), x * 256 + rnd(f + 1, 256),
                              (y + rnd(1, 3)) * 256 + rnd(0, 255));
                    1: c_rect(x * 256 + rnd(0, 255), y * 256 + f, (x + rnd(1, 3)) * 256 + rnd(0, 255),
                              y * 256 + rnd(f + 1, 256));
                    default: c_rect(x * 256 + f, y * 256 + f, x * 256 + rnd(f + 1, 256), y * 256 + rnd(f + 1, 256));
                endcase
            end
            x = rnd(2, sw[T] - 4);
            c_clip(x, 0, x + 1, sh[T]);                   // отсечение оставило один столбец
            c_rect((x - 1) * 256 + 77, 3 * 256 + 50, (x + 2) * 256 + 90, 9 * 256 + 10);
            c_rect(x * 256 + 30, 12 * 256 + 50, (x + 2) * 256 + 90, 15 * 256 + 10);
            c_rect((x - 1) * 256 + 77, 18 * 256 + 50, x * 256 + 200, 21 * 256 + 10);
            sync(cyc_op);
            compare($sformatf("узкие RECT в %0d", s_));
        end
        // A4 и A1: край отсечения посреди байта — первый записываемый байт берётся с округлением
        // вверх, последний — вниз (точки за краем не пишутся)
        for (s_ = 3; s_ <= 4; s_ = s_ + 1) begin
            c_target(s_); c_source(s_);
            for (i = 0; i < 8; i = i + 1) begin
                c_clip(rnd(0, 21), rnd(0, 5), rnd(sw[T] - 21, sw[T]), sh[T]);
                w = al(rnd(16, sw[T])); x = al(rnd(0, sw[T] - w));
                c_fill(rnd(0, 255), x, rnd(0, 4), w, rnd(1, 6));
                c_copy(0, rnd(0, 10), x, rnd(5, 12), w, rnd(1, 6));
                c_upload(x, rnd(10, 20), w, rnd(1, 4));
            end
            c_target(s_);
            sync(cyc_op);
            compare($sformatf("A%0d: отсечение посреди байта", s_ == 3 ? 4 : 1));
        end
        // координаты дальше ±2^20 точек: счёт ограничивает их, а не обрезает старшие разряды
        c_target(5); c_blend(0); c_opacity(255);
        c_paint(32'hFF102030);
        c_rect(32'h8000_0000, 32'h8000_0000, 32'h7FFF_FF00, 32'h7FFF_FF00);   // весь экран
        c_paint(32'hFF405060);
        c_rect((2**21 + 10) * 256, 0, (2**21 + 40) * 256, 30 * 256);          // далеко справа
        c_rect(-(2**22) * 256, 0, -(2**22 - 50) * 256, 30 * 256);             // далеко слева
        c_rect(0, (2**21 + 3) * 256, 50 * 256, (2**21 + 9) * 256);            // далеко внизу
        sync(cyc_op);
        compare("координаты дальше 2^20 точек");
        $display("  узкие случаи: ошибок пока %0d", errors);

        // ---- круглые фигуры (SHAPE, os_sdf) ----
        // Во всех трёх форматах назначения, разными режимами и прозрачностью; центр вне поверхности и
        // далеко за ней; рамка, урезанная отсечением; точка ровно в центре круга (сумма квадратов 0)
        for (i = 0; i < 60; i = i + 1) begin
            s_ = i % 3 == 0 ? 0 : i % 3 == 1 ? 1 : 2;
            c_target(s_);
            if (i % 4 == 0) c_clip(rnd(0, sw[T] / 2), rnd(0, sh[T] / 2), rnd(sw[T] / 2, sw[T]), rnd(sh[T] / 2, sh[T]));
            c_paint($urandom); c_opacity(rnd(0, 2) == 0 ? rnd(0, 255) : 255);
            f = rnd(0, 21); c_blend(i % 2 ? 0 : f <= 13 ? f : f + 2);
            c_rnd_shape(rnd(-30, sw[T] + 30), rnd(-30, sh[T] + 30), i % 5 == 0 ? 150 : 30);
        end
        c_target(0); c_blend(0); c_opacity(255); c_paint(32'hFFFFFFFF);
        sm_ring = 1; sm_wedge = 0; sm_reflex = 0; sm_gauss = 0; sm_tk = 0; sm_kw = 0;
        sm_a = 65536; sm_b = 0; sm_c = 0; sm_d = 65536;
        sm_cx = 40 * 256 + 128; sm_cy = 40 * 256 + 128;        // центр — в центре точки (40, 40)
        sm_bx = 10 * 16; sm_by = 10 * 16; for (int k = 0; k < 4; k++) sm_r[k] = 10 * 16;
        c_shape(28 * 256, 28 * 256, 53 * 256, 53 * 256);
        sm_cx = -3000 * 256; sm_cy = 60 * 256;                 // центр далеко левее поверхности
        sm_bx = 3050 * 16; sm_by = 3050 * 16; for (int k = 0; k < 4; k++) sm_r[k] = 3050 * 16;
        c_shape(0, 0, 100 * 256, 120 * 256);
        sm_ring = 0; sm_bx = 4000 * 16; sm_by = 20 * 16;        // полоса шире поверхности, углы 2000
        for (int k = 0; k < 4; k++) sm_r[k] = 2000 * 16;
        sm_cx = 150 * 256; sm_cy = 60 * 256; sm_kw = 65536 / 40; sm_gauss = 1;
        c_shape(-100 * 256, 0, 400 * 256, 120 * 256);
        sync(cyc_op);
        compare("круглые фигуры");
        $display("  круглые фигуры: ошибок пока %0d", errors);

        // ---- контуры (TILE, os_path) ----
        // Во всех трёх форматах назначения, разными режимами и прозрачностью, nonzero и even-odd;
        // контуры заходят за края поверхности (плитки с отрицательными номерами, невидимые плитки
        // полосы), отсечение урезает плитки; между контурами — смена краски и режима (они ждут,
        // пока os_draw запишет плитки прошлого контура)
        pm_reset();
        for (i = 0; i < 40; i = i + 1) begin
            s_ = i % 3 == 0 ? 0 : i % 3 == 1 ? 1 : 2;
            c_target(s_);
            if (i % 4 == 0) c_clip(rnd(0, sw[T] / 2), rnd(0, sh[T] / 2), rnd(sw[T] / 2, sw[T]), rnd(sh[T] / 2, sh[T]));
            c_paint($urandom); c_opacity(rnd(0, 2) == 0 ? rnd(0, 255) : 255);
            f = rnd(0, 21); c_blend(i % 2 ? 0 : f <= 13 ? f : f + 2);
            c_rnd_path(rnd(-30, sw[T] + 30), rnd(-30, sh[T] + 30), i % 5 == 0 ? 150 : 40, rnd(0, 2) == 0);
        end
        // контур далеко за пределами ±2^20 точек: плитки отсекаются целиком, ничего не рисуется
        c_target(0); c_blend(0); c_opacity(255); c_paint(32'hFFFFFFFF);
        pt_pieces.delete();
        pt_pieces.push_back(pt_mk(20000, 2, 100, 0, 9000, 4096));
        pt_pieces.push_back(pt_mk(20000, 2, 9000, 4096, 100, 0));
        c_path(1'b0);
        // и сразу за ним — видимый
        c_rnd_path(60, 40, 30, 1'b0);
        // открытый контур — одно ребро (так может прислать ошибочная программа): перенос в конце
        // полосы не ноль. Следующий контур начинается полосой с флагом «новая полоса» — os_gpu
        // передаёт его в os_path, и перенос прошлой полосы не перетекает (18.12.2026: без этой
        // проверки порча флага не ловилась — у замкнутых контуров перенос в конце полосы ноль)
        pt_pieces.delete();
        pt_pieces.push_back(pt_mk(1, 1, 3000, 200, 9000, 3900));
        c_path(1'b0);
        c_rnd_path(60, 40, 30, 1'b0);
        sync(cyc_op);
        compare("контуры");
        $display("  контуры: ошибок пока %0d", errors);

        // ---- градиенты (PAINT_GRAD, os_paint) ----
        // Линейные и радиальные, все три способа «за краем», крайние числа; краской — прямоугольник,
        // маска, текст, круглая фигура и контур; все форматы назначения, режимы, прозрачность.
        // Таблица меняется между операциями (GRADIENT ждёт, пока os_draw всё дорисует).
        gm_pts = 0; gm_off1 = 0; gm_off2 = 0;
        for (i = 0; i < 45; i = i + 1) begin
            s_ = i % 3 == 0 ? 0 : i % 3 == 1 ? 1 : 2;
            c_target(s_);
            if (i % 5 == 0) c_clip(rnd(0, sw[T] / 2), rnd(0, sh[T] / 2), rnd(sw[T] / 2, sw[T]), rnd(sh[T] / 2, sh[T]));
            if (i % 4 == 0) begin gm_rnd_table; c_gtable(rnd(0, 255), rnd(1, 256)); end
            c_opacity(rnd(0, 2) == 0 ? rnd(0, 255) : 255);
            f = rnd(0, 21); c_blend(i % 2 ? 0 : f <= 13 ? f : f + 2);
            c_rnd_grad(sw[T], sh[T]);
            case (rnd(0, 4))
                0: begin
                    x = rnd(-3000, sw[T] * 256); y = rnd(-1500, sh[T] * 256);
                    c_rect(x, y, x + rnd(256, 120 * 256), y + rnd(256, 60 * 256));
                end
                1: begin
                    c_source(i % 3 == 2 ? 3 : 2);
                    c_mask(rnd(0, 40), rnd(0, 20), rnd(-5, sw[T] - 10), rnd(-5, sh[T] - 10), rnd(10, 90), rnd(5, 40));
                end
                2: begin
                    c_font(7, sb[8], 40);
                    c_text(rnd(2, 10), rnd(0, sw[T] * 200), rnd(10 * 256, sh[T] * 256), -1);
                end
                3: c_rnd_shape(rnd(0, sw[T]), rnd(0, sh[T]), rnd(0, 2) == 0 ? 80 : 25);
                default: begin
                    pm_reset();
                    c_rnd_path(rnd(0, sw[T]), rnd(0, sh[T]), rnd(0, 2) == 0 ? 120 : 40, rnd(0, 2) == 0);
                end
            endcase
            if (each) begin
                sync(cyc_op); compare(last);
                if (errors != 0) begin $display("  команда: %0s", last); $finish; end
            end
        end
        sync(cyc_op);
        compare("градиенты");
        $display("  градиенты: ошибок пока %0d; номер слова таблицы против точного: %0d точек, другой — %0d, дальше соседнего — %0d",
                 errors, gm_pts, gm_off1, gm_off2);
        if (gm_off2 != 0) err("номер слова градиента дальше соседнего от точного");
        c_paint(32'hFFFFFFFF);

        // ---- картинки 1 : 1 (IMAGE) ----
        // Все четыре формата источника на все три формата назначения, режимы, прозрачность,
        // отсечение; посреди — градиент как текущая краска: картинка его не трогает, и следующий
        // прямоугольник рисуется градиентом; после картинки — текст, маска (свой формат источника)
        // и контур TILE (у него формат источника не задаётся — остаётся от картинки).
        for (i = 0; i < 48; i = i + 1) begin
            c_target(i % 3 == 0 ? 0 : i % 3 == 1 ? 1 : 2);
            if (i % 4 == 0) c_clip(rnd(0, sw[T] / 2), rnd(0, sh[T] / 2), rnd(sw[T] / 2, sw[T]), rnd(sh[T] / 2, sh[T]));
            c_opacity(rnd(0, 2) == 0 ? rnd(0, 255) : 255);
            f = rnd(0, 21); c_blend(i % 2 ? 0 : f <= 13 ? f : f + 2);
            if (i % 6 == 5) c_rnd_grad(sw[T], sh[T]);
            case ((i / 3) % 4) 0: s_ = 5; 1: s_ = 1; 2: s_ = 13; default: s_ = 14; endcase
            if (s_ == T) s_ = 13;
            c_source(s_);
            c_image(rnd(-10, sw[S] - 5), rnd(-5, sh[S] - 3), rnd(-20, sw[T] - 10), rnd(-10, sh[T] - 5),
                    rnd(1, 160), rnd(1, 45));
            case (rnd(0, 3))
                0: begin
                    x = rnd(-3000, sw[T] * 256); y = rnd(-1500, sh[T] * 256);
                    c_rect(x, y, x + rnd(256, 80 * 256), y + rnd(256, 30 * 256));
                end
                1: begin
                    c_font(7, sb[8], 40);
                    c_text(rnd(2, 8), rnd(0, sw[T] * 200), rnd(10 * 256, sh[T] * 256), -1);
                end
                2: begin
                    c_source(i % 2 ? 3 : 2);
                    c_mask(rnd(0, 40), rnd(0, 20), rnd(-5, sw[T] - 10), rnd(-5, sh[T] - 10), rnd(10, 90), rnd(5, 40));
                end
                default: c_rnd_path(rnd(0, sw[T]), rnd(0, sh[T]), 25, rnd(0, 2) == 0);
            endcase
            if (each) begin
                sync(cyc_op); compare(last);
                if (errors != 0) begin $display("  команда: %0s", last); $finish; end
            end
        end
        c_target(0); c_clip(0, 0, sw[0], sh[0]);
        c_source(6); c_image(0, 0, -7, 3, 1280, 6);  // строка ARGB8888 через строки SDRAM, кусками по 64
        sync(cyc_op);
        compare("картинки 1 : 1");
        $display("  картинки IMAGE: ошибок пока %0d", errors);
        c_paint(32'hFFFFFFFF);

        // ---- ошибка команды и сброс ----
        put(32'h7700_0000);
        repeat (300) @(posedge clk);
        if (!g_err) err("неизвестная команда не дала ошибку");
        @(posedge clk); abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;                                 // поданное после ошибки выброшено
        repeat (5) @(posedge clk);
        if (g_err) err("CTRL не снял ошибку");
        c_target(0); c_blend(0); c_opacity(255); c_paint(32'h80FF8040);
        c_rect(10 * 256 + 77, 5 * 256 + 3, 200 * 256 + 100, 60 * 256 + 200);
        sync(cyc_op);
        compare("после сброса");
        put(32'h4400_1000); put(0);                  // TILE с занятыми разрядами [21:12]
        repeat (300) @(posedge clk);
        if (!g_err) err("TILE с разрядами [21:12] не дал ошибку");
        @(posedge clk); abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;
        repeat (5) @(posedge clk);
        pm_reset();
        put(32'h3400_0006); put(0); put(0); put(0);  // PAINT_GRAD «за краем» = 3
        repeat (300) @(posedge clk);
        if (!g_err) err("PAINT_GRAD со способом 3 не дал ошибку");
        @(posedge clk); abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;
        repeat (5) @(posedge clk);
        put(32'h3300_0000);                          // GRADIENT без слов
        repeat (300) @(posedge clk);
        if (!g_err) err("GRADIENT с n = 0 не дал ошибку");
        @(posedge clk); abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;
        repeat (5) @(posedge clk);
        put(32'h3300_0101);                          // GRADIENT с n = 257
        repeat (300) @(posedge clk);
        if (!g_err) err("GRADIENT с n = 257 не дал ошибку");
        @(posedge clk); abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;
        repeat (5) @(posedge clk);
        c_target(0); c_source(2);                    // IMAGE из маски A8 — неподходящий формат
        put(32'h4500_0000); put(0); put(0); put({16'd4, 16'd4});
        repeat (300) @(posedge clk);
        if (!g_err) err("IMAGE из A8 не дал ошибку");
        @(posedge clk); abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;
        repeat (5) @(posedge clk);

        // ---- сброс посреди операции: чтения в пути должны пройти мимо ----
        c_target(11); c_paint(32'h40102030); c_blend(17);
        put(32'h4000_0000); put(0); put(0); put(1280 * 256); put(8 * 256);
        repeat (700) @(posedge clk);
        abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;
        repeat (200) @(posedge clk);
        while (!bridge_idle()) @(posedge clk);                  // записи, принятые до сброса, — в память
        for (i = 0; i < mem_top; i = i + 1) refm[i] = mem[i];   // область прерванной операции — какая есть
        c_target(5); c_paint(32'hC0204080); c_blend(0);
        c_rect(-500, -300, 100 * 256 + 128, 50 * 256 + 128);
        sync(cyc_op);
        compare("после сброса посреди операции");

        // ---- сброс посреди контура: os_path чистит ячейки, следующий контур — верный ----
        c_target(0); c_paint(32'hC0F08020); c_blend(0);
        c_rnd_path(150, 60, 120, 1'b0);
        repeat (rnd(300, 3000)) @(posedge clk);
        abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;
        repeat (200) @(posedge clk);
        while (!bridge_idle()) @(posedge clk);
        for (i = 0; i < mem_top; i = i + 1) refm[i] = mem[i];
        pm_reset();
        c_target(1); c_paint(32'hFF20F080);
        c_rnd_path(70, 45, 60, 1'b1);
        sync(cyc_op);
        compare("после сброса посреди контура");

        // ---- сброс посреди градиента: os_paint выбрасывает цвета в пути, следующий градиент — верный ----
        c_target(11); c_blend(0); c_opacity(255);
        c_pgrad(1, 1, 3000, 0, -600000000, 0, 9000, -40000);
        put(32'h4000_0000); put(0); put(0); put(1280 * 256); put(8 * 256);
        repeat (rnd(200, 2000)) @(posedge clk);
        abort = 1'b1; @(posedge clk); abort = 1'b0;
        c_rd = c_wr;
        repeat (200) @(posedge clk);
        while (!bridge_idle()) @(posedge clk);
        for (i = 0; i < mem_top; i = i + 1) refm[i] = mem[i];
        c_target(1); c_rnd_grad(sw[T], sh[T]);
        c_rect(-500, -300, 100 * 256 + 128, 50 * 256 + 128);
        sync(cyc_op);
        compare("после сброса посреди градиента");
        c_paint(32'hFFFFFFFF);

        // ---- сброс посреди CLIP: отсечение считается по шагам (os_gpu, «счёт геометрии») и после
        // сброса должно остаться либо прежним, либо новым целиком — заглядываем в регистры счёта ----
        begin : clip_abort
            integer bx1, by1;
            c_target(5); sync(cyc_op);
            bx1 = imin(30, sw[5]); by1 = imin(40, sh[5]);
            for (i = 0; i < 24; i = i + 1) begin
                put(32'h0400_0000); put({16'd1, 16'd2}); put({by1[15:0], bx1[15:0]});
                repeat (i) @(posedge clk);
                abort = 1'b1; @(posedge clk); abort = 1'b0;
                c_rd = c_wr;
                repeat (60) @(posedge clk);
                if (!((dut.rf[11] == 0 && dut.rf[13] == 0 && dut.rf[12] == sw[5] && dut.rf[14] == sh[5]) ||
                      (dut.rf[11] == 2 && dut.rf[13] == 1 && dut.rf[12] == bx1 && dut.rf[14] == by1)))
                    err($sformatf("сброс через %0d тактов после CLIP: отсечение наполовину (%0d,%0d)-(%0d,%0d)",
                                  i, dut.rf[11], dut.rf[13], dut.rf[12], dut.rf[14]));
                c_target(5); sync(cyc_op);
            end
        end
        $display("  сброс посреди CLIP: ошибок пока %0d", errors);

        // ---- скорость: чтение как у настоящего моста при выводе 720p60 ----
        take_gate = 0; jit = 0; scan_per = 34;
        c_target(11); c_opacity(255); c_blend(0);
        c_paint(32'hFF336699); sync(cyc_op);
        c_rect(0, 0, 1280 * 256, 8 * 256); sync(cyc_op);
        $display("  скорость: RECT 1280×8 непрозрачный — %0d тактов, %0.2f точки за такт", cyc_op, 10240.0 / cyc_op);
        c_paint(32'h80336699); sync(cyc_op);
        c_rect(0, 0, 1280 * 256, 8 * 256); sync(cyc_op);
        $display("  скорость: RECT 1280×8 полупрозрачный — %0d тактов, %0.2f точки за такт", cyc_op, 10240.0 / cyc_op);
        c_fill(32'h1234, 0, 0, 1280, 8); sync(cyc_op);
        $display("  скорость: FILL 1280×8 — %0d тактов, %0.2f точки за такт", cyc_op, 10240.0 / cyc_op);
        c_source(11); c_copy(0, 0, 3, 1, 1270, 6); sync(cyc_op);
        $display("  скорость: COPY 1270×6 со сдвигом — %0d тактов, %0.2f точки за такт", cyc_op, 7620.0 / cyc_op);
        c_target(6); c_paint(32'hFF336699);
        c_rect(0, 0, 1280 * 256, 6 * 256); sync(cyc_op);
        $display("  скорость: RECT 1280×6 ARGB8888 непрозрачный — %0d тактов, %0.2f точки за такт", cyc_op, 7680.0 / cyc_op);
        c_fill(32'h80112233, 0, 0, 1280, 6); sync(cyc_op);
        $display("  скорость: FILL 1280×6 ARGB8888 — %0d тактов, %0.2f точки за такт", cyc_op, 7680.0 / cyc_op);
        c_target(0); c_font_r(7, sb[8], 40); c_paint(32'hFFFFFFFF);
        c_text(40, 0, 60 * 256, 0); sync(cyc_op);
        $display("  скорость: TEXT 40 знаков до 20×24, первый раз — %0d тактов, %0d тактов на знак", cyc_op, cyc_op / 40);
        c_text(40, 0, 90 * 256, 0); sync(cyc_op);
        $display("  скорость: TEXT те же 40 знаков ещё раз — %0d тактов, %0d тактов на знак", cyc_op, cyc_op / 40);
        c_target(11); c_paint(32'hC0336699); c_blend(0);
        sm_ring = 0; sm_wedge = 0; sm_reflex = 0; sm_gauss = 0; sm_tk = 0; sm_kw = 0;
        sm_a = 65536; sm_b = 0; sm_c = 0; sm_d = 65536;
        sm_cx = 640 * 256; sm_cy = 4 * 256; sm_bx = 640 * 16; sm_by = 4 * 16;
        for (int k = 0; k < 4; k++) sm_r[k] = 4 * 16;
        c_shape(0, 0, 1280 * 256, 8 * 256); sync(cyc_op);
        $display("  скорость: SHAPE 1280×8 (скруглённый прямоугольник) — %0d тактов, %0.2f точки за такт", cyc_op, 10240.0 / cyc_op);
        c_target(11); c_opacity(255); c_blend(0);
        for (i = 0; i < 256; i = i + 1) gm_nt[i] = {8'hFF, 8'(i), 8'(255 - i), 8'(i / 2)};
        c_gtable(0, 256);
        c_pgrad(0, 2, 2048, 0, 0, 0, 0, 0); sync(cyc_op);   // переход 512 точек, зеркало
        c_rect(0, 0, 1280 * 256, 8 * 256); sync(cyc_op);
        $display("  скорость: RECT 1280×8 линейный градиент — %0d тактов, %0.2f точки за такт", cyc_op, 10240.0 / cyc_op);
        c_pgrad(1, 1, 6000, 0, -6000 * 640, 0, 6000, -6000 * 4); sync(cyc_op);   // круги радиусом ~175
        c_rect(0, 0, 1280 * 256, 8 * 256); sync(cyc_op);
        $display("  скорость: RECT 1280×8 радиальный градиент — %0d тактов, %0.2f точки за такт", cyc_op, 10240.0 / cyc_op);
        c_paint(32'hFFFFFFFF); c_source(6);
        c_image(0, 0, 0, 0, 1280, 6); sync(cyc_op);
        $display("  скорость: IMAGE 1280×6 ARGB8888 → RGB565 — %0d тактов, %0.2f точки за такт", cyc_op, 7680.0 / cyc_op);
        c_target(6); c_source(11);
        c_image(0, 0, 0, 0, 1280, 6); sync(cyc_op);
        $display("  скорость: IMAGE 1280×6 RGB565 → ARGB8888 — %0d тактов, %0.2f точки за такт", cyc_op, 7680.0 / cyc_op);
        c_target(11);
        c_target(0); c_paint(32'hC0336699);
        pt_pieces.delete();                             // прямоугольник 256×112: 28 целых плиток
        pt_cut(0, 0, 0, 112 * 256); pt_cut(256 * 256, 112 * 256, 256 * 256, 0);
        c_path(1'b0); sync(cyc_op);
        $display("  скорость: TILE 256×112 (28 плиток) — %0d тактов, %0.2f точки за такт", cyc_op, 28672.0 / cyc_op);
        pt_pieces.delete();                             // «круг» r = 55 из 64 отрезков
        for (int k = 0; k < 64; k++)
            pt_cut(150 * 256 + int'(55.0 * 256 * $cos(6.2831853 * k / 64)), 60 * 256 + int'(55.0 * 256 * $sin(6.2831853 * k / 64)),
                   150 * 256 + int'(55.0 * 256 * $cos(6.2831853 * (k + 1) / 64)), 60 * 256 + int'(55.0 * 256 * $sin(6.2831853 * (k + 1) / 64)));
        c_path(1'b0); sync(cyc_op);
        $display("  скорость: TILE круг r = 55 (64 отрезка, %0d кусков) — %0d тактов, %0.2f точки площади круга за такт",
                 pt_pieces.size(), cyc_op, 9503.0 / cyc_op);
        compare("скорость");

        $display("  мост: слов чтения %0d, записи %0d", n_rd_words, n_wr_words);
        $display("ошибок: %0d", errors);
        if (errors == 0) $display("ТЕСТ ПРОЙДЕН");
        $finish;
    end

    initial begin
        #2_000_000_000;
        err("предел времени стенда");
        $display("ошибок: %0d", errors);
        $finish;
    end
endmodule
