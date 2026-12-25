// SPDX-License-Identifier: Apache-2.0
//
// Модель моста SDRAM для стендов ускорителя ядра ОС (tb_gpu, tb_demo): вставляется внутрь модуля
// стенда (`include). Стенд сам объявляет память `mem` (слова SDRAM, индекс — адрес слова), задачу
// err(msg) и провода клиента моста m_* (как у os_gpu), сброс rst_n и такт clk.
//
    // ------------------------------------------------------------------
    // Модель моста sd_bridge и контроллера SDRAM
    // ------------------------------------------------------------------
    // Сторона клиентов — как в shared/rtl/sd_bridge.sv. Приём (take) — если в очереди команд
    // (4 места, одно держит собираемая запись) есть место; у записи — ещё место под все её слова
    // в FIFO записи (64 слова) и нет сбора другой записи; у чтения — не больше 8 чтений в пути и
    // нет сбора записи этой же метки. ack — тактом позже; слова записи (wr_take) — со следующего
    // после ack такта; команда записи встаёт в очередь вместе с последним словом. Второй клиент —
    // вывод кадра 720p60: чтение 16 слов каждые 34 такта (0,47 слова за такт), его запрос — первым.
    // Контроллер (такт SDRAM — половина такта clk_mem) выполняет очередь по порядку: чтение —
    // кусками по 16 слов (24 такта SDRAM), запись — по 32 (39 тактов), регенерация — 10 тактов на
    // каждые 945. Чтение берёт слова из памяти, когда его выполняет контроллер, запись — тогда же
    // кладёт; слова чтения идут клиентам по одному за такт clk_mem, по порядку приёма, после куска.
    integer take_gate = 3;                      // 0 — принимать всегда; иначе отказ с вероятностью 1/g
    integer wr_slow   = 0;                      // не 0 — запись принимается с вероятностью 1/wr_slow
    integer scan_per  = 34;                     // тактов между чтениями вывода (0 — вывода нет)
    integer jit       = 6;                      // случайная добавка к куску, тактов SDRAM

    // Свой генератор случайных чисел у модели моста (xorshift32): тогда сцена (команды стенда) не
    // зависит от того, сколько тактов прошло, — с +each та же сцена, что и без него.
    bit [31:0]  br_x = 32'h1234_5678;
    function automatic int unsigned brnd();
        br_x ^= br_x << 13; br_x ^= br_x >> 17; br_x ^= br_x << 5;
        brnd = br_x;
    endfunction

    // очередь команд
    reg         cq_we [0:3];
    integer     cq_a [0:3], cq_n [0:3];
    reg         cq_s [0:3];                     // команда вывода
    integer     cq_h = 0, cq_t = 0, cq_td = 0;  // cq_td — cq_t, видимый контроллеру (тактом позже)
    reg         ack_any = 1'b0, w_resv = 1'b0, w_pend = 1'b0, wr_last = 1'b0;
    integer     w_n = 0, w_i = 0, w_a = 0;
    // FIFO записи
    reg  [35:0] wf [0:63];
    integer     wf_h = 0, wf_t = 0, wf_hd = 0;
    // чтения в пути и FIFO слов чтения
    integer     ri_n [0:7];
    integer     ri_h = 0, ri_t = 0, ri_k = 0;
    reg  [31:0] rf_d [0:1023];
    reg         rf_s [0:1023];
    longint     rf_tm [0:1023];
    integer     rf_h = 0, rf_t = 0;
    // контроллер и вывод
    integer     k_busy = 0, k_off = 0, ref_cnt = 0;
    integer     s_tmr = 0, s_cnt = 0;
    reg         s_req = 1'b0;
    longint     cyc = 0;
    integer     n_rd_words = 0, n_wr_words = 0;

    function automatic bit bridge_idle();
        bridge_idle = cq_h == cq_t && !w_pend && !m_wr_take && !w_resv && k_busy == 0 && rf_h == rf_t;
    endfunction

    always @(posedge clk) begin : bridge
        integer n, i, u, kn, hd;
        bit take, room, wroom, rroom, wcoll, wpush, pres_s;
        cyc <= cyc + 1;
        // ---- сторона клиентов: условия — по состоянию начала такта ----
        wcoll  = w_pend || m_wr_take;
        wpush  = m_wr_take && wr_last;
        pres_s = s_req;
        n      = pres_s ? 16 : (m_len + 1) * 8;
        room   = (cq_t - cq_h) + w_resv != 4;
        wroom  = 64 - (wf_t - wf_hd) >= n;
        rroom  = (ri_t - ri_h) != 8;
        take   = rst_n && (pres_s || m_req) && !ack_any && room && !wpush &&
                 (take_gate == 0 || (brnd() % take_gate) != 0) &&
                 ((!pres_s && m_we) ? (!wcoll && !w_resv && wroom && (wr_slow == 0 || (brnd() % wr_slow) == 0))
                                    : (rroom && !(wcoll && !pres_s)));
        // слово записи этого такта — в FIFO; последнее — команда записи в очередь
        if (m_wr_take) begin
            wf[wf_t % 64] = {m_wmask, m_wdata};
            wf_t = wf_t + 1;
            n_wr_words = n_wr_words + 1;
        end
        if (wpush) begin
            cq_we[cq_t % 4] = 1'b1; cq_a[cq_t % 4] = w_a; cq_n[cq_t % 4] = w_n; cq_s[cq_t % 4] = 1'b0;
            cq_t = cq_t + 1;
            w_resv = 1'b0;
        end
        // слова принятой записи: wr_take со следующего после ack такта
        m_wr_take <= 1'b0;
        wr_last   <= 1'b0;
        if (w_pend) begin
            m_wr_take <= 1'b1;
            wr_last   <= w_i + 1 == w_n;
            w_i = w_i + 1;
            if (w_i == w_n) w_pend = 1'b0;
        end
        // приём
        ack_any <= 1'b0;
        m_ack   <= 1'b0;
        if (take) begin
            ack_any <= 1'b1;
            m_ack   <= !pres_s;
            if (!pres_s) begin
                if (m_addr[7:0] + n > 256) err($sformatf("запрос через строку SDRAM: %06h, %0d слов", m_addr, n));
                if (m_addr[2:0] != 0) err($sformatf("запрос не выровнен: %06h", m_addr));
            end
            if (!pres_s && m_we) begin
                w_resv = 1'b1;
                w_pend = 1'b1;
                w_n = n; w_i = 0; w_a = m_addr;
            end else begin
                cq_we[cq_t % 4] = 1'b0;
                cq_a[cq_t % 4]  = pres_s ? 32'h1F0000 + (s_cnt * 16) % 32'h8000 : m_addr;
                cq_n[cq_t % 4]  = n;
                cq_s[cq_t % 4]  = pres_s;
                cq_t = cq_t + 1;
                ri_n[ri_t % 8] = n;
                ri_t = ri_t + 1;
                if (pres_s) begin s_req = 1'b0; s_cnt = s_cnt + 1; end
            end
        end
        // вывод: чтение 16 слов каждые scan_per тактов
        s_tmr = s_tmr + 1;
        if (scan_per != 0 && s_tmr >= scan_per && !s_req) begin s_req = 1'b1; s_tmr = 0; end
        // ---- контроллер: два такта SDRAM на такт clk_mem ----
        for (u = 0; u < 2; u = u + 1) begin
            ref_cnt = ref_cnt + 1;
            if (k_busy > 0) k_busy = k_busy - 1;
            if (k_busy == 0) begin
                if (ref_cnt >= 945) begin
                    k_busy = 10; ref_cnt = 0;
                end else if (cq_h != cq_td) begin
                    hd = cq_h % 4;
                    if (cq_we[hd]) begin
                        kn = cq_n[hd] - k_off; if (kn > 32) kn = 32;
                        for (i = 0; i < kn; i = i + 1) begin : wword
                            reg [35:0] e;
                            integer b;
                            e = wf[wf_h % 64];
                            for (b = 0; b < 4; b = b + 1)
                                if (e[32 + b]) mem[cq_a[hd] + k_off + i][b*8 +: 8] = e[b*8 +: 8];
                            wf_h = wf_h + 1;
                        end
                        k_busy = kn + 7 + (jit != 0 ? brnd() % (jit + 1) : 0);
                    end else begin
                        kn = cq_n[hd] - k_off; if (kn > 16) kn = 16;
                        k_busy = kn + 8 + (jit != 0 ? brnd() % (jit + 1) : 0);
                        for (i = 0; i < kn; i = i + 1) begin
                            rf_d[rf_t % 1024]  = mem[cq_a[hd] + k_off + i];
                            rf_s[rf_t % 1024]  = cq_s[hd];
                            rf_tm[rf_t % 1024] = cyc + (k_busy + 1) / 2 + 2;
                            rf_t = rf_t + 1;
                        end
                    end
                    k_off = k_off + kn;
                    if (k_off == cq_n[hd]) begin k_off = 0; cq_h = cq_h + 1; end
                end
            end
        end
        cq_td = cq_t;
        wf_hd = wf_h;
        // ---- слова чтения клиентам: по одному за такт, по порядку ----
        m_rd_valid <= 1'b0;
        if (rf_h != rf_t && rf_tm[rf_h % 1024] <= cyc) begin
            if (!rf_s[rf_h % 1024]) begin
                m_rd_valid <= 1'b1;
                m_rd_data  <= rf_d[rf_h % 1024];
                n_rd_words = n_rd_words + 1;
            end
            rf_h = rf_h + 1;
            ri_k = ri_k + 1;
            if (ri_k == ri_n[ri_h % 8]) begin ri_k = 0; ri_h = ri_h + 1; end
        end
    end

