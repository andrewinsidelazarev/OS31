`timescale 1ns/1ps
//
// Стенд блока контуров os_path (этап 4, GPU2D.md). Стенд играет роль библиотеки рисования S31:
// строит случайные контуры, режет их по плиткам 64×16 (tb/path_model.svh, pt_cut) и подаёт
// плитки полосами, как команда TILE, — со случайной видимой частью и паузами; покрытие забирает
// со случайными паузами, как os_draw.
//
// ЧТО ПРОВЕРЯЕТСЯ
//   1. Каждое покрытие совпадает с целочисленной моделью (pm_* — та же арифметика, что в RTL):
//      число и порядок точек, значения разряд в разряд. Куски внутри плитки — в случайном
//      порядке, с лишними горизонтальными и нулевыми кусками.
//   2. Модель против ТОЧНОЙ площади (тот же контур, вещественные числа): наибольшая разница по
//      всем точкам, отдельно nonzero и even-odd. Это и есть точность блока.
//   3. Контуры: многоугольники (и с самопересечением), звёзды, «круги» из 64 отрезков, тонкие
//      клинья, прямоугольники с краями на границах точек и плиток, крошечные (внутри точки),
//      пары с одинаковым и встречным обходом, вершины на границах плиток.
//   4. Сброс (abort) посреди плиток: после очистки блок чист, следующий контур — верный.
//   5. Плохой ввод (+bad=N полос, 18.12.2026) — то, что может прислать ошибочная программа: точки за
//      плиткой (до 32767 × 8191), почти горизонтальные и почти вертикальные куски (насыщение
//      наклонов), концы на границах ячеек ±1, незамкнутые наборы кусков, полоса без флага «новая
//      полоса». Только сверка с моделью: у такого ввода нет «точной площади», но поведение блока
//      должно быть тем же, что у модели, — так проверяются предохранители (прижатия накопителей,
//      насыщения, сброс переноса в новой полосе), которые у правильных контуров не срабатывают.
// Картинка path_demo.pgm — покрытие нескольких контуров, как его выдал блок.
//
// Запуск: sh tang/scripts/run_path_sim.sh [+seed=N] [+paths=N] [+bad=N]
//
module tb_path;
    reg clk = 1'b0, rst_n = 1'b0, abort = 1'b0;
    always #8 clk = ~clk;

    reg         s_we = 1'b0, s_end = 1'b0;
    reg  [31:0] s_wd = '0;
    reg  [6:0]  e_xa = '0, e_xb = '0;
    reg  [4:0]  e_ya = '0, e_yb = '0;
    reg         e_draw = 1'b0, e_eo = 1'b0, e_new = 1'b0;
    wire        s_ready, idle, c_valid;
    wire [8:0]  c_data;
    reg         pop_en = 1'b0;
    wire        c_pop = c_valid && pop_en;

    os_path dut (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .s_we(s_we), .s_wd(s_wd), .s_end(s_end),
        .e_xa(e_xa), .e_xb(e_xb), .e_ya(e_ya), .e_yb(e_yb), .e_draw(e_draw), .e_eo(e_eo), .e_new(e_new),
        .s_ready(s_ready), .idle(idle),
        .c_valid(c_valid), .c_data(c_data), .c_pop(c_pop)
    );

    `include "path_model.svh"

    integer errors = 0;
    int     seed = 1, npaths = 60, nbad = 150;
    bit     exact_on = 1'b1;                // сверять с точной площадью (у плохого ввода — нет)
    task automatic err(input string m);
        errors++;
        if (errors <= 20) $display("ОШИБКА: %s", m);
    endtask
    function automatic int rnd(input int lo, input int hi);
        return lo + int'($urandom % (hi - lo + 1));
    endfunction

    // ожидаемые покрытия и места точек (для картинки)
    int exp_q[$];
    int pos_q[$];
    bit gate = 1'b1;                       // при abort ожидания снимаются
    bit img_on = 1'b1;                     // покрытия — в картинку (только первые контуры)
    int img [0:255][0:511];
    longint pops = 0;
    int     ck_e, ck_p;
    always @(posedge clk) begin
        pop_en <= ($urandom % 100) < 75;
        if (c_pop && gate) begin
            pops++;
            if (exp_q.size() == 0) err("лишнее покрытие");
            else begin
                ck_e = exp_q.pop_front(); ck_p = pos_q.pop_front();
                if (c_data !== 9'(ck_e)) err($sformatf("покрытие %0d, модель %0d (точка %0d,%0d)", c_data, ck_e, ck_p % 4096, ck_p / 4096));
                if (img_on && ck_p >= 0 && ck_p / 4096 < 256 && ck_p % 4096 < 512 && c_data > img[ck_p / 4096][ck_p % 4096])
                    img[ck_p / 4096][ck_p % 4096] = c_data;
            end
        end
    end

    // ---------------- подача плиток ----------------
    // Сигналы стенда меняются через 1 нс после фронта (когда блок уже обновил свои регистры), блок
    // берёт их следующим фронтом.
    task automatic put_word(input [31:0] w);
        #1;
        while (!s_ready || ($urandom % 100) < 10) begin @(posedge clk); #1; end
        s_we = 1'b1; s_wd = w;
        @(posedge clk); #1;
        s_we = 1'b0;
    endtask

    // Плитка: куски pieces (уже в координатах плитки), видимая часть и флаги. Модель — до конца плитки.
    real worst_nz = 0.0, worst_eo = 0.0;
    longint cmp_pts = 0, bad_pts = 0;
    // куски плитки — в tq (очереди внутри задач Icarus 13 не держит)
    pt_piece_t tq[$];
    task automatic put_tile(input int tx, input int ty, input bit eo, input bit nw,
                            input int mode);
        int xa, xb, ya, yb;
        bit draw;
        for (int i = tq.size() - 1; i > 0; i--) begin           // случайный порядок кусков
            int j;
            pt_piece_t t;
            j = rnd(0, i); t = tq[i]; tq[i] = tq[j]; tq[j] = t;
        end
        // лишние куски: горизонтальный и нулевой
        if (($urandom % 4) == 0) begin int b; b = rnd(0, 4096); tq.push_back(pt_mk(tx, ty, rnd(0, 16384), b, rnd(0, 16384), b)); end
        if (($urandom % 4) == 0) begin int a, b; a = rnd(0, 16384); b = rnd(0, 4096); tq.push_back(pt_mk(tx, ty, a, b, a, b)); end
        // видимая часть
        draw = 1'b1; xa = 0; xb = 64; ya = 0; yb = 16;
        if (mode == 1) begin xa = rnd(0, 62); xb = rnd(xa + 1, 64); ya = rnd(0, 14); yb = rnd(ya + 1, 16); end
        else if (mode == 2) draw = 1'b0;
        foreach (tq[i]) begin
            put_word({3'd0, 13'(pc_y0(tq[i])), 1'b0, 15'(pc_x0(tq[i]))});
            put_word({3'd0, 13'(pc_y1(tq[i])), 1'b0, 15'(pc_x1(tq[i]))});
            pm_seg(pc_x0(tq[i]), pc_y0(tq[i]), pc_x1(tq[i]), pc_y1(tq[i]));
        end
        // модель: покрытия видимой части и места точек
        pm_out.delete();
        pm_resolve(xa, xb, ya, yb, draw, eo, nw);
        foreach (pm_out[i]) exp_q.push_back(pm_out[i]);
        if (draw) for (int y = ya; y < yb; y++) for (int x = xa; x < xb; x++) begin
            int ax, ay, k;
            real e, d;
            ax = tx * 64 + x - pt_ox; ay = ty * 16 + y - pt_oy;
            pos_q.push_back(ax >= 0 && ay >= 0 ? ay * 4096 + ax : -1);
            // против точной площади
            if (exact_on && ax >= 0 && ax < PT_W && ay >= 0 && ay < PT_H) begin
                k = pm_out[(y - ya) * (xb - xa) + (x - xa)];
                e = pt_v[ay][ax] * 256.0;
                d = k > e ? k - e : e - k;
                cmp_pts++;
                if (d > 2.0) bad_pts++;
                if (eo) begin if (d > worst_eo) worst_eo = d; end
                else    begin if (d > worst_nz) worst_nz = d; end
            end
        end
        #1;
        while (!s_ready) begin @(posedge clk); #1; end
        s_end = 1'b1; e_xa = 7'(xa); e_xb = 7'(xb); e_ya = 5'(ya); e_yb = 5'(yb);
        e_draw = draw; e_eo = eo; e_new = nw;
        @(posedge clk); #1;
        s_end = 1'b0;
    endtask

    // ---------------- контуры ----------------
    typedef logic [63:0] pt_t;                       // точка {x, y}
    function automatic pt_t P(input int x, input int y); return {x, y}; endfunction
    function automatic int qx(input pt_t p); return p[63:32]; endfunction
    function automatic int qy(input pt_t p); return p[31:0];  endfunction
    pt_t poly[$];                                   // текущий контур (замкнутый), 1/256 точки
    pt_t all_seg[$];                                // все отрезки пути: пары точек

    task automatic add_poly;                        // замкнуть и добавить отрезки
        for (int i = 0; i < poly.size(); i++) begin
            all_seg.push_back(poly[i]);
            all_seg.push_back(poly[(i + 1) % poly.size()]);
        end
        poly.delete();
    endtask

    // случайный контур в рамке [bx0, bx0 + bw) × [by0, by0 + bh) точек
    task automatic make_shape(input int kind, input int bx0, input int by0, input int bw, input int bh);
        real cx, cy, rx, ry, a0, a;
        int n;
        cx = (bx0 + bw / 2.0) * 256.0; cy = (by0 + bh / 2.0) * 256.0;
        rx = bw * 128.0 * (0.4 + ($urandom % 60) / 100.0); ry = bh * 128.0 * (0.4 + ($urandom % 60) / 100.0);
        a0 = ($urandom % 6283) / 1000.0;
        case (kind)
        0: begin                                     // случайный многоугольник (может пересекать себя)
            n = rnd(3, 12);
            repeat (n) poly.push_back(P(rnd(bx0 * 256, (bx0 + bw) * 256), rnd(by0 * 256, (by0 + bh) * 256)));
            add_poly();
        end
        1: begin                                     // звезда
            n = rnd(5, 9);
            for (int i = 0; i < 2 * n; i++) begin
                a = a0 + 3.14159265 * i / n;
                poly.push_back(P(int'(cx + (i % 2 ? 0.45 : 1.0) * rx * $cos(a)),
                                 int'(cy + (i % 2 ? 0.45 : 1.0) * ry * $sin(a))));
            end
            add_poly();
        end
        2: begin                                     // «круг» из 64 отрезков, обход в случайную сторону
            for (int i = 0; i < 64; i++) begin
                a = a0 + 6.2831853 * i / 64.0;
                poly.push_back(P(int'(cx + rx * $cos(a)), int'(cy + ry * $sin(a))));
            end
            if ($urandom % 2) for (int i = 0; i < 32; i++) begin   // обход в другую сторону
                pt_t t;
                t = poly[i]; poly[i] = poly[63 - i]; poly[63 - i] = t;
            end
            add_poly();
        end
        3: begin                                     // прямоугольник: края на границах точек или плиток
            int x0, y0, x1, y1;
            x0 = rnd(bx0, bx0 + bw / 2); x1 = rnd(x0 + 1, bx0 + bw);
            y0 = rnd(by0, by0 + bh / 2); y1 = rnd(y0 + 1, by0 + bh);
            if ($urandom % 2) begin x0 = (x0 / 64) * 64; x1 = (x1 / 64) * 64 + 64; end
            if ($urandom % 2) begin y0 = (y0 / 16) * 16; end
            poly.push_back(P(x0 * 256, y0 * 256)); poly.push_back(P(x1 * 256, y0 * 256));
            poly.push_back(P(x1 * 256, y1 * 256)); poly.push_back(P(x0 * 256, y1 * 256));
            add_poly();
        end
        4: begin                                     // тонкий клин
            int x0, y0;
            x0 = rnd(bx0 * 256, (bx0 + bw) * 256); y0 = rnd(by0 * 256, (by0 + bh) * 256);
            poly.push_back(P(x0, y0));
            poly.push_back(P(rnd(bx0 * 256, (bx0 + bw) * 256), rnd(by0 * 256, (by0 + bh) * 256)));
            poly.push_back(P(x0 + rnd(-200, 200), y0 + rnd(-200, 200)));
            add_poly();
        end
        5: begin                                     // крошечный, внутри одной-двух точек
            int x0, y0;
            x0 = rnd(bx0 * 256, (bx0 + bw) * 256); y0 = rnd(by0 * 256, (by0 + bh) * 256);
            repeat (rnd(3, 5)) poly.push_back(P(x0 + rnd(0, 300), y0 + rnd(0, 300)));
            add_poly();
        end
        default: begin                               // вершины на границах плиток
            n = rnd(3, 8);
            repeat (n) poly.push_back(P((bx0 + rnd(0, bw / 64 + 1) * 64) * 256 + (($urandom % 2) ? 0 : rnd(-300, 300)),
                                        (by0 + rnd(0, bh / 16 + 1) * 16) * 256));
            add_poly();
        end
        endcase
    endtask

    // путь all_seg → куски по плиткам → плитки полосами; точная площадь — по тем же кускам
    longint tiles_sent = 0, pieces_sent = 0;
    task automatic draw_path(input bit eo, input bit clipmix);
        int ty0, ty1;
        pt_pieces.delete();
        for (int i = 0; i + 1 < all_seg.size(); i += 2)
            pt_cut(qx(all_seg[i]), qy(all_seg[i]), qx(all_seg[i + 1]), qy(all_seg[i + 1]));
        all_seg.delete();
        // точная площадь
        pt_ref_clear(0, 0);
        foreach (pt_pieces[i])
            pt_ref_seg(pc_x0(pt_pieces[i]) + pc_tx(pt_pieces[i]) * 16384, pc_y0(pt_pieces[i]) + pc_ty(pt_pieces[i]) * 4096,
                       pc_x1(pt_pieces[i]) + pc_tx(pt_pieces[i]) * 16384, pc_y1(pt_pieces[i]) + pc_ty(pt_pieces[i]) * 4096);
        pt_ref_map(eo);
        if (pt_pieces.size() == 0) return;
        ty0 = 1 << 30; ty1 = -(1 << 30);
        foreach (pt_pieces[i]) begin
            if (pc_ty(pt_pieces[i]) < ty0) ty0 = pc_ty(pt_pieces[i]);
            if (pc_ty(pt_pieces[i]) > ty1) ty1 = pc_ty(pt_pieces[i]);
        end
        for (int ty = ty0; ty <= ty1; ty++) begin
            int tx0, tx1;
            tx0 = 1 << 30; tx1 = -(1 << 30);
            foreach (pt_pieces[i]) if (pc_ty(pt_pieces[i]) == ty) begin
                if (pc_tx(pt_pieces[i]) < tx0) tx0 = pc_tx(pt_pieces[i]);
                if (pc_tx(pt_pieces[i]) > tx1) tx1 = pc_tx(pt_pieces[i]);
            end
            if (tx0 > tx1) continue;
            for (int tx = tx0; tx <= tx1; tx++) begin
                int md;
                tq.delete();
                foreach (pt_pieces[i]) if (pc_ty(pt_pieces[i]) == ty && pc_tx(pt_pieces[i]) == tx) tq.push_back(pt_pieces[i]);
                pieces_sent += tq.size();
                md = 0;
                if (clipmix) begin md = rnd(0, 9); md = md < 7 ? 0 : md < 9 ? 1 : 2; end
                put_tile(tx, ty, eo, tx == tx0, md);
                tiles_sent++;
            end
        end
    endtask

    task automatic wait_idle;
        int n;
        n = 0;
        while (!(idle && exp_q.size() == 0)) begin
            @(posedge clk);
            n++;
            if (n > 400000) begin err($sformatf("блок встал: ждёт %0d покрытий", exp_q.size())); return; end
        end
    endtask

    initial begin
        void'($value$plusargs("seed=%d", seed));
        void'($value$plusargs("paths=%d", npaths));
        void'($value$plusargs("bad=%d", nbad));
        void'($urandom(seed));
        for (int y = 0; y < 256; y++) for (int x = 0; x < 512; x++) img[y][x] = 0;
        pm_reset();
        repeat (4) @(posedge clk);
        #1 rst_n = 1'b1;
        @(posedge clk);
        while (!s_ready) @(posedge clk);

        // ---- картинка: несколько контуров разных видов ----
        make_shape(1, 10, 10, 110, 110);                      // звезда
        make_shape(2, 130, 12, 120, 100);                     // «круг»
        draw_path(1'b0, 1'b0);
        make_shape(2, 270, 10, 110, 110);                     // два «круга» внахлёст — even-odd
        make_shape(2, 320, 40, 110, 80);
        draw_path(1'b1, 1'b0);
        make_shape(3, 20, 140, 180, 90);
        draw_path(1'b0, 1'b0);
        make_shape(0, 220, 140, 260, 100);
        draw_path(1'b1, 1'b0);
        wait_idle();
        img_on = 1'b0;
        $display("  картинка: path_demo.pgm");

        // ---- случайные контуры ----
        for (int k = 0; k < npaths; k++) begin
            int kind, n;
            n = rnd(1, 3);
            repeat (n) begin
                int bw, bh;
                kind = rnd(0, 6);
                bw = rnd(4, 300); bh = rnd(4, 150);
                make_shape(kind, rnd(0, 480 - bw), rnd(0, 230 - bh), bw, bh);
            end
            draw_path(rnd(0, 3) == 0, 1'b1);
            if (k % 8 == 7) wait_idle();
        end
        wait_idle();
        $display("  контуры: %0d, плиток %0d, кусков %0d, точек сверено с моделью %0d", npaths, tiles_sent, pieces_sent, pops);
        $display("  против точной площади: точек %0d, наибольшая разница nonzero %.2f, even-odd %.2f из 256; больше 2/256 — %0d точек",
                 cmp_pts, worst_nz, worst_eo, bad_pts);
        if (worst_nz > 2.0 || worst_eo > 2.0) err("разница с точной площадью больше 2/256");

        // ---- плохой ввод: полосы из 1–4 плиток со случайными кусками ----
        exact_on = 1'b0;
        begin
            longint p0;
            p0 = pops;
            for (int k = 0; k < nbad; k++) begin
                int ty, tx0, nt;
                bit eo;
                ty = rnd(0, 13); tx0 = rnd(0, 6); nt = rnd(1, 4); eo = rnd(0, 2) == 0;
                for (int t = 0; t < nt; t++) begin
                    tq.delete();
                    repeat (rnd(0, 7)) begin
                        int x0, y0, x1, y1;
                        case (rnd(0, 5))
                        0: begin x0 = rnd(0, 32767); y0 = rnd(0, 8191); x1 = rnd(0, 32767); y1 = rnd(0, 8191); end
                        1: begin                     // почти горизонтальный, длинный
                            x0 = rnd(0, 16384); y0 = rnd(0, 4095); x1 = rnd(0, 16384); y1 = y0 + rnd(1, 3);
                        end
                        2: begin                     // почти вертикальный, длинный
                            x0 = rnd(0, 16384); y0 = rnd(0, 4096); x1 = x0 + rnd(-2, 2); y1 = rnd(0, 4096);
                            if (x1 < 0) x1 = 0;
                        end
                        3: begin                     // концы на границах ячеек ±1
                            x0 = rnd(0, 64) * 256 + rnd(-1, 1); y0 = rnd(0, 16) * 256 + rnd(-1, 1);
                            x1 = rnd(0, 64) * 256 + rnd(-1, 1); y1 = rnd(0, 16) * 256 + rnd(-1, 1);
                        end
                        4: begin                     // крутой и короткий через угол ячейки
                            x0 = rnd(1, 63) * 256 + rnd(-3, 3); y0 = rnd(1, 15) * 256 + rnd(-3, 3);
                            x1 = x0 + rnd(-600, 600); y1 = y0 + rnd(-600, 600);
                        end
                        default: begin x0 = rnd(0, 16384); y0 = rnd(0, 4096); x1 = rnd(0, 16384); y1 = rnd(0, 4096); end
                        endcase
                        if (x0 < 0) x0 = 0; if (y0 < 0) y0 = 0; if (x1 < 0) x1 = 0; if (y1 < 0) y1 = 0;
                        if (x0 > 32767) x0 = 32767; if (x1 > 32767) x1 = 32767;
                        if (y0 > 8191) y0 = 8191; if (y1 > 8191) y1 = 8191;
                        tq.push_back(pt_mk(tx0 + t, ty, x0, y0, x1, y1));
                    end
                    pieces_sent += tq.size();
                    // первая плитка полосы — с «новой полосой» не всегда: перенос прошлой полосы
                    // (у незамкнутых кусков он не ноль) тогда переходит в эту, как у модели
                    put_tile(tx0 + t, ty, eo, t == 0 ? rnd(0, 3) != 0 : 1'b0, rnd(0, 2));
                    tiles_sent++;
                end
                if (k % 16 == 15) wait_idle();
            end
            wait_idle();
            $display("  плохой ввод: %0d полос, точек сверено с моделью %0d", nbad, pops - p0);
        end
        exact_on = 1'b1;

        // ---- сброс посреди плиток ----
        begin
            make_shape(2, 50, 20, 200, 100);
            pt_pieces.delete();
            for (int i = 0; i + 1 < all_seg.size(); i += 2)
                pt_cut(qx(all_seg[i]), qy(all_seg[i]), qx(all_seg[i + 1]), qy(all_seg[i + 1]));
            all_seg.delete();
            fork
                begin
                    foreach (pt_pieces[i]) begin
                        put_word({3'd0, 13'(pc_y0(pt_pieces[i])), 1'b0, 15'(pc_x0(pt_pieces[i]))});
                        put_word({3'd0, 13'(pc_y1(pt_pieces[i])), 1'b0, 15'(pc_x1(pt_pieces[i]))});
                    end
                end
                begin repeat (rnd(20, 300)) @(posedge clk); end
            join_any
            disable fork;
            #1;
            s_we = 1'b0;
            gate = 1'b0;
            abort = 1'b1; @(posedge clk); #1; abort = 1'b0;
            exp_q.delete(); pos_q.delete();
            pm_reset();
            @(posedge clk);
            gate = 1'b1;
            wait_idle();
            make_shape(1, 30, 30, 120, 90);
            draw_path(1'b0, 1'b1);
            wait_idle();
            $display("  сброс посреди плиток: после очистки блок чист, следующий контур верный");
        end

        // ---- картинка ----
        begin
            int fd;
            fd = $fopen("path_demo.pgm", "w");
            $fwrite(fd, "P2\n512 256\n256\n");
            for (int y = 0; y < 256; y++) begin
                for (int x = 0; x < 512; x++) $fwrite(fd, "%0d ", img[y][x]);
                $fwrite(fd, "\n");
            end
            $fclose(fd);
        end

        $display("ошибок: %0d", errors);
        if (errors == 0) $display("ТЕСТ ПРОЙДЕН"); else $display("ТЕСТ НЕ ПРОЙДЕН");
        $finish;
    end

    initial begin
        #2000000000;
        $display("ОШИБКА: стенд не закончился за отведённое время");
        $finish;
    end
endmodule
