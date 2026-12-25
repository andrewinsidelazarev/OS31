// SPDX-License-Identifier: Apache-2.0
//
// Модель блока круглых фигур (rtl/os_sdf.sv) для стендов: те же целые формулы, разряд в разряд, и
// «идеальное» покрытие в вещественных числах — по нему видно, насколько точна сама арифметика блока.
// Подключается внутри модуля стенда (`include); таблицы — те же файлы, что у блока.

    // параметры фигуры — как слова команды SHAPE
    integer        sm_cx, sm_cy;               // 24.8
    integer        sm_a, sm_b, sm_c, sm_d;     // 1/65536 со знаком (18 бит)
    integer        sm_bx, sm_by, sm_r[4];      // 1/16
    integer        sm_tk, sm_kw;               // рамка 1/16; k = 65536 / w (0 — это 65536)
    bit            sm_ring, sm_wedge, sm_reflex, sm_gauss;
    logic [35:0]   sm_tbl  [0:511];
    logic [11:0]   sm_prof [0:511];

    task automatic sm_load_tables;
        begin
            $readmemh("os_sdf_sqrt.hex", sm_tbl);
            $readmemh("os_sdf_prof.hex", sm_prof);
        end
    endtask

    function automatic longint sm_clamp(input longint v, input longint lo, input longint hi);
        sm_clamp = v < lo ? lo : v > hi ? hi : v;
    endfunction
    function automatic longint sm_sx(input longint v, input integer bits);   // знак из bits разрядов
        longint m;
        m = longint'(1) << bits;
        v = v & (m - 1);
        sm_sx = v >= (m >> 1) ? v - m : v;
    endfunction
    function automatic longint sm_to9(input longint v);        // s15.16 → 1/512, с округлением
        sm_to9 = sm_clamp((v + 64) >>> 7, -8388608, 8388607);
    endfunction
    function automatic longint sm_sq18(input longint q, input bit big);
        longint t;
        if (q < 0) sm_sq18 = 0;
        else begin
            t = big ? (q + 256) >> 9 : (q + 128) >> 8;
            sm_sq18 = t > 262143 ? 262143 : t;
        end
    endfunction

    // покрытие точки (x, y) — как у блока, 0…256
    function automatic integer sm_cov(input integer x, input integer y);
        longint ox, oy, fx, fy, xi, yi, k1, k2, l1, l2, uu, vv, pa, pb, a1, a2, s, r, qx, qy;
        longint mx, my, mm, ein, q, e, m, idx, f, t, sl, sq, rho, d, dn, dc, kk, c, w;
        integer z, qd, sh;
        bit big;
        ox = sm_cx >>> 8; fx = sm_cx & 255;
        oy = sm_cy >>> 8; fy = sm_cy & 255;
        xi = sm_clamp(x - ox, -131072, 131071);
        yi = sm_clamp(y - oy, -131072, 131071);
        k1 = ((128 - fx) * sm_a + (128 - fy) * sm_b) >>> 8;
        k2 = ((128 - fx) * sm_c + (128 - fy) * sm_d) >>> 8;
        l1 = sm_clamp(xi * sm_a + yi * sm_b + k1, -64'sd2147483648, 64'sd2147483647);
        l2 = sm_clamp(xi * sm_c + yi * sm_d + k2, -64'sd2147483648, 64'sd2147483647);
        uu = sm_clamp(xi * 65536 + (128 - fx) * 256, -64'sd2147483648, 64'sd2147483647);
        vv = sm_clamp(yi * 65536 + (128 - fy) * 256, -64'sd2147483648, 64'sd2147483647);
        pa = sm_ring ? uu : l1;
        pb = sm_ring ? vv : l2;
        a1 = pa < 0 ? -pa - 1 : pa;
        a2 = pb < 0 ? -pb - 1 : pb;
        qd = (pb < 0 ? 2 : 0) + (pa < 0 ? 1 : 0);
        s  = sm_reflex ? sm_to9(l1 < l2 ? l1 : l2) : sm_to9(l1 > l2 ? l1 : l2);
        r  = sm_r[qd];
        qx = a1 - sm_bx * 4096 + r * 4096;
        qy = a2 - sm_by * 4096 + r * 4096;
        big = qx >= (64'sd1 << 26) || qy >= (64'sd1 << 26);
        mx = sm_sq18(qx, big);
        my = sm_sq18(qy, big);
        mm = qx > qy ? qx : qy;
        ein = mm < 0 ? sm_to9(mm) : 0;
        q  = mx * mx + my * my;
        e  = ein - r * 32;
        z  = 19;
        for (int i = 0; i < 19; i++) if (((q >> (2 * i)) & 3) != 0) z = 18 - i;
        m   = (q << (2 * z)) & ((64'sd1 << 38) - 1);
        idx = m >> 29;
        f   = (m >> 16) & 8191;
        t   = sm_tbl[idx][19:0];
        sl  = sm_tbl[idx][30:20];
        sq  = t + ((sl * f + 4096) >> 13);
        sh  = z + (big ? 0 : 1);
        w   = (sq << 2) >> sh;
        rho = z == 19 ? 0 : (w + 1) >> 1;
        d  = rho + e;
        dn = -sm_tk * 32 - d;
        if (sm_tk != 0 && dn > d) d = dn;
        if (sm_wedge && s > d) d = s;
        dc = sm_clamp(d, -131071, 131071);
        kk = sm_kw == 0 ? 65536 : sm_kw;
        c  = 128 - ((dc * kk + 65536) >>> 17);
        c  = sm_clamp(c, 0, 256);
        sm_cov = sm_gauss ? integer'(sm_prof[c][8:0]) : integer'(c);
    endfunction

    // то же в вещественных числах, без округлений (идеальная фигура): покрытие 0…256
    function automatic real sm_ideal(input integer x, input integer y);
        real ux, uy, l1, l2, pa, pb, qx, qy, r, d, dn, s, mx, my, c;
        integer qd;
        ux = x + 0.5 - sm_cx / 256.0;
        uy = y + 0.5 - sm_cy / 256.0;
        l1 = (sm_a * ux + sm_b * uy) / 65536.0;
        l2 = (sm_c * ux + sm_d * uy) / 65536.0;
        pa = sm_ring ? ux : l1;
        pb = sm_ring ? uy : l2;
        qd = (pb < 0 ? 2 : 0) + (pa < 0 ? 1 : 0);
        r  = sm_r[qd] / 16.0;
        qx = (pa < 0 ? -pa : pa) - sm_bx / 16.0 + r;
        qy = (pb < 0 ? -pb : pb) - sm_by / 16.0 + r;
        mx = qx > 0 ? qx : 0;
        my = qy > 0 ? qy : 0;
        d  = $sqrt(mx * mx + my * my) + ((qx > qy ? qx : qy) < 0 ? (qx > qy ? qx : qy) : 0) - r;
        dn = -sm_tk / 16.0 - d;
        if (sm_tk != 0 && dn > d) d = dn;
        s  = sm_reflex ? (l1 < l2 ? l1 : l2) : (l1 > l2 ? l1 : l2);
        if (sm_wedge && s > d) d = s;
        c  = 256.0 * (0.5 - d * (sm_kw == 0 ? 65536 : sm_kw) / 65536.0);
        c  = c < 0 ? 0 : c > 256 ? 256 : c;
        if (sm_gauss) begin : g
            // тот же профиль, что в таблице, но без округления
            real z0, lo, hi;
            z0 = (c - 128) / 51.2;
            lo = 0.5 * (1 + erf_(-2.5 / $sqrt(2.0)));
            hi = 0.5 * (1 + erf_( 2.5 / $sqrt(2.0)));
            c  = 256.0 * (0.5 * (1 + erf_(z0 / $sqrt(2.0))) - lo) / (hi - lo);
        end
        sm_ideal = c;
    endfunction
    // erf — рядом Абрамовица — Стиган 7.1.26 (ошибка < 1,5·10^−7)
    function automatic real erf_(input real x);
        real t, y, sg;
        sg = x < 0 ? -1.0 : 1.0;
        x  = x < 0 ? -x : x;
        t  = 1.0 / (1.0 + 0.3275911 * x);
        y  = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * $exp(-x * x);
        erf_ = sg * y;
    endfunction

    function automatic integer sm_rnd(input integer lo, input integer hi);
        sm_rnd = lo + $urandom % (hi - lo + 1);
    endfunction

    // случайная фигура размером до sz точек (центр задаёт стенд): вид, поворот, радиусы углов, рамка,
    // ширина края, профиль
    task automatic sm_rnd_shape(input integer sz);
        real    ph, al, th;
        integer kind, ro, ri;
        begin
            kind = sm_rnd(0, 3);
            sm_ring = 0; sm_wedge = 0; sm_reflex = 0;
            sm_gauss = sm_rnd(0, 3) == 0;
            sm_a = 65536; sm_b = 0; sm_c = 0; sm_d = 65536;
            case (sm_rnd(0, 5))
                0, 1:    sm_kw = 0;                       // w = 1
                2:       sm_kw = 65536 * 2 / 3;           // 1,5
                3:       sm_kw = 65536 / sm_rnd(2, 4);
                4:       sm_kw = 65536 / sm_rnd(8, 16);
                default: sm_kw = 65536 / sm_rnd(32, 64);
            endcase
            sm_tk = sm_rnd(0, 2) == 0 ? sm_rnd(8, 16 * 12) : 0;
            case (kind)
                0, 1: begin                               // скруглённый прямоугольник
                    sm_bx = sm_rnd(16, 16 * sz); sm_by = sm_rnd(16, 16 * sz);
                    for (int i = 0; i < 4; i++)
                        sm_r[i] = sm_rnd(0, 2) == 0 ? 0 : sm_rnd(0, sm_bx < sm_by ? sm_bx : sm_by);
                    if (kind == 1) begin                  // с поворотом
                        ph = sm_rnd(0, 6283) / 1000.0;
                        sm_a = $rtoi($cos(ph) * 65536); sm_b = $rtoi($sin(ph) * 65536);
                        sm_c = -sm_b; sm_d = sm_a;
                    end
                end
                2: begin                                  // толстый отрезок
                    ph = sm_rnd(0, 6283) / 1000.0;
                    sm_a = $rtoi($cos(ph) * 65536); sm_b = $rtoi($sin(ph) * 65536);
                    sm_c = -sm_b; sm_d = sm_a;
                    ro = sm_rnd(4, 16 * 12);                 // половина толщины
                    sm_by = ro; sm_bx = ro + sm_rnd(0, 16 * sz);
                    for (int i = 0; i < 4; i++) sm_r[i] = sm_rnd(0, 1) ? ro : 0;
                    sm_tk = 0;
                end
                default: begin                            // кольцо, дуга, сектор
                    sm_ring = 1;
                    ro = sm_rnd(16, 16 * sz);
                    ri = sm_rnd(0, 1) ? 0 : sm_rnd(0, ro - 8);
                    sm_bx = ro; sm_by = ro;
                    for (int i = 0; i < 4; i++) sm_r[i] = ro;
                    sm_tk = ri == 0 ? 0 : ro - ri;
                    if (sm_rnd(0, 2) != 0) begin
                        sm_wedge = 1;
                        al = sm_rnd(0, 6283) / 1000.0;
                        th = sm_rnd(50, 3100) / 1000.0;      // половина угла
                        sm_reflex = th > 1.5708;
                        sm_a = $rtoi(-$sin(al + th) * 65536); sm_b = $rtoi($cos(al + th) * 65536);
                        sm_c = $rtoi($sin(al - th) * 65536);  sm_d = $rtoi(-$cos(al - th) * 65536);
                    end
                end
            endcase
        end
    endtask

    // рамка фигуры (24.8): всё, что фигура может задеть, с запасом в половину ширины края и точку
    task automatic sm_bbox(output integer x0, output integer y0, output integer x1, output integer y1);
        integer rh, w;
        begin
            w  = sm_kw == 0 ? 1 : (65536 + sm_kw - 1) / sm_kw;
            rh = (sm_ring ? sm_bx : sm_bx + sm_by) * 16 + (w / 2 + 1) * 256;   // 1/16 → 1/256
            x0 = sm_cx - rh; x1 = sm_cx + rh;
            y0 = sm_cy - rh; y1 = sm_cy + rh;
        end
    endtask
