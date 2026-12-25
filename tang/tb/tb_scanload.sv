`timescale 1ns/1ps
//
// Стенд вывода ядра ОС под нагрузкой ускорителя (18.12.2026, после демы OS2D на плате: журнал ESP —
// ~25 строк underrun на кадр, на видео картинка ниже какой-то строки съезжала на 4–6 строк).
//
// Весь os_top с моделью SDRAM, LINK — как у ESP. Три плоскости ARGB8888, как у демы OS2D, на
// одних и тех же строках: окно 280×220, часы 160×160, указатель 22×28 — с кадром это до 1 102
// слов на строку. Ускоритель всё это время занят тем же, что в кадре демы: заливка поля окна
// 236×148 ARGB8888, копирование циферблата 160×160 ARGB8888, заливка полосы кадра. Стенд считает
// строки, которые не успели подкачаться (underrun), и где они; и сколько работы успел ускоритель.
//
// Итог: «ТЕСТ ПРОЙДЕН» — ни одной строки underrun за кадр нагрузки (каждая строка подкачана раз).
// Запуск: sh tang/scripts/run_load_sim.sh
//
module tb_scanload;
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
    // Поверхности любого формата, заливка, копирование, плоскости
    // ------------------------------------------------------------------
    task automatic cmd_surf(input integer n, input [20:0] b, input integer fmt, input integer s,
                            input integer w, input integer h);
        begin put(32'h0300_0000 | n); put({11'd0, b}); put((fmt << 16) | s); put({h[15:0], w[15:0]}); end
    endtask
    task automatic cmd_target(input integer n); put(32'h0100_0000 | n); endtask
    task automatic cmd_source(input integer n); put(32'h0200_0000 | n); endtask
    task automatic cmd_fill(input [31:0] c, input integer x, input integer y, input integer w, input integer h);
        begin put(32'h1000_0000); put(c); put({y[15:0], x[15:0]}); put({h[15:0], w[15:0]}); end
    endtask
    task automatic cmd_copy(input integer sx, input integer sy, input integer dx, input integer dy,
                            input integer w, input integer h);
        begin put(32'h1100_0000); put({sy[15:0], sx[15:0]}); put({dy[15:0], dx[15:0]}); put({h[15:0], w[15:0]}); end
    endtask
    task automatic cmd_mark(input [31:0] m);
        begin put(32'h2100_0000); put(m); end
    endtask
    task automatic cmd_plane(input integer k, input integer op, input [20:0] st, input integer dx,
                             input integer dy, input integer w, input integer h, input integer sd);
        reg [9:0]  y10, h10;
        reg [10:0] x11, w11;
        begin
            y10 = dy; h10 = h; x11 = dx; w11 = w;
            put(32'h2200_0000 | (op << 16) | (1 << 9) | (1 << 8) | k);     // включена, ARGB8888
            put({11'd0, st});
            put({6'd0, y10, 5'd0, x11});
            put({6'd0, h10, 5'd0, w11});
            put(sd);
        end
    endtask

    integer ly_seed = 7;
    function automatic [31:0] ly_rnd;
        begin ly_seed = ly_seed * 1103515245 + 12345; ly_rnd = ly_seed; end
    endfunction
    task automatic fill_argb(input [20:0] b, input integer sd, input integer h);
        integer x, y;
        begin
            for (y = 0; y < h; y = y + 1)
                for (x = 0; x < sd; x = x + 1) sdram.mem[b + y * sd + x] = ly_rnd() | 32'hFF00_0000;
        end
    endtask

    // ------------------------------------------------------------------
    // Счёт underrun: строка, которую просили подкачать, когда прошлая ещё шла
    // ------------------------------------------------------------------
    integer und_n = 0, und_from = 0, und_to = 0;
    bit     counting = 1'b0;
    integer und_line [0:63];
    always @(posedge dut.core.clk_mem) begin
        if (counting && dut.core.scan_underrun) begin
            if (und_n < 64) und_line[und_n] = dut.core.scan.fl_line;
            und_n = und_n + 1;
        end
    end

    // Время подкачки строки: от просьбы (fl_ev) до конца подкачки (автомат снова свободен и
    // ничего не ждёт) — наибольшее и среднее, в тактах clk_mem. Бюджет — строка: 1 350 тактов при 60 Гц.
    real    ln_t0 = 0.0, ln_max = 0.0, ln_sum = 0.0;
    integer ln_n = 0, ln_maxl = 0;
    bit     ln_on = 1'b0;
    localparam real TMEM = 1.0e3 / 60.75;          // такт clk_mem, нс
    always @(posedge dut.core.clk_mem) begin
        if (dut.core.scan.fl_ev) begin
            if (!ln_on) ln_t0 = $realtime;
            ln_on = 1'b1;
        end else if (ln_on && dut.core.scan.sst == 0 && !dut.core.scan.pend_v) begin
            ln_on = 1'b0;
            if (counting) begin
                ln_n   = ln_n + 1;
                ln_sum = ln_sum + ($realtime - ln_t0);
                if ($realtime - ln_t0 > ln_max) begin ln_max = $realtime - ln_t0; ln_maxl = dut.core.scan.fl_line; end
            end
        end
    end

    // память: кадр 0…460 799; буферы плоскостей и рабочие поверхности — выше
    localparam [20:0] WIN0 = 21'h080000, WIN1 = 21'h090000, CLK0 = 21'h0A0000, FACE = 21'h0B0000,
                      PTR  = 21'h0C0000;
    localparam int    ITER_WORDS = 40;
    real    t0, t_load, frame_ns;
    integer it, i, t, done;
    reg [31:0] v, f0, f1;

    initial begin
        $display("=== вывод ядра ОС под нагрузкой ускорителя: три плоскости ARGB8888 и заливки/копирования");
        t = 0;
        do begin #10000; reg_rd(8'h02, v); t = t + 1; end while (v[0] !== 1'b1 && t < 400);
        if (v[0] !== 1'b1) begin err("SDRAM не готова"); $finish; end
        reg_wr(8'h10, 32'h1);                 // 60 Гц, 100 %
        reg_wr(8'h11, 32'h2);                 // снять признаки

        // буферы плоскостей — прямо в память модели (их рисование здесь не проверяется)
        fill_argb(WIN0, 280, 220);
        fill_argb(CLK0, 160, 160);
        fill_argb(FACE, 160, 160);
        fill_argb(PTR, 24, 28);
        cmd_surf(0, 21'd0, 0, 640, 1280, 720);
        cmd_surf(16, CLK0, 1, 160, 160, 160);
        cmd_surf(17, FACE, 1, 160, 160, 160);
        cmd_surf(20, WIN1, 1, 280, 280, 220);
        // как у демы: окно, часы, указатель — строки 170…197 у всех трёх
        cmd_plane(0, 255, WIN0, 900, 100, 280, 220, 280);
        cmd_plane(1, 255, CLK0, 1000, 150, 160, 160, 160);
        cmd_plane(4, 255, PTR, 1050, 170, 22, 28, 24);
        cmd_mark(32'h0000_0001);
        flush_cmds();
        wait_mark(32'h0000_0001);
        // плоскости уже стоят: PLANE ждал гашения. Счёт — сразу, ровно кадр с запасом: за кадр
        // подкачивается каждая строка, с какой бы ни начать
        frame_ns = 1650.0 * 750.0 * 1000.0 / 74.25;       // кадр 60 Гц, нс
        $display("  плоскости включены; нагрузка — %0.2f кадра", 1.05);
        $fflush;
        counting = 1'b1;
        t0 = $realtime;
        it = 0;
        // нагрузка: очередь ядра всё время полна (пачки по 4 круга), счёт — ровно полтора кадра
        while ($realtime - t0 < 1.05 * frame_ns) begin
            for (i = 0; i < 4; i = i + 1) begin
                cmd_target(20);
                cmd_fill(32'hFFF4F5F8, 20, 44, 236, 148);       // поле окна шестерён
                cmd_target(16);
                cmd_source(17);
                cmd_copy(0, 0, 0, 0, 160, 160);                 // циферблат
                cmd_target(0);
                cmd_fill(32'h0000_3A45, 840, 696, 440, 24);     // полоса кадра под строку счётчиков
                cmd_mark(32'h0000_1000 + it);
                it = it + 1;
            end
            flush_cmds();
        end
        t_load = $realtime - t0;
        counting = 1'b0;
        reg_rd(8'h03, v);
        done = v >= 32'h1000 ? v - 32'h1000 + 1 : 0;

        $display("  ускоритель за %0.2f мс: %0d кругов (заливка 236×148 ARGB + копирование 160×160 ARGB + заливка 440×24) — %0.3f мс на круг",
                 t_load / 1.0e6, done, done > 0 ? t_load / 1.0e6 / done : 0.0);
        $display("  underrun: %0d строк (%0.1f на кадр)", und_n, und_n * frame_ns / t_load);
        for (i = 0; i < und_n && i < 64; i = i + 1) $write(" %0d", und_line[i]);
        if (und_n > 0) $display("");
        if (ln_n > 0)
            $display("  подкачка строки: наибольшая %0.0f тактов clk_mem (строка %0d), средняя %0.0f; бюджет 1350",
                     ln_max / TMEM, ln_maxl, ln_sum / ln_n / TMEM);
        if (done == 0) err("ускоритель не закончил ни одного круга");
        reg_rd(8'h0A, v);
        $display("  регистр UNDERRUN: %0d", v);
        reg_rd(8'h02, v);
        if (v[3]) err("STATUS: ошибка команды");
        if (v[4]) err("STATUS: очередь переполнялась");
        if (und_n != 0) err("строки не успевали подкачаться (underrun)");
        $display("  SDRAM: нарушений %0d", sdram.errors);
        $display("ошибок: %0d", errors);
        if (errors == 0) $display("ТЕСТ ПРОЙДЕН");
        $finish;
    end

    // ход прогона — раз в 2 мс (вывод симулятора иначе копится до конца)
    initial forever begin
        #2_000_000;
        $display("  … %0.0f мс: underrun %0d, строк подкачано %0d", $realtime / 1.0e6, und_n, ln_n);
        $fflush;
    end

    initial begin
        #200_000_000;
        err("предел времени стенда");
        $display("ошибок: %0d", errors);
        $finish;
    end
endmodule
