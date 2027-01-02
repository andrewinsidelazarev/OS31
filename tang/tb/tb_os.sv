`timescale 1ns/1ps
//
// Стенд ядра ОС, этапы 1–5 и 7: весь верхний модуль os_top с моделью SDRAM (shared/tb/sdram_model.sv),
// обмен по LINK — как у ESP (QSPI 40 МГц), сверка с эталоном. Подробная проверка ускорителя (все
// форматы, режимы, отсечение, случайные команды) — в отдельном стенде tb_gpu.sv; здесь — что всё
// ядро целиком работает: LINK → очередь → ускоритель → настоящий мост SDRAM → вывод.
//
// ЧТО ПРОВЕРЯЕТСЯ
//   1. Регистры: ID, VERSION, SCRATCH; подбор сдвига SDRAM закончился, модель не нашла нарушений.
//   2. Команды: SURFACE, TARGET, SOURCE, FILL, COPY, UPLOAD, FLIP, MARK — прямоугольники с нечётными x и w,
//      сдвиг на точку в обе стороны, копирование с перекрытием вниз, вверх и вбок, копирование
//      между поверхностями, выгрузка с нечётным dx. Эталон стенд считает сам (ref_*), по тем же
//      правилам, но без пакетов и масок. Этап 2: PAINT, BLEND, RECT — сглаженные края с долями точки,
//      полупрозрачный прямоугольник поверх картинки. Этап 3: SHAPE — мягкая тень с плавным краем,
//      скруглённый прямоугольник, дуга (эталон — модель tb/sdf_model.svh, та же, что у стендов
//      tb_sdf и tb_gpu). Этап 4: TILE — звёзды nonzero и even-odd (модель tb/path_model.svh). Этап 5:
//      GRADIENT, PAINT_GRAD — линейный градиент на прямоугольнике с дробными краями и радиальный
//      (эллипс, полупрозрачная таблица; модель tb/paint_model.svh). После MARK память модели
//      сверяется с эталоном.
//   3. Вывод: развёртка 720p60 (строка 1650 тактов, 750 строк, ширина импульсов), кадр на выходе
//      сверяется с эталоном точка в точку. Затем 720p50 (строка 1980) с рабочей областью 95 %:
//      другой кадр (шаг 608 слов), поля чёрные, внутри — кадр 1216×684.
//   4. Этап 7 — плоскости вывода и указатель (PLANE): 60 Гц, 90 %; четыре плоскости RGB565 и
//      ARGB8888 и указатель ARGB8888 с альфой — все пять перекрываются в одном месте; слово
//      начала не на границе пакета, первая точка RGB565 в старшей половине слова, прозрачность 255,
//      100 и 77, плоскость наибольшей ширины (1008 точек) у правого и нижнего края, плоскость с
//      x = 0. Источники пишутся прямо в память модели SDRAM; эталон сложения — по правилам
//      os_scan.sv (ly_mix). В кадре 50 Гц, 95 % плоскости выключены, указатель — в правом нижнем
//      углу с прозрачностью 200 (PLANE сразу после FLIP — тот же кадр).
//
// Порты карты и BL616 (этап 8) — стенд tb_ports.sv; здесь их выводы в покое. Ядро стартует с
// 60 Гц и 100 %.
//
// Запуск: sh tang/scripts/run_os_sim.sh
//
module tb_os;
    localparam real T27     = 37.037;          // кварц Tang
    localparam real LINK_NS = 25.0;            // SCK LINK 40 МГц
    localparam int  LK_DUMMY = 8;

    reg clk27 = 1'b0;
    always #(T27 / 2.0) clk27 = ~clk27;

    // ------------------------------------------------------------------
    // Ядро
    // ------------------------------------------------------------------
    reg        lk_sck = 1'b0, lk_cs_n = 1'b1, lk_moe = 1'b0;
    reg  [3:0] lk_mo = 4'hF;
    wire [3:0] lk_io;
    assign lk_io = lk_moe ? lk_mo : 4'hz;

    wire        sd_clk, sd_cke, sd_cs_n, sd_cas_n, sd_ras_n, sd_we_n;
    wire [3:0]  sd_dqm;
    wire [10:0] sd_a;
    wire [1:0]  sd_ba;
    wire [31:0] sd_dq;
    wire [31:0] sd_dq_model;

    os_top #(.BOOT_SLOT(8'd4), .BOOT_NEXT(8'd0)) dut (
        .clk27(clk27), .reconfig_n(),
        .pclk_in(1'b0), .mux_d(8'd0), .hsync_in(1'b0), .vsync_in(1'b0), .m_sel(1'b0), .mux_sel(),
        .ft_int_n(), .ft_sck(1'b0), .ft_cs_n(1'b1), .ft_mosi(1'b0), .ft_miso(),
        .cp_sck(1'b0), .cp_cs_n(1'b1), .cp_mosi(1'b0), .cp_miso(), .cp_irq_n(),
        .link_sck(lk_sck), .link_cs_n(lk_cs_n), .link_io(lk_io), .link_irq_n(),
        .flash_sck(), .flash_cs_n(), .flash_mosi(), .flash_miso(1'b1),
        .sd_cs_n(), .sd_mosi(), .sd_sck(), .sd_miso(1'b1),
        .btn(2'b00), .pa_en(),
        .tmds_clk_p(), .tmds_clk_n(), .tmds_data_p(), .tmds_data_n(),
        .O_sdram_clk(sd_clk), .O_sdram_cke(sd_cke), .O_sdram_cs_n(sd_cs_n), .O_sdram_cas_n(sd_cas_n),
        .O_sdram_ras_n(sd_ras_n), .O_sdram_wen_n(sd_we_n), .O_sdram_dqm(sd_dqm), .O_sdram_addr(sd_a),
        .O_sdram_ba(sd_ba), .IO_sdram_dq(sd_dq)
    );

    // Микросхема SDRAM: клок — CLKOUTP модели PLL (сдвиг подбирает само ядро)
    assign sd_dq = dut.dq_oe ? 32'hzzzz_zzzz : sd_dq_model;
    sdram_model #(.TCK_NS(1.0e6 / 121_500.0), .CL(3)) sdram (
        .clk(sd_clk), .cs_n(sd_cs_n), .ras_n(sd_ras_n), .cas_n(sd_cas_n), .we_n(sd_we_n),
        .a(sd_a), .ba(sd_ba), .dqm(sd_dqm),
        .dq_from_ctrl(dut.dq_out), .dq_oe(dut.dq_oe), .dq_to_ctrl(sd_dq_model)
    );

    // ------------------------------------------------------------------
    // Ошибки
    // ------------------------------------------------------------------
    integer errors = 0;
    task automatic err(input string msg);
        begin
            if (errors < 30) $display("[%0t] ОШИБКА: %0s", $time, msg);
            errors = errors + 1;
        end
    endtask

    // ------------------------------------------------------------------
    // LINK — как у ESP
    // ------------------------------------------------------------------
    reg [31:0] lk_words [0:1023];

    task automatic lk_clock;
        begin #(LINK_NS / 2.0) lk_sck = 1'b1; #(LINK_NS / 2.0) lk_sck = 1'b0; end
    endtask

    task automatic link_xfer(input [7:0] cmd, input [31:0] addr, input integer nw);
        integer i, w;
        reg [31:0] v;
        begin
            lk_cs_n = 1'b0; lk_moe = 1'b1;
            #(LINK_NS);
            for (i = 7; i >= 0; i = i - 1) begin lk_mo = {3'b111, cmd[i]}; lk_clock(); end
            for (i = 7; i >= 0; i = i - 1) begin lk_mo = addr[i*4 +: 4]; lk_clock(); end
            if (cmd == 8'h01) begin
                for (w = 0; w < nw; w = w + 1)
                    for (i = 7; i >= 0; i = i - 1) begin lk_mo = lk_words[w][i*4 +: 4]; lk_clock(); end
            end else begin
                lk_moe = 1'b0;
                for (i = 0; i < LK_DUMMY; i = i + 1) lk_clock();
                for (w = 0; w < nw; w = w + 1) begin
                    v = 'x;
                    for (i = 0; i < 8; i = i + 1) begin
                        #(LINK_NS / 2.0) v = {v[27:0], lk_io}; lk_sck = 1'b1;
                        #(LINK_NS / 2.0) lk_sck = 1'b0;
                    end
                    lk_words[w] = v;
                end
            end
            #(LINK_NS / 2.0);
            lk_cs_n = 1'b1; lk_moe = 1'b0; lk_mo = 4'hF;
            #(LINK_NS * 2);
        end
    endtask

    task automatic reg_wr(input [7:0] r, input [31:0] v);
        begin lk_words[0] = v; link_xfer(8'h01, {22'd0, r, 2'b00}, 1); end
    endtask
    task automatic reg_rd(input [7:0] r, output [31:0] v);
        begin link_xfer(8'h02, {22'd0, r, 2'b00}, 1); v = lk_words[0]; end
    endtask

    // ------------------------------------------------------------------
    // Очередь команд стенда: слова копятся в cmdbuf, отправка — пачками по месту в очереди ядра
    // ------------------------------------------------------------------
    reg [31:0] cmdbuf [0:65535];
    integer    ncmd = 0;
    task automatic put(input [31:0] v);
        begin cmdbuf[ncmd] = v; ncmd = ncmd + 1; end
    endtask

    function automatic [9:0] gray2bin(input [9:0] g);
        integer i;
        begin
            gray2bin[9] = g[9];
            for (i = 8; i >= 0; i = i - 1) gray2bin[i] = gray2bin[i+1] ^ g[i];
        end
    endfunction

    task automatic flush_cmds;
        integer sent, n, i, tries;
        reg [31:0] v;
        begin
            sent = 0;
            while (sent < ncmd) begin
                tries = 0;
                do begin
                    reg_rd(8'h04, v);
                    n = gray2bin(v[9:0]);
                    tries = tries + 1;
                    if (n < 64) #2000;
                end while (n < 64 && tries < 20000);
                if (tries >= 20000) begin err("очередь команд не освобождается"); disable flush_cmds; end
                if (n > ncmd - sent) n = ncmd - sent;
                if (n > 256) n = 256;
                for (i = 0; i < n; i = i + 1) lk_words[i] = cmdbuf[sent + i];
                link_xfer(8'h01, 32'h0004_0000, n);
                sent = sent + n;
            end
            ncmd = 0;
        end
    endtask

    task automatic wait_mark(input [31:0] m);
        reg [31:0] v, st;
        integer t;
        begin
            t = 0;
            do begin
                #5000;
                reg_rd(8'h03, v);
                t = t + 1;
            end while (v !== m && t < 40000);
            if (v !== m) err($sformatf("MARK %08h не дошла (последняя %08h)", m, v));
            reg_rd(8'h02, st);
            if (st[3]) err("STATUS: ошибка команды");
            if (st[4]) err("STATUS: очередь переполнялась");
        end
    endtask

    // ------------------------------------------------------------------
    // Эталон: точки RGB565 по номеру слова SDRAM × 2 + половина
    // ------------------------------------------------------------------
    bit [15:0] ref_px [0:(1<<22)-1];
    reg [20:0] t_base, s_base;
    integer    t_stride, s_stride;

    function automatic integer pix_index(input [20:0] base, input integer stride, input integer x, input integer y);
        integer w;
        begin
            w = base + y * stride + x / 2;
            pix_index = w * 2 + (x % 2);
        end
    endfunction

    bit [15:0] tmp_rect [0:262143];

    // поверхности ускорителя: номер → адрес, шаг (все — RGB565)
    reg [20:0] sf_base [0:63];
    integer    sf_stride [0:63];
    task automatic cmd_surface(input integer n, input [20:0] b, input integer s, input integer w, input integer h);
        begin
            put(32'h0300_0000 | n); put({11'd0, b}); put(s); put({h[15:0], w[15:0]});   // формат 0 — RGB565
            sf_base[n] = b; sf_stride[n] = s;
        end
    endtask
    task automatic cmd_target(input integer n);
        begin put(32'h0100_0000 | n); t_base = sf_base[n]; t_stride = sf_stride[n]; end
    endtask
    task automatic cmd_source(input integer n);
        begin put(32'h0200_0000 | n); s_base = sf_base[n]; s_stride = sf_stride[n]; end
    endtask
    task automatic cmd_fill(input [15:0] c, input integer x, input integer y, input integer w, input integer h);
        integer i, j;
        begin
            put(32'h1000_0000); put({16'd0, c}); put({y[15:0], x[15:0]}); put({h[15:0], w[15:0]});
            for (j = 0; j < h; j = j + 1)
                for (i = 0; i < w; i = i + 1) ref_px[pix_index(t_base, t_stride, x + i, y + j)] = c;
        end
    endtask
    task automatic cmd_copy(input integer sx, input integer sy, input integer dx, input integer dy,
                            input integer w, input integer h);
        integer i, j;
        begin
            put(32'h1100_0000); put({sy[15:0], sx[15:0]}); put({dy[15:0], dx[15:0]}); put({h[15:0], w[15:0]});
            // эталон: как memmove прямоугольника — сначала весь источник, потом запись
            for (j = 0; j < h; j = j + 1)
                for (i = 0; i < w; i = i + 1) tmp_rect[j * w + i] = ref_px[pix_index(s_base, s_stride, sx + i, sy + j)];
            for (j = 0; j < h; j = j + 1)
                for (i = 0; i < w; i = i + 1) ref_px[pix_index(t_base, t_stride, dx + i, dy + j)] = tmp_rect[j * w + i];
        end
    endtask
    function automatic [15:0] upl_px(input integer seed, input integer x, input integer y);
        upl_px = 16'((x * 7 + y * 13 + seed) ^ (x << 5) ^ (y << 11));
    endfunction
    task automatic cmd_upload(input integer seed, input integer dx, input integer dy, input integer w, input integer h);
        integer i, j;
        reg [15:0] lo, hi;
        begin
            put(32'h1200_0000); put({dy[15:0], dx[15:0]}); put({h[15:0], w[15:0]});
            for (j = 0; j < h; j = j + 1) begin
                for (i = 0; i < w; i = i + 2) begin
                    lo = upl_px(seed, i, j);
                    hi = (i + 1 < w) ? upl_px(seed, i + 1, j) : 16'hDEAD;   // добивка — не пишется
                    put({hi, lo});
                end
                for (i = 0; i < w; i = i + 1) ref_px[pix_index(t_base, t_stride, dx + i, dy + j)] = upl_px(seed, i, j);
            end
        end
    endtask
    task automatic cmd_flip(input integer n);
        begin put(32'h2000_0000 | n); end
    endtask

    // Этап 2: краска (ARGB, прямая альфа) и прямоугольник с долями точки (24.8), режим SRC_OVER.
    // Эталон — те же целочисленные формулы, что в os_draw (сверены на ПК с формулами W3C).
    integer pa, pr, pg, pb;                   // краска, предумноженная
    `include "paint_model.svh"                // градиент (этап 5): cmd_rect берёт краску у gm_px
    function automatic integer d255(input integer x);
        integer y;
        begin y = x + 128; d255 = (y + (y >> 8)) >> 8; end
    endfunction
    task automatic cmd_paint(input [31:0] argb);
        begin
            put(32'h3000_0000); put(argb);
            pa = argb[31:24]; pr = d255(argb[23:16] * pa); pg = d255(argb[15:8] * pa); pb = d255(argb[7:0] * pa);
        end
    endtask
    function automatic integer ov(input integer lo, input integer hi);   // доля точки 0..256
        ov = hi < lo ? 0 : (hi - lo > 256 ? 256 : hi - lo);
    endfunction
    function automatic integer over_ch(input integer cs, input integer cd, input integer c);
        integer b, v;
        begin
            v = cs * 255 + cd * 255 - cd * pa;            // SRC_OVER: s + d·(1 − Sa)
            b = d255(v > 65025 ? 65025 : v);
            over_ch = d255(cd * 255 + c * (b - cd));      // покрытие: d + c·(B − d)
        end
    endfunction
    task automatic cmd_rect(input integer x0, input integer y0, input integer x1, input integer y1);
        integer x, y, c, k, lo, hi;
        reg [15:0] d;
        reg [31:0] gp;
        begin
            put(32'h4000_0000); put(x0); put(y0); put(x1); put(y1);
            for (y = y0 >>> 8; y < (y1 + 255) >>> 8; y = y + 1)
                for (x = x0 >>> 8; x < (x1 + 255) >>> 8; x = x + 1) begin
                    lo = x0 > x * 256 ? x0 : x * 256; hi = x1 < x * 256 + 256 ? x1 : x * 256 + 256;
                    c  = ov(lo, hi);
                    lo = y0 > y * 256 ? y0 : y * 256; hi = y1 < y * 256 + 256 ? y1 : y * 256 + 256;
                    c  = (c * ov(lo, hi) * 255 + 32768) >> 16;
                    if (c != 0) begin
                        k = pix_index(t_base, t_stride, x, y);
                        d = ref_px[k];
                        if (gm_on) begin                  // градиент: краска своя у точки
                            gp = gm_px(x, y, 255);
                            pa = gp[31:24]; pr = gp[23:16]; pg = gp[15:8]; pb = gp[7:0];
                        end
                        ref_px[k] = {5'(d255(over_ch(pr, {d[15:11], d[15:13]}, c) * 31)),
                                     6'(d255(over_ch(pg, {d[10:5], d[10:9]}, c) * 63)),
                                     5'(d255(over_ch(pb, {d[4:0], d[4:2]}, c) * 31))};
                    end
                end
            gm_on = 0;
        end
    endtask
    // Этап 5: картинка 1 : 1 (IMAGE) из источника RGB565 с общей прозрачностью o, режим SRC_OVER;
    // прозрачность возвращается к 255. Область — внутри источника и кадра.
    task automatic cmd_image(input integer sx, input integer sy, input integer dx, input integer dy,
                             input integer w, input integer h, input integer o);
        integer i, j, k, sa, sr, sg, sb;
        reg [15:0] s, d;
        begin
            sa = pa; sr = pr; sg = pg; sb = pb;          // краска операции — у следующих команд прежняя
            put(32'h3100_0000 | o);
            put(32'h4500_0000); put({sy[15:0], sx[15:0]}); put({dy[15:0], dx[15:0]}); put({h[15:0], w[15:0]});
            put(32'h3100_00FF);
            for (j = 0; j < h; j = j + 1)
                for (i = 0; i < w; i = i + 1) begin
                    s = ref_px[pix_index(s_base, s_stride, sx + i, sy + j)];
                    k = pix_index(t_base, t_stride, dx + i, dy + j);
                    d = ref_px[k];
                    pa = d255(255 * o);
                    pr = d255({s[15:11], s[15:13]} * o); pg = d255({s[10:5], s[10:9]} * o); pb = d255({s[4:0], s[4:2]} * o);
                    ref_px[k] = {5'(d255(over_ch(pr, {d[15:11], d[15:13]}, 255) * 31)),
                                 6'(d255(over_ch(pg, {d[10:5], d[10:9]}, 255) * 63)),
                                 5'(d255(over_ch(pb, {d[4:0], d[4:2]}, 255) * 31))};
                end
            pa = sa; pr = sr; pg = sg; pb = sb;
        end
    endtask
    // Этап 3: круглая фигура — параметры в модели (sm_*), рамка (24.8) — внутри кадра
    `include "sdf_model.svh"
    `include "path_model.svh"
    // Этап 5: градиент — таблица из gm_nt, параметры; прямоугольник с цветом по точкам (gm_px)
    task automatic cmd_gtable;
        begin
            put(32'h3300_0100);
            for (int k = 0; k < 256; k++) begin put(gm_nt[k]); gm_tab[k] = gm_nt[k]; end
        end
    endtask
    task automatic cmd_pgrad(input integer rad, input integer rp, input longint a, input longint b, input longint c,
                             input longint d, input longint e, input longint f);
        begin
            put(32'h3400_0000 | (rp << 1) | rad);
            put(a & 32'h3FFFF); put(b & 32'h3FFFF); put(c);
            if (rad) begin put(d & 32'h3FFFF); put(e & 32'h3FFFF); put(f); end
            gm_on = 1; gm_rad = rad; gm_rep = rp;
            gm_a = a; gm_b = b; gm_c = c; gm_d = d; gm_e = e; gm_f = f;
        end
    endtask
    task automatic cmd_shape(input integer x0, input integer y0, input integer x1, input integer y1);
        integer x, y, c, k;
        reg [15:0] d;
        begin
            put(32'h4300_0000 | {sm_gauss, sm_reflex, sm_wedge, sm_ring});
            put(x0); put(y0); put(x1); put(y1);
            put(sm_cx); put(sm_cy); put(sm_a); put(sm_b); put(sm_c); put(sm_d);
            put((sm_by << 16) | (sm_bx & 16'hFFFF));
            put((sm_r[1] << 16) | (sm_r[0] & 16'hFFFF));
            put((sm_r[3] << 16) | (sm_r[2] & 16'hFFFF));
            put((sm_tk << 16) | (sm_kw & 16'hFFFF));
            for (y = y0 >>> 8; y < (y1 + 255) >>> 8; y = y + 1)
                for (x = x0 >>> 8; x < (x1 + 255) >>> 8; x = x + 1) begin
                    c = (sm_cov(x, y) * 65280 + 32768) >> 16;
                    if (c != 0) begin
                        k = pix_index(t_base, t_stride, x, y);
                        d = ref_px[k];
                        ref_px[k] = {5'(d255(over_ch(pr, {d[15:11], d[15:13]}, c) * 31)),
                                     6'(d255(over_ch(pg, {d[10:5], d[10:9]}, c) * 63)),
                                     5'(d255(over_ch(pb, {d[4:0], d[4:2]}, c) * 31))};
                    end
                end
        end
    endtask
    // TILE (этап 4): контур из pt_pieces (tb/path_model.svh) — плитками полосами, слева направо;
    // эталон — модель os_path, назначение — RGB565 1280×720 без отсечения
    task automatic cmd_path(input bit eo);
        integer ty0, ty1, tx0, tx1, n, x, y, c, k;
        reg [15:0] d;
        begin
            pm_reset();
            ty0 = 1 << 30; ty1 = -(1 << 30);
            foreach (pt_pieces[i]) begin
                if (pc_ty(pt_pieces[i]) < ty0) ty0 = pc_ty(pt_pieces[i]);
                if (pc_ty(pt_pieces[i]) > ty1) ty1 = pc_ty(pt_pieces[i]);
            end
            for (int ty = ty0; ty <= ty1; ty++) begin
                tx0 = 1 << 30; tx1 = -(1 << 30);
                foreach (pt_pieces[i]) if (pc_ty(pt_pieces[i]) == ty) begin
                    if (pc_tx(pt_pieces[i]) < tx0) tx0 = pc_tx(pt_pieces[i]);
                    if (pc_tx(pt_pieces[i]) > tx1) tx1 = pc_tx(pt_pieces[i]);
                end
                for (int tx = tx0; tx <= tx1; tx++) begin
                    n = 0;
                    foreach (pt_pieces[i]) if (pc_tx(pt_pieces[i]) == tx && pc_ty(pt_pieces[i]) == ty) n = n + 1;
                    put(32'h4400_0000 | {8'd0, eo, tx == tx0, 10'd0, 12'(n)});
                    put({16'(ty), 16'(tx)});
                    foreach (pt_pieces[i]) if (pc_tx(pt_pieces[i]) == tx && pc_ty(pt_pieces[i]) == ty) begin
                        put({3'd0, 13'(pc_y0(pt_pieces[i])), 1'b0, 15'(pc_x0(pt_pieces[i]))});
                        put({3'd0, 13'(pc_y1(pt_pieces[i])), 1'b0, 15'(pc_x1(pt_pieces[i]))});
                        pm_seg(pc_x0(pt_pieces[i]), pc_y0(pt_pieces[i]), pc_x1(pt_pieces[i]), pc_y1(pt_pieces[i]));
                    end
                    pm_out.delete();
                    pm_resolve(0, 64, 0, 16, 1'b1, eo, tx == tx0);
                    for (y = 0; y < 16; y = y + 1)
                        for (x = 0; x < 64; x = x + 1)
                            if (tx * 64 + x >= 0 && tx * 64 + x < 1280 && ty * 16 + y >= 0 && ty * 16 + y < 720) begin
                                c = (pm_out[y * 64 + x] * 65280 + 32768) >> 16;
                                if (c != 0) begin
                                    k = pix_index(t_base, t_stride, tx * 64 + x, ty * 16 + y);
                                    d = ref_px[k];
                                    ref_px[k] = {5'(d255(over_ch(pr, {d[15:11], d[15:13]}, c) * 31)),
                                                 6'(d255(over_ch(pg, {d[10:5], d[10:9]}, c) * 63)),
                                                 5'(d255(over_ch(pb, {d[4:0], d[4:2]}, c) * 31))};
                                end
                            end
                    pm_out.delete();
                end
            end
        end
    endtask
    task automatic cmd_mark(input [31:0] m);
        begin put(32'h2100_0000); put(m); end
    endtask

    // ------------------------------------------------------------------
    // Этап 7: плоскости вывода и указатель (слои 0…4). Настройки — как в команде PLANE; эталон
    // сложения ly_mix — по правилам os_scan.sv: каналы точки × o′ / 256 (o′ = o + o[7]) при подкачке,
    // затем цвет = S + ⌊d · (256 − A′) / 256⌋ (A′ = A + A[7]; у RGB565 A′ = o′)
    // ------------------------------------------------------------------
    localparam int NLY = 5;
    reg        ly_on  [0:NLY-1];
    reg        ly_fmt [0:NLY-1];
    reg        ly_sub [0:NLY-1];
    reg [20:0] ly_st  [0:NLY-1];
    integer    ly_op [0:NLY-1], ly_dx [0:NLY-1], ly_dy [0:NLY-1], ly_w [0:NLY-1], ly_h [0:NLY-1], ly_sd [0:NLY-1];

    task automatic cmd_plane(input integer k, input bit on, input bit fmt, input integer op,
                             input [20:0] st, input bit sub, input integer dx, input integer dy,
                             input integer w, input integer h, input integer sd);
        reg [9:0]  y10, h10;
        reg [10:0] x11, w11;
        begin
            y10 = dy; h10 = h; x11 = dx; w11 = w;
            put(32'h2200_0000 | (op << 16) | (fmt << 9) | (on << 8) | k);
            if (on) begin
                put({sub, 10'd0, st});
                put({6'd0, y10, 5'd0, x11});
                put({6'd0, h10, 5'd0, w11});
                put(sd);
            end
            ly_on[k] = on; ly_fmt[k] = fmt; ly_op[k] = op; ly_st[k] = st; ly_sub[k] = sub;
            ly_dx[k] = dx; ly_dy[k] = dy; ly_w[k] = w; ly_h[k] = h; ly_sd[k] = sd;
        end
    endtask

    // цвет точки (x, y) рабочей области над слоями; d0 — цвет кадра
    function automatic [23:0] ly_mix(input [23:0] d0, input integer x, input integer y);
        integer    k, i, hw, op1, kk, a;
        reg [31:0] wd;
        reg [15:0] h16;
        reg [23:0] d, s;
        begin
            d = d0;
            for (k = 0; k < NLY; k = k + 1) begin
                if (ly_on[k] && ly_w[k] > 0 && ly_h[k] > 0 &&
                    x >= ly_dx[k] && x < ly_dx[k] + ly_w[k] && y >= ly_dy[k] && y < ly_dy[k] + ly_h[k]) begin
                    op1 = ly_op[k] + (ly_op[k] >> 7);
                    i   = x - ly_dx[k];
                    if (ly_fmt[k]) begin
                        wd = sdram.mem[ly_st[k] + (y - ly_dy[k]) * ly_sd[k] + i];
                        a  = (wd[31:24] * op1) >> 8;
                        s  = {8'((wd[23:16] * op1) >> 8), 8'((wd[15:8] * op1) >> 8), 8'((wd[7:0] * op1) >> 8)};
                        kk = 256 - (a + (a >> 7));
                    end else begin
                        if (k == 1 && ly_sd[k][0]) begin
                            hw = i * ly_sd[k][21:12] / ly_w[k];
                            wd = sdram.mem[ly_st[k] + ((y - ly_dy[k]) * ly_sd[k][31:22] / ly_h[k]) * (ly_sd[k] & 'hff8) + hw / 2];
                        end else begin
                            hw  = ly_sub[k] + i;
                            wd  = sdram.mem[ly_st[k] + (y - ly_dy[k]) * ly_sd[k] + hw / 2];
                        end
                        h16 = hw % 2 ? wd[31:16] : wd[15:0];
                        h16 = {5'((h16[15:11] * op1) >> 8), 6'((h16[10:5] * op1) >> 8), 5'((h16[4:0] * op1) >> 8)};
                        s   = rgb888(h16);
                        kk  = 256 - op1;
                    end
                    d = {8'(s[23:16] + ((d[23:16] * kk) >> 8)), 8'(s[15:8] + ((d[15:8] * kk) >> 8)),
                         8'(s[7:0] + ((d[7:0] * kk) >> 8))};
                end
            end
            ly_mix = d;
        end
    endfunction

    // Источники слоёв — прямо в память модели SDRAM (ускоритель их не рисует: здесь проверяется вывод)
    integer ly_seed = 7;
    function automatic [31:0] ly_rnd;
        begin ly_seed = ly_seed * 1103515245 + 12345; ly_rnd = ly_seed; end
    endfunction
    task automatic ly_fill565(input [20:0] b, input integer sd, input integer nw, input integer h);
        integer x, y;
        begin
            for (y = 0; y < h; y = y + 1)
                for (x = 0; x < nw; x = x + 1) sdram.mem[b + y * sd + x] = ly_rnd();
        end
    endtask
    // ARGB8888 с предумноженной альфой: альфа — плавно по месту (с прозрачными и непрозрачными
    // точками), цвет — случайный, не больше альфы; disk — круг с мягким краем (указатель)
    task automatic ly_fill8888(input [20:0] b, input integer sd, input integer w, input integer h, input bit disk);
        integer x, y, a, rr;
        reg [31:0] v;
        begin
            for (y = 0; y < h; y = y + 1)
                for (x = 0; x < w + 8; x = x + 1) begin
                    if (disk) begin
                        rr = (2 * x - 31) * (2 * x - 31) + (2 * y - 31) * (2 * y - 31);
                        a  = rr <= 24 * 24 ? 255 : rr >= 32 * 32 ? 0 : 255 * (32 * 32 - rr) / (32 * 32 - 24 * 24);
                    end else begin
                        a = (x * 255 / (w > 1 ? w - 1 : 1) + y * 5) % 320;
                        a = a > 255 ? 255 : a;
                    end
                    v = ly_rnd();
                    sdram.mem[b + y * sd + x] = {8'(a), 8'(v[7:0] * a / 255), 8'(v[15:8] * a / 255), 8'(v[23:16] * a / 255)};
                end
        end
    endtask

    // Память модели против эталона: прямоугольник w×h поверхности
    task automatic check_mem(input string what, input [20:0] base, input integer stride,
                             input integer w, input integer h);
        integer x, y, bad;
        reg [31:0] m;
        reg [15:0] got, want;
        begin
            bad = 0;
            for (y = 0; y < h; y = y + 1)
                for (x = 0; x < w; x = x + 1) begin
                    m    = sdram.mem[base + y * stride + x / 2];
                    got  = x % 2 ? m[31:16] : m[15:0];
                    want = ref_px[pix_index(base, stride, x, y)];
                    if (got !== want) begin
                        if (bad < 8) err($sformatf("%0s: точка (%0d, %0d) %04h, ожидалась %04h", what, x, y, got, want));
                        bad = bad + 1;
                    end
                end
            $display("  память %0s %0d×%0d: несовпадений %0d", what, w, h, bad);
            if (bad != 0) errors = errors + 1;
        end
    endtask

    // ------------------------------------------------------------------
    // Вывод: развёртка и кадр
    // ------------------------------------------------------------------
    wire       vclk = dut.pixel_clk;
    wire [7:0] vr = dut.core.vr, vg = dut.core.vg, vb = dut.core.vb;
    wire       vde = dut.core.vde, vhs = dut.core.vhs, vvs = dut.core.vvs;

    // Кадр, который должен быть на выходе (задаёт сценарий)
    reg [20:0] exp_base;
    integer    exp_stride, exp_x0, exp_y0, exp_w, exp_h, exp_htot;

    function automatic [23:0] rgb888(input [15:0] p);
        rgb888 = {p[15:11], p[15:13], p[10:5], p[10:9], p[4:0], p[4:2]};
    endfunction

    // Один кадр с выхода: от фронта VS ждётся первая строка с DE; каждая точка сверяется
    task automatic check_frame(input string what);
        integer x, y, bad, hcnt, hs_w, lines, last_hs;
        reg [23:0] want;
        reg        in_vp;
        begin
            bad = 0;
            do @(posedge vclk); while (!vvs);
            do @(posedge vclk); while (vvs);
            // гашение после VS, затем активные строки
            y = 0;
            while (y < 720) begin
                do @(posedge vclk); while (!vde);
                x = 0;
                while (vde) begin
                    in_vp = x >= exp_x0 && x < exp_x0 + exp_w && y >= exp_y0 && y < exp_y0 + exp_h;
                    want  = in_vp ? ly_mix(rgb888(ref_px[pix_index(exp_base, exp_stride, x - exp_x0, y - exp_y0)]),
                                           x - exp_x0, y - exp_y0) : 24'h000000;
                    if ({vr, vg, vb} !== want) begin
                        if (bad < 8) err($sformatf("%0s: точка (%0d, %0d) %06h, ожидалась %06h", what, x, y, {vr, vg, vb}, want));
                        bad = bad + 1;
                    end
                    x = x + 1;
                    @(posedge vclk);
                end
                if (x != 1280) err($sformatf("%0s: строка %0d — %0d точек", what, y, x));
                y = y + 1;
            end
            $display("  кадр %0s: несовпадений %0d", what, bad);
            if (bad != 0) errors = errors + 1;
        end
    endtask

    // Развёртка: длина строки, ширина HS, строк в кадре, ширина VS
    task automatic check_timing(input string what, input integer htot);
        integer t, hlen, hsw, nlines, vsw;
        begin
            do @(posedge vclk); while (!vhs);
            t = 0; hsw = 0;
            do begin @(posedge vclk); t = t + 1; if (vhs) hsw = hsw + 1; end while (!(vhs && t > 100));
            hlen = t;
            // ширина HS: от фронта до спада
            hsw = 0;
            while (vhs) begin @(posedge vclk); hsw = hsw + 1; end
            if (hlen != htot) err($sformatf("%0s: строка %0d тактов, ожидалось %0d", what, hlen, htot));
            if (hsw != 40) err($sformatf("%0s: HS %0d тактов, ожидалось 40", what, hsw));
            // VS: ширина и период в тактах точек — 5 и 750 строк
            do @(posedge vclk); while (!vvs);
            vsw = 0;
            while (vvs) begin @(posedge vclk); vsw = vsw + 1; end
            t = vsw;
            while (!vvs) begin @(posedge vclk); t = t + 1; end
            if (vsw != 5 * htot) err($sformatf("%0s: VS %0d тактов, ожидалось %0d", what, vsw, 5 * htot));
            if (t != 750 * htot) err($sformatf("%0s: кадр %0d тактов, ожидалось %0d", what, t, 750 * htot));
            vsw = vsw / htot;
            nlines = t / htot;
            $display("  развёртка %0s: строка %0d тактов, HS %0d, кадр %0d строк, VS %0d", what, hlen, hsw, nlines, vsw);
        end
    endtask

    // ------------------------------------------------------------------
    // Сценарий
    // ------------------------------------------------------------------
    localparam [20:0] FA = 21'h000000;       // кадр A: 1280×720, шаг 640
    localparam [20:0] FB = 21'h080000;       // кадр B: 1216×684 (95 %), шаг 608
    localparam [20:0] SS = 21'h100000;       // поверхность S: 128×100, шаг 64

    reg [31:0] v;
    integer    t;
    integer    sd_err_train;

    initial begin
        $display("=== ядро ОС, этапы 1–5 и 7");
        for (int k = 0; k < NLY; k++) ly_on[k] = 1'b0;
        // SDRAM: подбор сдвига
        t = 0;
        do begin #10000; reg_rd(8'h02, v); t = t + 1; end while (v[0] !== 1'b1 && t < 400);
        if (v[0] !== 1'b1) begin err("SDRAM не готова"); $finish; end
        sd_err_train = sdram.errors;
        reg_rd(8'h06, v);
        $display("  SDRAM готова, SD_TRAIN %06h (сдвиг %0d, такт %0d)", v, v[3:0], v[5:4]);
        if (v[8] || v[9]) err("подбор SDRAM не нашёл окна или не сошлась сверка");

        reg_rd(8'h00, v); if (v !== 32'h5644_4334) err($sformatf("ID %08h", v));
        reg_rd(8'h01, v); if (v[31:24] !== 8'h10 || v[15:0] !== 16'h000D) err($sformatf("VERSION %08h", v));
        reg_wr(8'h0F, 32'hA5C3_0F96); reg_rd(8'h0F, v); if (v !== 32'hA5C3_0F96) err("SCRATCH");
        reg_wr(8'h10, 32'h1);                 // 60 Гц, 100 %

        // ---- кадр A: все команды ----
        cmd_surface(0, FA, 640, 1280, 720);
        cmd_surface(1, FB, 608, 1216, 684);
        cmd_surface(2, SS, 64, 128, 100);
        cmd_target(0);
        cmd_fill(16'h0841, 0, 0, 1280, 720);
        cmd_fill(16'hF800, 3, 5, 101, 50);                    // нечётные x и w
        cmd_fill(16'h07E0, 1200, 700, 80, 20);                // до правого нижнего угла
        cmd_fill(16'h001F, 1279, 0, 1, 720);                  // столбец в одну точку
        cmd_target(2);
        cmd_upload(1, 0, 0, 128, 100);
        cmd_target(0);
        cmd_source(2);
        cmd_copy(5, 7, 200, 100, 77, 40);                     // нечётный sx, чётный dx
        cmd_copy(4, 3, 301, 150, 100, 60);                    // чётный sx, нечётный dx
        cmd_upload(2, 503, 33, 37, 9);                        // выгрузка с нечётным dx и w
        cmd_source(0);
        cmd_copy(200, 100, 210, 110, 77, 40);                 // перекрытие, вниз — снизу вверх
        cmd_copy(301, 150, 298, 140, 100, 60);                // перекрытие, вверх и влево на 3
        cmd_copy(10, 300, 13, 300, 200, 10);                  // перекрытие в строке
        cmd_copy(0, 0, 1000, 600, 279, 120);                  // длинные строки, через границы строк SDRAM
        cmd_paint(32'hFFFF8020);                              // непрозрачная, края — доли точки
        cmd_rect(600 * 256 + 77, 20 * 256 + 200, 900 * 256 + 13, 90 * 256 + 64);
        cmd_paint(32'h802050E0);                              // полупрозрачная, поверх картинки
        cmd_rect(150 * 256 + 128, 80 * 256 + 32, 700 * 256 + 3, 300 * 256 + 255);
        cmd_paint(32'hC0FFFFFF);                              // тонкая линия в 0,3 точки
        cmd_rect(50 * 256, 400 * 256 + 90, 1270 * 256, 400 * 256 + 167);
        // этап 3: окно с мягкой тенью (плавный край 24 точки), его тело и дуга шкалы
        sm_load_tables;
        gm_load_table;
        sm_ring = 0; sm_wedge = 0; sm_reflex = 0; sm_tk = 0;
        sm_a = 65536; sm_b = 0; sm_c = 0; sm_d = 65536;
        cmd_paint(32'h60000000);
        sm_gauss = 1; sm_kw = 65536 / 24;
        sm_cx = 404 * 256; sm_cy = 508 * 256 + 128; sm_bx = 150 * 16; sm_by = 80 * 16;
        for (int q = 0; q < 4; q++) sm_r[q] = 22 * 16;
        cmd_shape(240 * 256, 414 * 256, 568 * 256, 603 * 256);
        cmd_paint(32'hFFF4F5F8);
        sm_gauss = 0; sm_kw = 0;
        sm_cx = 400 * 256; sm_cy = 500 * 256; for (int q = 0; q < 4; q++) sm_r[q] = 16 * 16;
        cmd_shape(248 * 256, 418 * 256, 552 * 256, 582 * 256);
        cmd_paint(32'hC0FFD54F);
        sm_ring = 1; sm_wedge = 1; sm_reflex = 1;
        sm_cx = 1000 * 256 + 77; sm_cy = 300 * 256 + 140; sm_bx = 60 * 16; sm_by = 60 * 16; sm_tk = 15 * 16;
        for (int q = 0; q < 4; q++) sm_r[q] = 60 * 16;
        sm_a = $rtoi(-$sin(-1.5708 + 2.2) * 65536); sm_b = $rtoi($cos(-1.5708 + 2.2) * 65536);
        sm_c = $rtoi($sin(-1.5708 - 2.2) * 65536);  sm_d = $rtoi(-$cos(-1.5708 - 2.2) * 65536);
        cmd_shape(938 * 256, 238 * 256, 1063 * 256, 363 * 256);
        // этап 4: контур — звезда с семью лучами (nonzero) и звезда {7/3} с самопересечением (even-odd)
        cmd_paint(32'hE0FF4060);
        pt_pieces.delete();
        for (int q = 0; q < 14; q++)
            pt_cut(700 * 256 + $rtoi((q % 2 ? 30.0 : 70.0) * 256 * $cos(0.4488 * q)),
                   560 * 256 + $rtoi((q % 2 ? 30.0 : 70.0) * 256 * $sin(0.4488 * q)),
                   700 * 256 + $rtoi(((q + 1) % 2 ? 30.0 : 70.0) * 256 * $cos(0.4488 * (q + 1))),
                   560 * 256 + $rtoi(((q + 1) % 2 ? 30.0 : 70.0) * 256 * $sin(0.4488 * (q + 1))));
        cmd_path(1'b0);
        cmd_paint(32'hC02080FF);
        pt_pieces.delete();
        for (int q = 0; q < 7; q++)
            pt_cut(880 * 256 + $rtoi(60.0 * 256 * $cos(2.6928 * q)), 560 * 256 + $rtoi(60.0 * 256 * $sin(2.6928 * q)),
                   880 * 256 + $rtoi(60.0 * 256 * $cos(2.6928 * (q + 1))), 560 * 256 + $rtoi(60.0 * 256 * $sin(2.6928 * (q + 1))));
        cmd_path(1'b1);
        // этап 5: линейный градиент наискось (синий → оранжевый, зеркало) на прямоугольнике с дробными
        // краями и радиальный — эллипс с полупрозрачной таблицей (белый в центре → прозрачный)
        for (int q = 0; q < 256; q++) gm_nt[q] = {8'hFF, 8'(q), 8'(64 + q / 2), 8'(255 - q)};
        cmd_gtable;
        cmd_pgrad(0, 2, 1048576 / 90, 1048576 / 300, -1048576 * 980 / 90 - 1048576 * 420 / 300, 0, 0, 0);
        cmd_rect(980 * 256 + 77, 420 * 256 + 130, 1270 * 256 + 200, 470 * 256 + 50);
        for (int q = 0; q < 256; q++) gm_nt[q] = {8'(255 - q), 8'(255 - q), 8'(255 - q), 8'(255 - q)};
        cmd_gtable;
        cmd_pgrad(1, 0, 1048576 / 130, 0, -1048576 * 1130 / 130, 0, 1048576 / 100, -1048576 * 600 / 100);
        cmd_rect(1000 * 256, 500 * 256, 1260 * 256, 700 * 256);
        cmd_paint(32'hFFFFFFFF);
        // картинка 1 : 1 из поверхности 2 (выгружена в начале): непрозрачно и с прозрачностью 40 %
        cmd_source(2);
        cmd_image(3, 5, 60, 610, 120, 90, 255);
        cmd_image(0, 0, 197, 613, 128, 100, 102);
        cmd_flip(0);
        cmd_mark(32'h0000_1234);
        flush_cmds();
        wait_mark(32'h0000_1234);
        check_mem("A", FA, 640, 1280, 720);
        check_mem("S", SS, 64, 128, 100);

        // ---- вывод 60 Гц, 100 % ----
        exp_base = FA; exp_stride = 640; exp_x0 = 0; exp_y0 = 0; exp_w = 1280; exp_h = 720;
        check_timing("60 Гц", 1650);
        check_frame("60 Гц, 100 %");

        // Видео и указатель поверх рабочего стола. Пока идёт развёртка, GPU пишет следующий кадр.
        ly_fill565(21'h140000, 320, 320, 360);
        ly_fill8888(21'h138000, 48, 48, 48, 1'b1);
        cmd_flip(0);
        cmd_plane(1, 1, 0, 255, 21'h140000, 0, 0, 0, 1280, 720, (360<<22) | (640<<12) | 321);
        cmd_plane(4, 1, 1, 255, 21'h138000, 0, 583, 327, 48, 48, 48);
        cmd_mark(32'h0000_3111);
        flush_cmds();
        wait_mark(32'h0000_3111);
        fork
            check_frame("60 Гц, 640×360 → 1280×720, указатель и запись в SDRAM");
            begin
                cmd_target(1);
                cmd_fill(16'h5abc, 0, 0, 1216, 684);
                flush_cmds();
            end
        join

        // ---- этап 7: плоскости вывода и указатель, 60 Гц, 90 % (рабочая область 1152×648) ----
        ly_fill565(21'h110000, 256, 160, 200);
        ly_fill8888(21'h120000, 168, 153, 150, 1'b0);
        ly_fill565(21'h128000, 520, 520, 40);
        ly_fill8888(21'h130000, 176, 166, 160, 1'b0);
        ly_fill8888(21'h138000, 32, 24, 32, 1'b1);
        // RGB565 непрозрачная: слово начала — 5-е в пакете, первая точка — в старшей половине, x нечётный
        cmd_plane(0, 1, 0, 255, 21'h110005, 1, 1, 40, 301, 200, 256);
        // ARGB8888 с альфой от x = 0
        cmd_plane(1, 1, 1, 255, 21'h120003, 0, 0, 120, 150, 150, 168);
        // RGB565 с прозрачностью 100: наибольшая ширина 1008, у правого и нижнего края
        cmd_plane(2, 1, 0, 100, 21'h128007, 1, 144, 608, 1008, 40, 520);
        // ARGB8888 с альфой и прозрачностью 77
        cmd_plane(3, 1, 1, 77, 21'h130006, 0, 100, 200, 160, 160, 176);
        // указатель 32×32: круг с мягким краем; здесь перекрываются все пять слоёв
        cmd_plane(4, 1, 1, 255, 21'h138000, 0, 120, 210, 32, 32, 32);
        cmd_mark(32'h0000_9ABC);
        reg_wr(8'h10, 32'h5);                 // 60 Гц, 90 %
        flush_cmds();
        wait_mark(32'h0000_9ABC);
        exp_base = FA; exp_stride = 640; exp_x0 = 64; exp_y0 = 36; exp_w = 1152; exp_h = 648;
        do @(posedge vclk); while (!vvs);     // кадр с новым размером уже начался
        do @(posedge vclk); while (vvs);
        check_frame("60 Гц, 90 %, плоскости и указатель");

        // ---- кадр B: 95 % и 50 Гц ----
        cmd_target(1);
        cmd_fill(16'hFFFF, 0, 0, 1216, 684);
        cmd_fill(16'h8410, 1, 1, 1214, 682);
        cmd_source(2);
        cmd_copy(0, 0, 1216 - 128, 684 - 100, 128, 100);      // в правый нижний угол
        cmd_flip(1);
        // плоскости — выключить, указатель — в правый нижний угол, с прозрачностью 200 (тот же кадр)
        for (int k = 0; k < 4; k++) cmd_plane(k, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
        cmd_plane(4, 1, 1, 200, 21'h138000, 0, 1216 - 32, 684 - 32, 32, 32, 32);
        cmd_mark(32'h0000_5678);
        reg_wr(8'h10, 32'h2);                 // 50 Гц, 95 %
        flush_cmds();
        wait_mark(32'h0000_5678);
        check_mem("B", FB, 608, 1216, 684);
        exp_base = FB; exp_stride = 608; exp_x0 = 32; exp_y0 = 18; exp_w = 1216; exp_h = 684;
        check_timing("50 Гц", 1980);
        check_frame("50 Гц, 95 %");

        // ---- итог ----
        reg_rd(8'h02, v);
        if (v[8]) err("строки не успевали подкачаться (underrun)");
        reg_rd(8'h0A, v);
        $display("  underrun: %0d строк", v);
        reg_rd(8'h05, v);
        $display("  кадров выведено: %0d", v);
        $display("  SDRAM: ACTIVE %0d, READ %0d, WRITE %0d, REFRESH %0d, наибольший интервал регенерации %0.2f мкс, нарушений %0d (из них при подборе %0d)",
                 sdram.n_act, sdram.n_rd, sdram.n_wr, sdram.n_ref, sdram.max_refi / 1000.0, sdram.errors, sd_err_train);
        if (sdram.errors != sd_err_train) err("модель SDRAM нашла нарушения протокола после подбора");
        $display("ошибок: %0d", errors);
        if (errors == 0) $display("ТЕСТ ПРОЙДЕН");
        $finish;
    end

    // предел времени
    initial begin
        #600_000_000;
        err("предел времени стенда");
        $display("ошибок: %0d", errors);
        $finish;
    end
endmodule
