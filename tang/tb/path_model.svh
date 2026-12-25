// Модель блока контуров os_path (этап 4) для стендов: целочисленная — разряд в разряд как RTL, и
// точная — та же площадь в вещественных числах. Плюс «библиотека S31»: разрезка контура по плиткам.
// Подключается внутрь модуля стенда (`include). Формулы — в начале rtl/os_path.sv.
//
//   pm_reset                       — все ячейки и переносы — ноль (как после очистки блока)
//   pm_seg(x0, y0, x1, y1)         — кусок в координатах плитки (1/256 точки) — в ячейки
//   pm_resolve(xa, xb, ya, yb, draw, eo, new) — свёртка плитки: покрытия видимых точек (0…256)
//                                    строками — в очередь pm_out; ячейки — ноль, перенос — дальше
//   pt_*                           — разрезка контура по плиткам и точное покрытие (вещественное)

    // ---------------- целочисленная модель ----------------
    int  pm_c  [0:15][0:63];          // cover, 18 бит по модулю
    int  pm_a  [0:15][0:63];          // area
    int  pm_cr [0:15];                // перенос
    bit  pm_cv [0:15];
    int  pm_out[$];

    function automatic int pm_w18(input longint v);  // 18 бит со знаком
        longint t;
        t = v & 64'h3FFFF;
        return t >= 131072 ? int'(t - 262144) : int'(t);
    endfunction

    task automatic pm_reset;
        for (int r = 0; r < 16; r++) begin
            pm_cr[r] = 0; pm_cv[r] = 0;
            for (int x = 0; x < 64; x++) begin pm_c[r][x] = 0; pm_a[r][x] = 0; end
        end
        pm_out.delete();
    endtask

    task automatic pm_seg(input int qx0, input int qy0, input int qx1, input int qy1);
        int x0, y0, x1, y1, dir, dy, adx, sx, r, s, cx, cy, wx, wy, xlo, xhi;
        longint k, m, pk, pmm, kst, mst, xacc, yacc, v;
        int yn, xnl, bx, by, xr, xrm, yr, yrm, ex, ey, cxc, fa, fb, dys, ar, p;
        bit rend, xcr, acol, arow, done;
        // точки ограничиваются плиткой, как во входе блока
        if (qx0 > 16384) qx0 = 16384;  if (qx1 > 16384) qx1 = 16384;
        if (qy0 > 4096)  qy0 = 4096;   if (qy1 > 4096)  qy1 = 4096;
        dir = qy0 > qy1;
        if (dir) begin x0 = qx1; y0 = qy1; x1 = qx0; y1 = qy0; end
        else     begin x0 = qx0; y0 = qy0; x1 = qx1; y1 = qy1; end
        dy = y1 - y0;
        if (dy == 0) return;
        adx = x1 >= x0 ? x1 - x0 : x0 - x1;
        sx  = adx == 0 ? 0 : (x1 < x0 ? -1 : 1);
        r   = 256 - (y0 % 256);
        s   = sx < 0 ? ((x0 % 256) == 0 ? 256 : x0 % 256) : 256 - (x0 % 256);
        cx  = (sx < 0 && (x0 % 256) == 0) ? x0 / 256 - 1 : x0 / 256;
        cy  = y0 / 256;
        k   = (longint'(adx) << 16) / dy;
        m   = adx == 0 ? 0 : (longint'(dy) << 16) / adx;
        pk  = longint'(r) * k;  if (pk > 64'h8000_0000) pk = 64'h8000_0000;
        pmm = longint'(s) * m;  if (pmm > 64'h8000_0000) pmm = 64'h8000_0000;
        kst = k * 256;          if (kst > 64'h8000_0000) kst = 64'h8000_0000;
        mst = m * 256;          if (mst > 64'h8000_0000) mst = 64'h8000_0000;
        xlo = x0 < x1 ? x0 : x1;
        xhi = x0 < x1 ? x1 : x0;
        xacc = (longint'(x0) << 16) + (sx > 0 ? pk : sx < 0 ? -pk : 0);
        if (xacc < (longint'(xlo) << 16)) xacc = longint'(xlo) << 16;
        if (xacc > (longint'(xhi) << 16)) xacc = longint'(xhi) << 16;
        yacc = (longint'(y0) << 16) + pmm;
        if (yacc > (longint'(y1) << 16)) yacc = longint'(y1) << 16;
        wx = x0; wy = y0;
        done = 0;
        while (!done) begin
            yn   = (cy + 1) * 256;
            rend = y1 <= yn;
            xr   = int'((xacc + 32768) >>> 16);
            xrm  = sx > 0 ? (xr < wx ? wx : xr) : sx < 0 ? (xr > wx ? wx : xr) : wx;
            bx   = rend ? x1 : xrm;
            by   = rend ? y1 : yn;
            xnl  = (sx > 0 ? cx + 1 : cx) * 256;
            xcr  = (sx > 0 && bx > xnl) || (sx < 0 && bx < xnl);
            yr   = int'((yacc + 32768) >>> 16);
            yrm  = yr < wy ? wy : yr > by ? by : yr;
            ex   = xcr ? xnl : bx;
            ey   = xcr ? yrm : by;
            cxc  = cx > 63 ? 63 : cx;
            fa   = wx - cxc * 256;
            fb   = ex - cxc * 256;
            dys  = ey - wy;
            p    = dys * (fa + fb);
            ar   = (p + 16) >>> 5;
            pm_c[cy][cxc] = pm_w18(longint'(pm_c[cy][cxc]) + (dir ? -dys : dys));
            pm_a[cy][cxc] = pm_w18(longint'(pm_a[cy][cxc]) + (dir ? -ar : ar));
            done = ey == y1;
            acol = xcr || (sx != 0 && ex == xnl);
            arow = ey == yn;
            wx = ex; wy = ey;
            if (!done) begin
                if (acol) begin
                    cx = cx + sx;
                    yacc = yacc + mst;
                    if (yacc > (longint'(y1) << 16)) yacc = longint'(y1) << 16;
                end
                if (arow) begin
                    cy = cy + 1;
                    xacc = xacc + (sx > 0 ? kst : sx < 0 ? -kst : 0);
                    if (xacc < (longint'(xlo) << 16)) xacc = longint'(xlo) << 16;
                    if (xacc > (longint'(xhi) << 16)) xacc = longint'(xhi) << 16;
                end
            end
        end
    endtask

    function automatic int pm_f(input int c, input bit eo);
        int a, m, t;
        if (eo) begin m = c & 8191; t = m > 4096 ? 8192 - m : m; end
        else begin a = c < 0 ? -c : c; t = a > 4096 ? 4096 : a; end
        return (t + 8) >>> 4;
    endfunction

    task automatic pm_resolve(input int xa, input int xb, input int ya, input int yb,
                              input bit draw, input bit eo, input bit nw);
        int run, nr, c;
        bit vis;
        if (nw) for (int r = 0; r < 16; r++) pm_cv[r] = 0;
        for (int r = 0; r < 16; r++) begin
            vis = draw && r >= ya && r < yb;
            run = pm_cv[r] ? pm_cr[r] : 0;
            for (int x = 0; x < 64; x++) begin
                nr = pm_w18(longint'(run) + pm_c[r][x]);
                c  = nr * 16 - pm_a[r][x];
                if (vis && x >= xa && x < xb) pm_out.push_back(pm_f(c, eo));
                run = nr;
                pm_c[r][x] = 0; pm_a[r][x] = 0;
            end
            pm_cr[r] = run; pm_cv[r] = 1;
        end
    endtask

    // ---------------- разрезка по плиткам («библиотека S31») ----------------
    // Кусок: координаты плитки (1/256 точки) и плитка (tx, ty) — плитка 64×16 точек.
    // (Icarus не держит очереди структур — кусок хранится вектором {tx, ty, x0, y0, x1, y1} по 32 бита)
    typedef logic [191:0] pt_piece_t;
    pt_piece_t pt_pieces[$];
    function automatic pt_piece_t pt_mk(input int tx, input int ty, input int x0, input int y0,
                                        input int x1, input int y1);
        return {tx, ty, x0, y0, x1, y1};
    endfunction
    function automatic int pc_tx(input pt_piece_t p);  return p[191:160]; endfunction
    function automatic int pc_ty(input pt_piece_t p);  return p[159:128]; endfunction
    function automatic int pc_x0(input pt_piece_t p);  return p[127:96];  endfunction
    function automatic int pc_y0(input pt_piece_t p);  return p[95:64];   endfunction
    function automatic int pc_x1(input pt_piece_t p);  return p[63:32];   endfunction
    function automatic int pc_y1(input pt_piece_t p);  return p[31:0];    endfunction

    function automatic int pt_fdiv(input longint a, input longint b);    // ⌊a / b⌋, b > 0
        longint q;
        q = a / b;
        if ((a % b) != 0 && a < 0) q = q - 1;
        return int'(q);
    endfunction
    function automatic int pt_rnd(input real v);
        return int'($floor(v + 0.5));
    endfunction

    // отрезок в абсолютных координатах (1/256 точки) → куски по плиткам в pt_pieces. Точка на
    // вертикали плиток — x ровно на границе, на горизонтали — y; другая координата округляется.
    // (очереди — не внутри задач: Icarus 13 падает на очередях в automatic-задачах)
    real pt_ct[$];                                  // пересечения: t, номер вертикали, горизонтали
    int  pt_ck[$], pt_cj[$], pt_px[$], pt_py[$];
    real pt_ts[$];
    localparam int PT_NO = -(1 << 30);
    task automatic pt_cut(input int ax, input int ay, input int bx, input int by);
        real t, mx, my, tt;
        int lo, hi, n, tx, ty, xa, ya, xb, yb, xx, yy, kx, ky, tk;
        if (ay == by) return;                       // без cover
        pt_ct.delete(); pt_ck.delete(); pt_cj.delete(); pt_px.delete(); pt_py.delete();
        lo = ax < bx ? ax : bx; hi = ax < bx ? bx : ax;
        if (ax != bx)
            for (int k = pt_fdiv(lo, 16384); k <= pt_fdiv(hi, 16384) + 1; k++) begin
                t = real'(longint'(k) * 16384 - ax) / real'(bx - ax);
                if (t > 0.0 && t < 1.0) begin pt_ct.push_back(t); pt_ck.push_back(k); pt_cj.push_back(PT_NO); end
            end
        lo = ay < by ? ay : by; hi = ay < by ? by : ay;
        for (int j = pt_fdiv(lo, 4096); j <= pt_fdiv(hi, 4096) + 1; j++) begin
            t = real'(longint'(j) * 4096 - ay) / real'(by - ay);
            if (t > 0.0 && t < 1.0) begin pt_ct.push_back(t); pt_ck.push_back(PT_NO); pt_cj.push_back(j); end
        end
        // по возрастанию t (вставками — пересечений мало)
        for (int i = 1; i < pt_ct.size(); i++)
            for (int k = i; k > 0 && pt_ct[k] < pt_ct[k - 1]; k--) begin
                tt = pt_ct[k]; pt_ct[k] = pt_ct[k - 1]; pt_ct[k - 1] = tt;
                tk = pt_ck[k]; pt_ck[k] = pt_ck[k - 1]; pt_ck[k - 1] = tk;
                tk = pt_cj[k]; pt_cj[k] = pt_cj[k - 1]; pt_cj[k - 1] = tk;
            end
        pt_px.push_back(ax); pt_py.push_back(ay);
        for (int i = 0; i < pt_ct.size(); i++) begin
            kx = pt_ck[i]; ky = pt_cj[i];
            // угол: две линии в одной точке
            if (i + 1 < pt_ct.size() && pt_ct[i + 1] - pt_ct[i] < 1e-12) begin
                if (pt_ck[i + 1] != PT_NO) kx = pt_ck[i + 1];
                if (pt_cj[i + 1] != PT_NO) ky = pt_cj[i + 1];
                i++;
            end
            xx = kx != PT_NO ? kx * 16384 : pt_rnd(ax + pt_ct[i] * (bx - ax));
            yy = ky != PT_NO ? ky * 4096  : pt_rnd(ay + pt_ct[i] * (by - ay));
            pt_px.push_back(xx); pt_py.push_back(yy);
        end
        pt_px.push_back(bx); pt_py.push_back(by);
        n = pt_px.size();
        for (int i = 0; i + 1 < n; i++) begin
            xa = pt_px[i]; ya = pt_py[i]; xb = pt_px[i + 1]; yb = pt_py[i + 1];
            if (ya == yb) continue;
            mx = (real'(xa) + real'(xb)) / 2.0;
            my = (real'(ya) + real'(yb)) / 2.0;
            tx = int'($floor(mx / 16384.0));
            ty = int'($floor(my / 4096.0));
            pt_pieces.push_back(pt_mk(tx, ty, xa - tx * 16384, ya - ty * 4096, xb - tx * 16384, yb - ty * 4096));
        end
    endtask

    // ---------------- точное покрытие (вещественное) ----------------
    // Ячейки области [ox, ox + W) × [oy, oy + H) точек; та же формула, но точки выхода — точные.
    localparam int PT_W = 512, PT_H = 256;
    real pt_c [0:PT_H-1][0:PT_W-1];
    real pt_a [0:PT_H-1][0:PT_W-1];
    real pt_v [0:PT_H-1][0:PT_W-1];          // итог pt_ref_map
    int  pt_ox, pt_oy;

    task automatic pt_ref_clear(input int ox, input int oy);
        pt_ox = ox; pt_oy = oy;
        for (int y = 0; y < PT_H; y++) for (int x = 0; x < PT_W; x++) begin pt_c[y][x] = 0.0; pt_a[y][x] = 0.0; end
    endtask

    // кусок в абсолютных координатах (1/256 точки) — точно
    task automatic pt_ref_seg(input int ax, input int ay, input int bx, input int by);
        real x0, y0, x1, y1, t, ta, tb, xa, ya, xb, yb, d;
        int cx, cy;
        if (ay == by) return;
        pt_ts.delete();
        x0 = ax / 256.0 - pt_ox; y0 = ay / 256.0 - pt_oy; x1 = bx / 256.0 - pt_ox; y1 = by / 256.0 - pt_oy;
        pt_ts.push_back(0.0); pt_ts.push_back(1.0);
        if (x1 != x0)
            for (int k = int'($floor(x0 < x1 ? x0 : x1)); k <= int'($ceil(x0 < x1 ? x1 : x0)); k++) begin
                t = (k - x0) / (x1 - x0); if (t > 0.0 && t < 1.0) pt_ts.push_back(t);
            end
        for (int j = int'($floor(y0 < y1 ? y0 : y1)); j <= int'($ceil(y0 < y1 ? y1 : y0)); j++) begin
            t = (j - y0) / (y1 - y0); if (t > 0.0 && t < 1.0) pt_ts.push_back(t);
        end
        for (int i = 1; i < pt_ts.size(); i++)                       // по возрастанию (вставками)
            for (int k = i; k > 0 && pt_ts[k] < pt_ts[k - 1]; k--) begin
                t = pt_ts[k]; pt_ts[k] = pt_ts[k - 1]; pt_ts[k - 1] = t;
            end
        for (int i = 0; i + 1 < pt_ts.size(); i++) begin
            ta = pt_ts[i]; tb = pt_ts[i + 1];
            if (tb - ta < 1e-12) continue;
            xa = x0 + ta * (x1 - x0); ya = y0 + ta * (y1 - y0);
            xb = x0 + tb * (x1 - x0); yb = y0 + tb * (y1 - y0);
            cx = int'($floor((xa + xb) / 2.0));
            cy = int'($floor((ya + yb) / 2.0));
            if (cy < 0 || cy >= PT_H || cx >= PT_W) continue;
            d = yb - ya;
            if (cx < 0) begin pt_c[cy][0] += d; continue; end   // левее области: cover — в первую ячейку
            pt_c[cy][cx] += d;
            pt_a[cy][cx] += d * ((xa - cx) + (xb - cx));
        end
    endtask

    // точное покрытие всех точек области (0…1) — в pt_v
    task automatic pt_ref_map(input bit eo);
        real run, c, m;
        for (int y = 0; y < PT_H; y++) begin
            run = 0.0;
            for (int x = 0; x < PT_W; x++) begin
                c = run + pt_c[y][x] - pt_a[y][x] / 2.0;
                run += pt_c[y][x];
                if (eo) begin m = c - 2.0 * $floor(c / 2.0); pt_v[y][x] = m > 1.0 ? 2.0 - m : m; end
                else begin c = c < 0.0 ? -c : c; pt_v[y][x] = c > 1.0 ? 1.0 : c; end
            end
        end
    endtask
