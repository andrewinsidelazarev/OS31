// SPDX-License-Identifier: Apache-2.0
//
// Модель краски-градиента (rtl/os_paint.sv) для стендов: те же целые формулы, разряд в разряд, и
// точный (вещественный) номер слова таблицы — по нему видно, насколько точна сама арифметика блока.
// Подключается внутри модуля стенда (`include); таблица корня — тот же файл os_sdf_sqrt.hex, что у
// блока (её читает gm_load_table).

    longint        gm_a, gm_b, gm_c, gm_d, gm_e, gm_f;   // A, B, D, E — 18 бит, C, F — 32, со знаком
    bit            gm_on, gm_rad;                         // краска — градиент; радиальный
    integer        gm_rep;                                // 0 край, 1 повтор, 2 зеркало
    logic [31:0]   gm_tab [0:255];                        // таблица цветов (предумноженная альфа)
    logic [35:0]   gm_stbl [0:511];                       // таблица корня

    task automatic gm_load_table;
        $readmemh("os_sdf_sqrt.hex", gm_stbl);
    endtask

    function automatic integer gm_d255(input integer x);
        integer y;
        begin y = x + 128; gm_d255 = (y + (y >> 8)) >> 8; end
    endfunction
    // t (в 1/4096 доли перехода у радиального, в 1/2^20 у линейного) → номер слова таблицы
    function automatic integer gm_wrap(input longint t, input integer fb);
        longint one;
        integer k;
        begin
            one = 64'sd1 << fb;
            k   = integer'((t >>> (fb - 8)) & 255);
            if (gm_rep == 0)      gm_wrap = t < 0 ? 0 : (t >= one ? 255 : k);
            else if (gm_rep == 2) gm_wrap = ((t >>> fb) & 1) != 0 ? 255 - k : k;
            else                  gm_wrap = k;
        end
    endfunction
    // номер слова таблицы для точки (x, y) — как os_paint
    function automatic integer gm_index(input integer x, input integer y);
        longint u, v, ur, vr, q, m, sq, w, rho;
        integer z, idx, f;
        begin
            u = gm_a * x + gm_b * y + gm_c;
            v = gm_d * x + gm_e * y + gm_f;
            if (!gm_rad) begin
                gm_index = gm_wrap(u, 20);
            end else begin
                ur = (u + 128) >>> 8;  ur = ur > 131071 ? 131071 : (ur < -131071 ? -131071 : ur);
                vr = (v + 128) >>> 8;  vr = vr > 131071 ? 131071 : (vr < -131071 ? -131071 : vr);
                q  = ur * ur + vr * vr;
                z  = 19;
                for (int i = 0; i < 19; i++) if (((q >> (2 * i)) & 3) != 0) z = 18 - i;
                m   = (q << (2 * z)) & ((64'sd1 << 38) - 1);
                idx = integer'(m >> 29);
                f   = integer'((m >> 16) & 8191);
                sq  = longint'(gm_stbl[idx][19:0]) + ((longint'(gm_stbl[idx][30:20]) * f + 4096) >> 13);
                w   = (sq << 1) >> z;
                rho = (w + 2) >> 2;
                gm_index = gm_wrap(rho, 12);
            end
        end
    endfunction
    // точный номер слова: те же A…F, но вещественная арифметика (без округления u, v и корня)
    function automatic integer gm_ideal(input integer x, input integer y);
        real u, v, t;
        longint tl;
        begin
            u = (real'(gm_a) * x + real'(gm_b) * y + real'(gm_c)) / 1048576.0;
            v = (real'(gm_d) * x + real'(gm_e) * y + real'(gm_f)) / 1048576.0;
            t = gm_rad ? $sqrt(u * u + v * v) : u;
            tl = longint'($floor(t * 1048576.0));
            gm_ideal = gm_wrap(tl, 20);
        end
    endfunction
    // u и v радиального — внутри ±32 переходов (дальше блок их ограничивает: см. os_paint.sv)
    function automatic bit gm_inrange(input integer x, input integer y);
        real u, v;
        begin
            u = (real'(gm_a) * x + real'(gm_b) * y + real'(gm_c)) / 1048576.0;
            v = (real'(gm_d) * x + real'(gm_e) * y + real'(gm_f)) / 1048576.0;
            gm_inrange = !gm_rad || (u > -31.99 && u < 31.99 && v > -31.99 && v < 31.99);
        end
    endfunction
    // цвет точки после общей прозрачности o — как os_paint
    function automatic [31:0] gm_px(input integer x, input integer y, input integer o);
        logic [31:0] c;
        begin
            c = gm_tab[gm_index(x, y)];
            gm_px = {8'(gm_d255(c[31:24] * o)), 8'(gm_d255(c[23:16] * o)),
                     8'(gm_d255(c[15:8] * o)), 8'(gm_d255(c[7:0] * o))};
        end
    endfunction
    // случайная таблица — в gm_nt: 2–5 опорных цветов с предумноженной альфой, переход между ними —
    // прямой (иногда — совсем случайные слова: блоку всё равно, что в таблице). Массивы — на уровне
    // модуля: Icarus 13 не любит массивы внутри автоматических задач
    logic [31:0]   gm_nt [0:255];
    logic [31:0]   gm_st [0:5];
    integer        gm_pos [0:5];
    task automatic gm_rnd_table;
        integer ns, k, i, s0, s1, ch, a0, c0, c1;
        begin
            if ($urandom_range(0, 7) == 0) begin
                for (i = 0; i < 256; i++) gm_nt[i] = $urandom;
            end else begin
                ns = $urandom_range(2, 5);
                for (k = 0; k < ns; k++) begin
                    a0 = $urandom_range(0, 3) == 0 ? $urandom_range(0, 255) : 255;
                    gm_st[k] = {8'(a0), 8'(gm_d255($urandom_range(0, 255) * a0)),
                                8'(gm_d255($urandom_range(0, 255) * a0)), 8'(gm_d255($urandom_range(0, 255) * a0))};
                    gm_pos[k] = k * 255 / (ns - 1);
                end
                for (i = 0; i < 256; i++) begin
                    k = 0;
                    while (k < ns - 2 && i > gm_pos[k + 1]) k++;
                    s0 = gm_pos[k]; s1 = gm_pos[k + 1];
                    for (ch = 0; ch < 4; ch++) begin
                        c0 = gm_st[k][ch * 8 +: 8]; c1 = gm_st[k + 1][ch * 8 +: 8];
                        gm_nt[i][ch * 8 +: 8] = 8'((c0 * (s1 - i) + c1 * (i - s0) + (s1 - s0) / 2) / (s1 - s0));
                    end
                end
            end
        end
    endtask
