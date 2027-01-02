// SPDX-License-Identifier: Apache-2.0
//
// Стенд распаковщика UPLOAD4 (rtl/os_unpack4.sv): блоки 4×4 → точки RGB565 со сглаживанием швов и зерном.
//
// КАК ПРОВЕРЯЕМ. Стенд сам считает ту же картинку простыми циклами, без конвейера: раскрывает блоки,
// сглаживает швы между рядами блоков, затем между блоками в строке, прибавляет зерно и округляет.
// Распаковщик должен выдать ровно те же слова. Входные слова приходят с паузами, выходные забираются с
// паузами: конвейер обязан останавливаться и не терять точек. Проверяются все три силы сглаживания,
// узкие и широкие картинки, одна полоса и много, обрыв команды посередине.
//
// Картинки двух родов: случайные блоки (швов мало, много резких границ) и плавные переходы (соседние
// блоки похожи — сглаживание срабатывает почти на каждом шве). Сколько раз сработало, стенд печатает:
// ноль означал бы, что проверка ничего не проверяет.
//
// Запуск: sh tang/scripts/run_unpack4_sim.sh
`timescale 1ns / 1ps
module tb_unpack4;
    localparam int WMAX = 640, HMAX = 64;
    reg clk = 1'b0;
    always #8 clk = ~clk;

    reg         rst_n = 1'b0, abort = 1'b0, start = 1'b0;
    reg  [1:0]  look = 2'd0;
    reg  [7:0]  columns = 8'd0;
    reg  [9:0]  groups = 10'd0;
    reg         in_valid = 1'b0;
    reg  [31:0] in_word = 32'd0;
    wire        in_take, out_valid;
    wire [31:0] out_word;
    reg         out_take = 1'b0;

    os_unpack4 dut (.clk(clk), .rst_n(rst_n), .abort(abort), .start(start), .look(look), .columns(columns),
        .groups(groups), .in_valid(in_valid), .in_word(in_word), .in_take(in_take),
        .out_valid(out_valid), .out_word(out_word), .out_take(out_take));

    // Узел сглаживания один: точке шва между полосами и точке строки нельзя прийти в него в одном такте
    integer clash = 0;
    always @(posedge clk) if (dut.step && dut.val[4] && dut.vflat[4] && dut.val[9]) clash = clash + 1;

    // ---- слова команды и готовая картинка ----
    reg [31:0] words [0:2 * (WMAX / 4) * (HMAX / 4) - 1];
    reg [31:0] want  [0:WMAX / 2 * HMAX - 1];
    // цвета точек до сглаживания, после первого и после второго шага; канал: 0 зелёный, 1 красный, 2 синий
    integer p0 [0:WMAX * HMAX * 3 - 1];
    integer p1 [0:WMAX * HMAX * 3 - 1];
    integer p2 [0:WMAX * HMAX * 3 - 1];
    integer w, h, errors = 0, joined = 0, seams = 0, seed_rnd = 32'h1234;
    reg [15:0] seed = 16'hACE1;             // начало зерна: тот же сдвиговый регистр, что в распаковщике

    function automatic integer at(input integer x, y, c); at = (y * w + x) * 3 + c; endfunction
    function automatic integer lane(input [15:0] z, input integer c);
        lane = c == 0 ? z[10:5] : c == 1 ? z[15:11] : z[4:0];
    endfunction

    task automatic model;
        integer x, y, c, i, j, a, b, n, lo, hi, limit, dir, grain;
        reg [31:0] e, m;
        reg [15:0] z;
        reg [7:0]  two;
        begin
            limit = look[1] ? 0 : look[0] ? 10 : 36;
            for (y = 0; y < h; y = y + 1) for (x = 0; x < w; x = x + 1) begin
                e = words[((y / 4) * (w / 4) + x / 4) * 2];
                m = words[((y / 4) * (w / 4) + x / 4) * 2 + 1];
                i = (m >> (((y % 4) * 4 + x % 4) * 2)) & 3;
                for (c = 0; c < 3; c = c + 1) begin
                    a = lane(e[15:0], c); b = lane(e[31:16], c);
                    p0[at(x, y, c)] = i == 0 ? 8 * a : i == 1 ? 5 * a + 3 * b : i == 2 ? 3 * a + 5 * b : 8 * b;
                end
            end
            // швы между рядами блоков: ряд 0 смотрит вверх, ряд 3 — вниз
            for (y = 0; y < h; y = y + 1) for (x = 0; x < w; x = x + 1) begin
                dir = y % 4 == 0 && y > 0 ? -1 : y % 4 == 3 && y < h - 1 ? 1 : 0;
                lo = 9999; hi = -1;
                if (dir != 0) for (j = -1; j < 3; j = j + 1) begin
                    n = p0[at(x, y + dir * j, 0)]; if (n < lo) lo = n; if (n > hi) hi = n;
                end
                for (c = 0; c < 3; c = c + 1)
                    p1[at(x, y, c)] = dir != 0 && hi - lo < limit ? (6 * p0[at(x, y - dir, c)] + 5 * p0[at(x, y, c)]
                        + 4 * p0[at(x, y + dir, c)] + p0[at(x, y + 2 * dir, c)] + 8) / 16 : p0[at(x, y, c)];
                if (dir != 0) begin seams = seams + 1; if (hi - lo < limit) joined = joined + 1; end
            end
            // швы между блоками в строке
            for (y = 0; y < h; y = y + 1) for (x = 0; x < w; x = x + 1) begin
                dir = x % 4 == 0 && x > 0 ? -1 : x % 4 == 3 && x < w - 1 ? 1 : 0;
                lo = 9999; hi = -1;
                if (dir != 0) for (j = -1; j < 3; j = j + 1) begin
                    n = p1[at(x + dir * j, y, 0)]; if (n < lo) lo = n; if (n > hi) hi = n;
                end
                for (c = 0; c < 3; c = c + 1)
                    p2[at(x, y, c)] = dir != 0 && hi - lo < limit ? (6 * p1[at(x - dir, y, c)] + 5 * p1[at(x, y, c)]
                        + 4 * p1[at(x + dir, y, c)] + p1[at(x + 2 * dir, y, c)] + 8) / 16 : p1[at(x, y, c)];
                if (dir != 0) begin seams = seams + 1; if (hi - lo < limit) joined = joined + 1; end
            end
            // зерно и округление
            seed = (seed >> 1) ^ (seed[0] ? 16'hB400 : 16'h0);
            for (y = 0; y < h; y = y + 1) for (x = 0; x < w; x = x + 1) begin
                two = table_at(6'(seed[10:5] + y), 5'(seed[4:0] + x / 2));
                n = x % 2 ? two[7:4] : two[3:0];
                grain = look[1] ? 4 : look[0] ? (n >= 8 ? 4 : 3) : n / 2;
                z = {5'((p2[at(x, y, 1)] + grain) / 8), 6'((p2[at(x, y, 0)] + grain) / 8), 5'((p2[at(x, y, 2)] + grain) / 8)};
                if (x % 2) want[(y * w + x) / 2][31:16] = z; else want[(y * w + x) / 2][15:0] = z;
            end
        end
    endtask

    // таблица зерна — та же, что внутри распаковщика: второй экземпляр, прочитанный заранее
    reg  [10:0] ta = 11'd0;
    wire [7:0]  tq;
    reg  [7:0]  grains [0:2047];
    vp_noise_rom copy (.clk(clk), .addr(ta), .q(tq));
    function automatic [7:0] table_at(input [5:0] y, input [4:0] x); table_at = grains[{y, x}]; endfunction

    // ---- картинка ----
    task automatic paint(input integer kind);
        integer i, x, y, g;
        reg [15:0] a, b;
        begin
            for (i = 0; i < (w / 4) * (h / 4); i = i + 1) begin
                x = i % (w / 4); y = i / (w / 4);
                if (kind == 0) begin
                    a = $random(seed_rnd); b = $random(seed_rnd);
                end else begin
                    g = (x + y * 2 + ($random(seed_rnd) & 1)) % 62;       // плавный переход с мелким дрожанием
                    a = {5'(g / 2), 6'(g), 5'(31 - g / 2)};
                    b = {5'(g / 2), 6'(g + 1), 5'(31 - g / 2)};
                end
                words[2 * i] = {b, a};
                words[2 * i + 1] = $random(seed_rnd);
            end
        end
    endtask

    // ---- подача и приём ----
    integer sent, got, clocks, wrong;
    task automatic run(input integer ww, hh, kind, input [1:0] how, input integer slow, input integer stop_at);
        integer total;
        begin
            w = ww; h = hh; look = how; columns = ww / 4; groups = hh / 4;
            paint(kind); model();
            total = w * h / 2; sent = 0; got = 0; clocks = 0; wrong = 0;
            @(negedge clk); start = 1'b1;
            @(negedge clk); start = 1'b0;
            while (got < total && clocks < 40 * total + 2000 && !(stop_at > 0 && got >= stop_at)) begin
                in_valid = sent < w / 4 * (h / 4) * 2 && (slow == 0 || ($random(seed_rnd) & 3) != 0);
                in_word  = in_valid ? words[sent] : 32'hDEAD_BEEF;
                out_take = 1'b0;
                #1 out_take = out_valid && (slow == 0 || ($random(seed_rnd) & 1));
                #1;
                if (out_take) begin
                    if (out_word !== want[got]) begin
                        if (wrong < 4) $display("  слово %0d (x %0d, y %0d): пришло %08h, нужно %08h", got, got * 2 % w, got * 2 / w, out_word, want[got]);
                        wrong = wrong + 1;
                    end
                    got = got + 1;
                end
                if (in_take) sent = sent + 1;
                @(negedge clk); clocks = clocks + 1;
            end
            in_valid = 1'b0; out_take = 1'b0;
            if (stop_at > 0) begin
                abort = 1'b1; @(negedge clk); abort = 1'b0;
                repeat (40) begin @(negedge clk); if (out_valid || in_take) wrong = wrong + 1; end
            end else begin
                if (got != total) begin wrong = wrong + 1; $display("  пришло слов %0d из %0d", got, total); end
                repeat (40) begin @(negedge clk); if (out_valid) wrong = wrong + 1; end
            end
            errors = errors + wrong;
            $write("%0dx%0d, картинка %0d, сила %0d", w, h, kind, how);
            if (slow) $write(", с паузами");
            if (stop_at) $write(", обрыв");
            $display(": слов %0d, тактов на точку %0.2f, неверно %0d", got, 1.0 * clocks / (got * 2), wrong);
        end
    endtask

    integer i, s;
    initial begin
        repeat (4) @(negedge clk);
        rst_n = 1'b1;
        for (i = 0; i < 2048; i = i + 1) begin ta = i; @(negedge clk); grains[i] = tq; end
        for (s = 0; s < 3; s = s + 1) begin
            run(640, 64, 1, s, 0, 0);
            run(640, 32, 0, s, 1, 0);
            run(64, 64, 1, s, 1, 0);
            run(8, 8, 1, s, 1, 0);
            run(4, 4, 0, s, 0, 0);
            run(12, 4, 1, s, 1, 0);
            run(4, 16, 1, s, 1, 0);
        end
        run(320, 32, 1, 2'd0, 1, 700);                 // обрыв посреди картинки, затем новая команда
        run(320, 32, 1, 2'd0, 1, 0);
        run(16, 8, 1, 2'd3, 0, 0);                     // сила 3 — то же, что 2
        $display("швов проверено %0d, сглажено %0d, столкновений в узле %0d", seams, joined, clash);
        if (clash) errors = errors + clash;
        if (joined < 1000) begin errors = errors + 1; $display("ОШИБКА: сглаживание почти не сработало"); end
        if (errors == 0) $display("tb_unpack4: ПРОЙДЕН"); else $display("tb_unpack4: ОШИБКА, неверного %0d", errors);
        $finish;
    end
endmodule
