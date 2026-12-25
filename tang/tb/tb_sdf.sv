// SPDX-License-Identifier: Apache-2.0
//
// Стенд блока круглых фигур rtl/os_sdf.sv (этап 3).
//   1. Случайные фигуры: скруглённые прямоугольники (свои радиусы углов, поворот, рамка), толстые
//      отрезки, кольца, дуги и секторы (угол меньше и больше 180°), края от 1 до 64 точек, обычный
//      и плавный профиль; область — кусок вокруг фигуры, так что часть фигур отсечена. Покрытие
//      каждой точки сверяется с моделью тех же целых формул (tb/sdf_model.svh) — должно совпасть
//      разряд в разряд, — и с идеальным покрытием в вещественных числах: печатается наибольшая
//      разница и сколько точек отличаются больше чем на 2/256.
//   2. Картинка: несколько фигур на сером поле — sdf_demo.pgm (512×288, оттенки серого).
// os_draw забирает покрытия не каждый такт (случайно) — так проверяется FIFO и счёт мест.
// Запуск: scripts/run_sdf_sim.sh. Параметры: +seed=N, +shapes=N.
`timescale 1ns / 1ps

module tb_sdf;
    reg clk = 1'b0;
    always #8.23 clk = ~clk;
    reg rst_n = 1'b0, abort = 1'b0;

    reg         p_we = 1'b0;
    reg  [3:0]  p_wa;
    reg  [31:0] p_wd;
    reg  [3:0]  flags;
    reg         start = 1'b0;
    reg  [11:0] xa, xb, ya, yb;
    wire        c_valid;
    wire [8:0]  c_data;
    wire        c_pop;
    // забирающий — как os_draw, но со случайными паузами: покрытия — в очередь стенда
    reg         pop_en = 1'b0;
    integer     cq [$];
    assign c_pop = c_valid && pop_en;
    always @(posedge clk) begin
        if (c_pop) cq.push_back(integer'(c_data));
        pop_en <= ($urandom % 4) != 0;
    end

    os_sdf dut (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .p_we(p_we), .p_wa(p_wa), .p_wd(p_wd), .i_flags(flags),
        .start(start), .i_xa(xa), .i_xb(xb), .i_ya(ya), .i_yb(yb),
        .c_valid(c_valid), .c_data(c_data), .c_pop(c_pop)
    );

    `include "sdf_model.svh"

    integer errors = 0;
    task automatic err(input string s);
        begin
            errors = errors + 1;
            if (errors <= 20) $display("ОШИБКА: %s", s);
        end
    endtask

    task automatic wp(input integer a, input integer v);
        begin
            @(posedge clk); p_we <= 1'b1; p_wa <= a[3:0]; p_wd <= v;
            @(posedge clk); p_we <= 1'b0;
        end
    endtask

    // параметры модели → в блок
    task automatic load;
        begin
            wp(0, sm_cx); wp(1, sm_cy);
            wp(2, sm_a); wp(3, sm_b); wp(4, sm_c); wp(5, sm_d);
            wp(6, (sm_by << 16) | (sm_bx & 16'hFFFF));
            wp(7, (sm_r[1] << 16) | (sm_r[0] & 16'hFFFF));
            wp(8, (sm_r[3] << 16) | (sm_r[2] & 16'hFFFF));
            wp(9, (sm_tk << 16) | (sm_kw & 16'hFFFF));
            flags = {sm_gauss, sm_reflex, sm_wedge, sm_ring};
        end
    endtask

    real    worst, worst_g;                // наибольшая разница: обычный край и плавный профиль
    integer over2, npix;
    integer canvas [0:511][0:287];
    bit     paint;                       // покрытия — на картинку
    integer pcol, palpha;

    // область [x0, x1) × [y0, y1): пуск, сбор покрытий, сверка
    task automatic run_area(input integer x0, input integer x1, input integer y0, input integer y1);
        integer x, y, got, want;
        real    id, df;
        begin
            @(posedge clk);
            xa <= x0; xb <= x1; ya <= y0; yb <= y1; start <= 1'b1;
            @(posedge clk); start <= 1'b0;
            for (y = y0; y < y1; y = y + 1)
                for (x = x0; x < x1; x = x + 1) begin
                    while (cq.size() == 0) @(posedge clk);
                    got = cq.pop_front();
                    want = sm_cov(x, y);
                    if (got != want)
                        err($sformatf("точка (%0d,%0d): блок %0d, модель %0d", x, y, got, want));
                    id = sm_ideal(x, y);
                    df = got - id; if (df < 0) df = -df;
                    if (sm_gauss) begin
                        if (df > worst_g) worst_g = df;
                    end else begin
                        if (df > worst) worst = df;
                        if (df > 2.0) over2 = over2 + 1;
                    end
                    npix = npix + 1;
                    if (paint && x >= 0 && x < 512 && y >= 0 && y < 288)
                        canvas[x][y] = (canvas[x][y] * (65536 - got * palpha) + pcol * got * palpha + 32768) / 65536;
                end
            repeat (40) @(posedge clk);
            if (c_valid || cq.size() != 0) err("лишние покрытия после области");
        end
    endtask

    function automatic integer rnd(input integer lo, input integer hi);
        rnd = lo + $urandom % (hi - lo + 1);
    endfunction


    integer seed, shapes, i, cx0, cy0, ext, fd;
    initial begin
        if (!$value$plusargs("seed=%d", seed)) seed = 1;
        if (!$value$plusargs("shapes=%d", shapes)) shapes = 300;
        void'($urandom(seed));
        sm_load_tables;
        worst = 0; worst_g = 0; over2 = 0; npix = 0; paint = 0;
        repeat (5) @(posedge clk);
        rst_n = 1'b1;
        repeat (5) @(posedge clk);

        // ---- 1. случайные фигуры ----
        for (i = 0; i < shapes; i = i + 1) begin
            cx0 = rnd(100, 1900); cy0 = rnd(100, 1900);
            sm_cx = cx0 * 256 + rnd(0, 255);
            sm_cy = cy0 * 256 + rnd(0, 255);
            sm_rnd_shape(i % 3 == 0 ? 120 : 24);
            load;
            ext = rnd(10, 40);                       // область не пустая: ширина не меньше 4
            run_area(cx0 - ext + rnd(-8, 8), cx0 + ext + rnd(-8, 8),
                     cy0 - ext + rnd(-8, 8), cy0 + ext + rnd(-8, 8));
        end
        $display("  случайные фигуры: %0d, точек %0d, расхождений с моделью %0d", shapes, npix, errors);
        $display("  против точной фигуры: наибольшая разница %0.2f из 256, больше 2/256 — %0d точек", worst, over2);
        $display("  то же с плавным профилем (наклон профиля до 2, ошибка вдвое больше): %0.2f из 256", worst_g);

        // ---- 2. картинка ----
        for (int x = 0; x < 512; x++) for (int y = 0; y < 288; y++) canvas[x][y] = 40;
        paint = 1;
        // окно с тенью: тень (мягкий край 24, плавный профиль), окно, рамка
        sm_ring = 0; sm_wedge = 0; sm_reflex = 0; sm_a = 65536; sm_b = 0; sm_c = 0; sm_d = 65536;
        sm_tk = 0;
        sm_cx = 150 * 256; sm_cy = 150 * 256 + 128; sm_bx = 100 * 16; sm_by = 80 * 16;
        for (int k = 0; k < 4; k++) sm_r[k] = 16 * 16;
        sm_kw = 65536 / 24; sm_gauss = 1; pcol = 0; palpha = 200;
        load; run_area(30, 270, 50, 260);
        sm_cy = 140 * 256; sm_kw = 0; sm_gauss = 0; pcol = 220; palpha = 256;
        load; run_area(48, 252, 58, 222);
        sm_tk = 2 * 16; pcol = 90;
        load; run_area(48, 252, 58, 222);
        // круг, кольцо, дуга, сектор
        sm_ring = 1; sm_tk = 0; pcol = 255;
        sm_cx = 330 * 256 + 77; sm_cy = 70 * 256 + 30;
        for (int k = 0; k < 4; k++) sm_r[k] = 40 * 16;
        sm_bx = 40 * 16; sm_by = 40 * 16;
        load; run_area(285, 375, 25, 115);
        sm_cx = 440 * 256; sm_cy = 70 * 256; sm_tk = 8 * 16; pcol = 160;
        load; run_area(395, 485, 25, 115);
        sm_wedge = 1; sm_reflex = 0; sm_cx = 330 * 256; sm_cy = 190 * 256; sm_tk = 6 * 16; pcol = 230;
        sm_a = $rtoi(-$sin(-1.5708 + 1.2) * 65536); sm_b = $rtoi($cos(-1.5708 + 1.2) * 65536);
        sm_c = $rtoi($sin(-1.5708 - 1.2) * 65536);  sm_d = $rtoi(-$cos(-1.5708 - 1.2) * 65536);
        load; run_area(285, 375, 145, 235);
        sm_reflex = 1; sm_cx = 440 * 256; sm_tk = 0; pcol = 120;
        sm_a = $rtoi(-$sin(0.4 + 2.4) * 65536); sm_b = $rtoi($cos(0.4 + 2.4) * 65536);
        sm_c = $rtoi($sin(0.4 - 2.4) * 65536);  sm_d = $rtoi(-$cos(0.4 - 2.4) * 65536);
        load; run_area(395, 485, 145, 235);
        // толстые отрезки разной толщины и под разными углами
        sm_ring = 0; sm_wedge = 0; sm_reflex = 0; pcol = 250;
        for (int k = 0; k < 6; k++) begin
            real ph;
            ph = 0.3 + k * 0.45;
            sm_a = $rtoi($cos(ph) * 65536); sm_b = $rtoi($sin(ph) * 65536); sm_c = -sm_b; sm_d = sm_a;
            sm_cx = (60 + k * 75) * 256; sm_cy = 268 * 256;
            sm_by = 4 + k * 6; sm_bx = sm_by + 14 * 16;
            for (int j = 0; j < 4; j++) sm_r[j] = (k % 2) ? sm_by : 0;
            load; run_area(60 + k * 75 - 24, 60 + k * 75 + 24, 248, 288);
        end
        fd = $fopen("sdf_demo.pgm", "wb");
        $fwrite(fd, "P5\n512 288\n255\n");
        for (int y = 0; y < 288; y++) for (int x = 0; x < 512; x++) $fwrite(fd, "%c", canvas[x][y][7:0]);
        $fclose(fd);
        $display("  картинка: sdf_demo.pgm");

        $display("ошибок: %0d", errors);
        if (errors == 0) $display("ТЕСТ ПРОЙДЕН"); else $display("ТЕСТ НЕ ПРОЙДЕН");
        $finish;
    end
endmodule
