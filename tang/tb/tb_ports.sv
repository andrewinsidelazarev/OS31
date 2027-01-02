// SPDX-License-Identifier: Apache-2.0
//
// Стенд портов ядра ОС, этап 8: весь верхний модуль os_top с моделями SDRAM, карты microSD
// (shared/tb/sd_card_model.sv) и ведущим SPI BL616 (как Firmware/tb/tb_cp_link.sv); обмен по LINK — как у S31 (QSPI 40 МГц). Кадры здесь не
// сверяются (это стенд tb_os) — только порты и их путь в SDRAM.
//
// ЧТО ПРОВЕРЯЕТСЯ
//   1. После сброса MODE — 60 Гц, 100 % (настройки пользователя пишет S31); flash Tang ядро не
//      трогает: за весь стенд CS не выбирался и SCK не двигался (мост flash убран 18.12.2026),
//      бывшие адреса его регистров (0x12, 0x20) читаются нулём.
//   2. Карта: CMD17 — блок в RX, чтение окна RX по LINK; CMD18 + STREAM — три блока прямо в SDRAM
//      с адреса SD_DMA (первый байт блока — [7:0] слова), SD_DMA после потока; CMD12. Последний
//      пакет потока стенд задерживает у моста на 10 мкс: SD_STAT должен быть «занят», пока он не
//      взят, а SD_DMA после — указывать за ним.
//   3. BL616: снимок STATUS (метка 0xC5, как у ядра FT812), задание S31 (CP_DOOR → IRQ, снимок его снимает); запись
//      20 слов с адреса не на границе пакета — соседние слова целы (маска), слово ответа — после
//      данных (CP_INFO меняется, когда мост уже взял все слова записи); чтение 22 слов обратно; неполные пакеты:
//      смена пакета и конец посылки — уходят в SDRAM сами (ждём до 40 мкс: запись может стоять за
//      подкачкой строк вывода); чтение сразу за записью видит её;
//      почтовый ящик S31 → BL616.
//   4. Модель SDRAM не нашла нарушений протокола; очередь связи с BL616 не переполнялась.
//
// Запуск: sh tang/scripts/run_ports_sim.sh
//
module tb_ports;
    localparam real T27     = 37.037;
    localparam real LINK_NS = 25.0;
    localparam int  LK_DUMMY = 8;

    reg clk27 = 1'b0;
    always #(T27 / 2.0) clk27 = ~clk27;

    // ------------------------------------------------------------------
    // Ядро и модели
    // ------------------------------------------------------------------
    reg        lk_sck = 1'b0, lk_cs_n = 1'b1, lk_moe = 1'b0;
    reg  [3:0] lk_mo = 4'hF;
    wire [3:0] lk_io;
    assign lk_io = lk_moe ? lk_mo : 4'hz;

    reg        cp_sck = 1'b0, cp_cs_n = 1'b1, cp_mosi = 1'b0;
    wire       cp_miso, cp_irq_n;
    wire       tf_cs_n, tf_sck, tf_mosi, tf_miso;
    wire       fl_sck, fl_cs_n, fl_mosi;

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
        .cp_sck(cp_sck), .cp_cs_n(cp_cs_n), .cp_mosi(cp_mosi), .cp_miso(cp_miso), .cp_irq_n(cp_irq_n),
        .link_sck(lk_sck), .link_cs_n(lk_cs_n), .link_io(lk_io), .link_irq_n(),
        .flash_sck(fl_sck), .flash_cs_n(fl_cs_n), .flash_mosi(fl_mosi), .flash_miso(1'b1),
        .sd_cs_n(tf_cs_n), .sd_mosi(tf_mosi), .sd_sck(tf_sck), .sd_miso(tf_miso),
        .btn(2'b00), .pa_en(),
        .tmds_clk_p(), .tmds_clk_n(), .tmds_data_p(), .tmds_data_n(),
        .O_sdram_clk(sd_clk), .O_sdram_cke(sd_cke), .O_sdram_cs_n(sd_cs_n), .O_sdram_cas_n(sd_cas_n),
        .O_sdram_ras_n(sd_ras_n), .O_sdram_wen_n(sd_we_n), .O_sdram_dqm(sd_dqm), .O_sdram_addr(sd_a),
        .O_sdram_ba(sd_ba), .IO_sdram_dq(sd_dq)
    );

    assign sd_dq = dut.dq_oe ? 32'hzzzz_zzzz : sd_dq_model;
    sdram_model #(.TCK_NS(1.0e6 / 121_500.0), .CL(3)) sdram (
        .clk(sd_clk), .cs_n(sd_cs_n), .ras_n(sd_ras_n), .cas_n(sd_cas_n), .we_n(sd_we_n),
        .a(sd_a), .ba(sd_ba), .dqm(sd_dqm),
        .dq_from_ctrl(dut.dq_out), .dq_oe(dut.dq_oe), .dq_to_ctrl(sd_dq_model)
    );
    sd_card_model #(.BLOCKS(16)) card (.cs_n(tf_cs_n), .sck(tf_sck), .mosi(tf_mosi), .miso(tf_miso));
    // flash Tang: считаем выборы CS и фронты SCK — их быть не должно (переход x → 1 / x → 0 в
    // начале симуляции не фронт, который ловят эти события)
    integer fl_moves = 0;
    always @(negedge fl_cs_n) fl_moves = fl_moves + 1;
    always @(posedge fl_sck)  fl_moves = fl_moves + 1;

    // Последний пакет потока с карты стенд держит 10 мкс: снимает запрос os_sddma к мосту, как
    // будто мост занят подкачкой строк вывода (она идёт первой). Так проверяется, что SD_STAT
    // «занят», пока пакет не взят мостом, при любом времени чтения. Без задержки окно — ~20
    // тактов, и чтение по LINK попадало в него, только если совпадало с подкачкой строки: порча
    // dma_busy 18.12.2026 так и не была поймана, когда сценарий сдвинулся.
    // Слово ответа BL616 (CP_INFO) — только после данных. Порядок для S31 держит мост: команда
    // записи встаёт в его очередь, когда он собрал все её слова (sd_bridge.sv), и любое чтение,
    // принятое позже, видит запись. В модель SDRAM слова при этом могут лечь позже ответа —
    // запись стоит в очереди моста за чтениями вывода (2 мкс в прогоне 18.12.2026), поэтому
    // сверять память сразу после ответа нельзя: это зависит от времени. Проверка здесь: в такт,
    // когда CP_INFO меняется, буфер слияния os_cplink пуст и запись не идёт — все слова у моста.
    reg  [31:0] info_q;
    integer     info_early = 0;
    always @(posedge dut.clk_mem) begin
        if (dut.core.cplink.info !== info_q &&
            (dut.core.cplink.wc_m != 8'd0 || dut.core.cplink.xs == 3'd2 || dut.core.cplink.xs == 3'd3))
            info_early = info_early + 1;
        info_q <= dut.core.cplink.info;
    end

    reg     d_hold_arm = 1'b0;
    integer d_pk_cnt = 0;
`ifdef VERILATOR
    // В этой модели выходной регистр sddma.m_req и провод d_req объединены.
    // force на нём теряет сам запрос после release. Задерживаем его на входе
    // моста. В этом сценарии, кроме DMA, работает только развёртка.
    bit d_stall = 0;
    always @(posedge dut.clk_mem) if (d_stall &&
        (!dut.core.d_req || dut.core.p_req || dut.core.b_go || dut.core.d_ack))
        $fatal(1, "DMA request not held or unexpected client");
`endif
    always @(posedge dut.core.sddma.m_req) if (d_hold_arm) begin
        d_pk_cnt = d_pk_cnt + 1;
        if (d_pk_cnt == 48) begin                 // 3 блока по 512 байт — 48 пакетов
`ifdef VERILATOR
            d_stall = 1;
            force dut.core.sd_req = dut.core.s_req;
            #10000;
            release dut.core.sd_req;
            d_stall = 0;
`else
            force dut.core.d_req = 1'b0;
            #10000;
            release dut.core.d_req;
`endif
        end
    end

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
    task automatic check(input string what, input [31:0] got, input [31:0] want);
        begin
            if (got !== want) err($sformatf("%0s: %08h, ожидалось %08h", what, got, want));
        end
    endtask

    // ------------------------------------------------------------------
    // LINK — как у S31 (ESP): команда, адрес байта, слова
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
    // Карта: операции моста (регистры SD_*), команда SD, остановка потока
    // ------------------------------------------------------------------
    reg [31:0] sd_st;
    task automatic sd_op(input integer o, input integer n);
        integer t;
        begin
            reg_wr(8'h1A, {9'd0, o[2:0], n[19:0]});
            t = 0;
            do begin #2000; reg_rd(8'h1A, sd_st); t = t + 1; end while (sd_st[0] && t < 20000);
            if (sd_st[0]) err($sformatf("мост карты не закончил операцию %0d", o));
        end
    endtask
    reg [7:0] tb [0:15];
    task automatic sd_tx8;
        begin
            lk_words[0] = {tb[0], tb[1], tb[2], tb[3]};
            lk_words[1] = {tb[4], tb[5], tb[6], tb[7]};
            link_xfer(8'h01, 32'h0000_2000, 2);          // окно SD_TX
        end
    endtask
    task automatic sd_cmd(input [5:0] idx, input [31:0] arg, input [7:0] crc, output [7:0] r1);
        begin
            tb[0] = {2'b01, idx}; tb[1] = arg[31:24]; tb[2] = arg[23:16]; tb[3] = arg[15:8];
            tb[4] = arg[7:0]; tb[5] = crc; tb[6] = 8'hFF; tb[7] = 8'hFF;
            reg_wr(8'h19, {5'd0, 11'd514, 7'd0, 9'd0});
            sd_tx8();
            sd_op(0, 6);
            sd_op(2, 16);
            r1 = sd_st[15:8];
            if (sd_st[1]) err($sformatf("CMD%0d без ответа", idx));
        end
    endtask
    task automatic sd_stop(output [7:0] r1);
        begin
            tb[0] = 8'h4C; tb[1] = 0; tb[2] = 0; tb[3] = 0; tb[4] = 0; tb[5] = 8'h61; tb[6] = 8'hFF; tb[7] = 8'hFF;
            reg_wr(8'h19, {5'd0, 11'd514, 7'd0, 9'd0});
            sd_tx8();
            sd_op(0, 6);
            sd_op(1, 1);
            sd_op(2, 16);
            r1 = sd_st[15:8];
            sd_op(4, 100_000);
        end
    endtask

    // ------------------------------------------------------------------
    // BL616: ведущий SPI (как tb_cp_link), адрес — 24 бита
    // ------------------------------------------------------------------
    real sck_ns = 37.5;                       // 26,67 МГц
    task automatic spi_byte(input logic [7:0] o, output logic [7:0] i);
        for (int n = 7; n >= 0; n--) begin
            cp_mosi = o[n];
            #(sck_ns / 2);
            cp_sck = 1'b1;
            i[n] = cp_miso;
            #(sck_ns / 2);
            cp_sck = 1'b0;
        end
    endtask
    logic [7:0] tx [0:4095];
    logic [7:0] rx [0:4095];
    task automatic xact(input int n);
        logic [7:0] got;
        cp_cs_n = 1'b0;
        #(sck_ns);
        for (int k = 0; k < n; k++) begin
            spi_byte(tx[k], got);
            rx[k] = got;
        end
        #(sck_ns / 2);
        cp_cs_n = 1'b1;
        #200;
    endtask
    logic [7:0]  s_flags, s_cnt;
    logic [31:0] s_door;
    logic [9:0]  s_free;
    task automatic status();
        tx[0] = 8'hC3;
        for (int k = 1; k < 18; k++) tx[k] = 8'h00;
        xact(18);
        check("BL616 STATUS: метка и версия", {rx[3], rx[2]}, 16'h01C5);
        s_flags = rx[4];
        s_cnt   = rx[5];
        s_door  = {rx[9], rx[8], rx[7], rx[6]};
        s_free  = {rx[15], rx[14]};
    endtask
    task automatic cp_wr(input logic [23:0] a, input logic [31:0] w[], input int n);
        tx[0] = 8'hC1; tx[1] = a[23:16]; tx[2] = a[15:8]; tx[3] = a[7:0];
        for (int k = 0; k < n; k++)
            for (int b = 0; b < 4; b++) tx[4 + 4 * k + b] = 8'(w[k] >> (8 * b));
        xact(4 + 4 * n);
    endtask
    logic [31:0] rd_buf [0:511];
    task automatic cp_rd(input logic [23:0] a, input int n);
        int polls;
        tx[0] = 8'hC2; tx[1] = a[23:16]; tx[2] = a[15:8]; tx[3] = a[7:0]; tx[4] = 8'(n - 1);
        xact(5);
        polls = 0;
        do begin status(); polls++; end while (!s_flags[0] && polls < 1000);
        if (!s_flags[0]) err($sformatf("BL616: чтение %06h не готово", a));
        tx[0] = 8'hC4;
        for (int k = 1; k < 2 + 4 * n; k++) tx[k] = 8'h00;
        xact(2 + 4 * n);
        for (int k = 0; k < n; k++)
            rd_buf[k] = {rx[2 + 4 * k + 3], rx[2 + 4 * k + 2], rx[2 + 4 * k + 1], rx[2 + 4 * k]};
    endtask

    // ------------------------------------------------------------------
    // Сценарий
    // ------------------------------------------------------------------
    reg [31:0] v;
    reg [7:0]  r1;
    integer    t, k, bad, sd_err_train;
    logic [31:0] w [];

    initial begin
        $display("=== порты ядра ОС, этап 8");
        t = 0;
        do begin #10000; reg_rd(8'h02, v); t = t + 1; end while (v[0] !== 1'b1 && t < 400);
        if (v[0] !== 1'b1) begin err("SDRAM не готова"); $finish; end
        sd_err_train = sdram.errors;
        reg_rd(8'h01, v); if (v[31:24] !== 8'h10 || v[15:0] !== 16'h000D) err($sformatf("VERSION %08h", v));
        reg_rd(8'h3C, v); check("BOOT: слот 4, переход в слот 0", v, 32'hB000_0004);

        // ---- 1. MODE после сброса; моста flash нет ----
        reg_rd(8'h10, v);
        check("MODE после сброса: 60 Гц, 100 %", v, 32'b001);
        reg_rd(8'h12, v); check("адрес 0x12 (был FLASH_STATUS) читается нулём", v, 32'd0);
        reg_rd(8'h20, v); check("адрес 0x20 (был FLASH_BUF) читается нулём", v, 32'd0);
        $display("  MODE после сброса %0h, моста flash нет", 1);

        // ---- 2. карта ----
        reg_wr(8'h18, {23'd0, 1'b1, 8'd1});        // CS активен, SCK = clk / 4
        sd_cmd(6'd17, 32'd3, 8'hFF, r1); check("CMD17 R1", r1, 8'h00);
        reg_wr(8'h19, {5'd0, 11'd514, 7'd0, 9'd0});
        sd_op(3, 100_000);
        check("READ: маркер", sd_st[15:8], 8'hFE);
        link_xfer(8'h02, 32'h0000_2000, 128);      // окно SD_RX
        bad = 0;
        for (k = 0; k < 128; k = k + 1)
            if (lk_words[k] !== {card.mem[1536 + 4*k], card.mem[1537 + 4*k], card.mem[1538 + 4*k], card.mem[1539 + 4*k]})
                bad = bad + 1;
        check("CMD17 блок 3 в RX по LINK: слов не тех", bad, 0);

        reg_wr(8'h1C, 32'h0015_0000);              // поток — в SDRAM с 0x150000
        reg_rd(8'h1C, v); check("SD_DMA после записи", v, 32'h0015_0000);
        sd_cmd(6'd18, 32'd2, 8'hFF, r1); check("CMD18 R1", r1, 8'h00);
        reg_wr(8'h19, {5'd0, 11'd514, 7'd0, 9'd0});
        d_hold_arm = 1'b1;
        reg_wr(8'h1B, 32'd3);
        sd_op(5, 100_000);
        check("STREAM: не таймаут, CRC верен", sd_st[2:0], 3'b000);
        d_hold_arm = 1'b0;
        check("поток: пакетов (последний задержан на 10 мкс)", d_pk_cnt, 48);
        reg_rd(8'h1C, v); check("SD_DMA после трёх блоков", v, 32'h0015_0000 + 384);
        sd_stop(r1); check("CMD12 R1", r1, 8'h00);
        #3000;                                     // последний пакет — из моста в SDRAM
        bad = 0;
        for (k = 0; k < 384; k = k + 1)
            if (sdram.mem[21'h150000 + k] !== {card.mem[1024 + 4*k + 3], card.mem[1024 + 4*k + 2],
                                               card.mem[1024 + 4*k + 1], card.mem[1024 + 4*k]}) begin
                if (bad < 3) err($sformatf("поток: слово %0d %08h", k, sdram.mem[21'h150000 + k]));
                bad = bad + 1;
            end
        check("поток блоков 2–4 в SDRAM: слов не тех", bad, 0);
        check("карта: плохих команд", card.n_bad, 0);
        $display("  карта: CMD17 в RX, поток 3 блоков в SDRAM (%0d слов)", 384);

        // ---- 3. BL616 ----
        if (cp_irq_n !== 1'b1) err("IRQ к BL616 без задания");
        status();
        check("BL616: флаги в покое (всё выполнено, чтение готово)", s_flags, 8'h03);
        reg_wr(8'h14, 32'h1234_5678);              // задание S31
        #200;
        if (cp_irq_n !== 1'b0) err("нет IRQ к BL616 после CP_DOOR");
        reg_rd(8'h16, v); check("CP_STAT: задание не взято", v, 32'd1);
        status();
        check("BL616: задание в снимке", s_door, 32'h1234_5678);
        check("BL616: счётчик заданий", s_cnt, 1);
        check("BL616: флаг задания", s_flags[2], 1'b1);
        #200;
        if (cp_irq_n !== 1'b1) err("IRQ к BL616 после снимка не снялся");

        // соседние слова записи — известные: маска пакета не должна их трогать
        sdram.mem[21'h058004] = 32'hAAAA_0004;
        sdram.mem[21'h058019] = 32'hAAAA_0019;
        w = new[20];
        for (k = 0; k < 20; k = k + 1) w[k] = 32'hB000_0000 + k * 32'h0101_0101;
        cp_wr(24'h160014, w, 20);                  // слово 0x58005: не на границе пакета
        w = new[1]; w[0] = 32'hCAFE_0001;
        cp_wr(24'h800000, w, 1);                   // слово ответа — после данных
        t = 0;
        do begin #1000; reg_rd(8'h15, v); t = t + 1; end while (v !== 32'hCAFE_0001 && t < 200);
        check("CP_INFO — ответ BL616", v, 32'hCAFE_0001);
        check("CP_INFO сменился раньше, чем мост взял все слова записи", info_early, 0);
        // данные — в модели SDRAM (запись может стоять в очереди моста за выводом): до 40 мкс
        t = 0;
        do begin
            bad = 0;
            for (k = 0; k < 20; k = k + 1) if (sdram.mem[21'h058005 + k] !== 32'hB000_0000 + k * 32'h0101_0101) bad = bad + 1;
            if (bad != 0) #500;
            t = t + 1;
        end while (bad != 0 && t < 80);
        check("BL616 → SDRAM: слов не тех", bad, 0);
        check("BL616 → SDRAM: слово перед записью цело", sdram.mem[21'h058004], 32'hAAAA_0004);
        check("BL616 → SDRAM: слово после записи цело", sdram.mem[21'h058019], 32'hAAAA_0019);
        cp_rd(24'h160010, 22);
        check("BL616 читает: слово 0", rd_buf[0], 32'hAAAA_0004);
        bad = 0;
        for (k = 0; k < 20; k = k + 1) if (rd_buf[1 + k] !== 32'hB000_0000 + k * 32'h0101_0101) bad = bad + 1;
        check("BL616 читает 20 слов: не тех", bad, 0);
        check("BL616 читает: слово 21", rd_buf[21], 32'hAAAA_0019);

        // три слова, сразу за ними два в другом пакете: первый неполный пакет уходит при смене
        // пакета, второй — сам (очередь пуста 256 тактов)
        sdram.mem[21'h05C003] = 32'hAAAA_C003;
        w = new[3];
        for (k = 0; k < 3; k = k + 1) w[k] = 32'hC000_0000 + k;
        cp_wr(24'h170000, w, 3);
        w = new[2];
        for (k = 0; k < 2; k = k + 1) w[k] = 32'hC100_0000 + k;
        cp_wr(24'h170104, w, 2);
        // Сколько ждать: второй пакет уходит, когда очередь пуста 256 тактов (4,2 мкс), а потом его
        // запрос может стоять за подкачкой строк вывода: она идёт первой и берёт мост подряд по
        // 64 слова (строка 1280 точек — 10 запросов, ~7 мкс). Жёсткие 8 мкс были ошибкой стенда:
        // без flash в начале сценарий сдвинулся, запись совпала с подкачкой и легла через 10,5 мкс.
        // Ждём до 40 мкс и печатаем, сколько вышло.
        t = 0;
        do begin
            #500; t = t + 1;
            bad = 0;
            for (k = 0; k < 3; k = k + 1) if (sdram.mem[21'h05C000 + k] !== 32'hC000_0000 + k) bad = bad + 1;
            for (k = 0; k < 2; k = k + 1) if (sdram.mem[21'h05C041 + k] !== 32'hC100_0000 + k) bad = bad + 1;
        end while (bad != 0 && t < 80);
        check("неполные пакеты — в SDRAM без продолжения (за 40 мкс): слов не тех", bad, 0);
        $display("  неполный пакет BL616 в SDRAM через %0d нс после конца посылки", t * 500);
        check("неполный пакет: слово за ним цело", sdram.mem[21'h05C003], 32'hAAAA_C003);

        // запись двух слов и сразу чтение их же (без слова ответа): чтение видит свою запись
        w = new[2];
        w[0] = 32'hE000_0001; w[1] = 32'hE000_0002;
        cp_wr(24'h180008, w, 2);
        cp_rd(24'h180008, 2);
        check("чтение сразу за записью: слово 0", rd_buf[0], 32'hE000_0001);
        check("чтение сразу за записью: слово 1", rd_buf[1], 32'hE000_0002);

        // почтовый ящик S31 → BL616
        for (k = 0; k < 8; k = k + 1) lk_words[k] = 32'hD000_0000 + k * 32'h11;
        link_xfer(8'h01, 32'h0000_2800, 8);
        cp_rd(24'h800000, 8);
        bad = 0;
        for (k = 0; k < 8; k = k + 1) if (rd_buf[k] !== 32'hD000_0000 + k * 32'h11) bad = bad + 1;
        check("почтовый ящик: слов не тех", bad, 0);
        cp_rd(24'h800010, 2);
        check("почтовый ящик со слова 4", rd_buf[0], 32'hD000_0044);
        status();
        check("BL616: в конце — всё выполнено, переполнения нет", s_flags, 8'h03);
        reg_rd(8'h16, v); check("CP_STAT в конце", v, 32'd0);
        $display("  BL616: задание и IRQ, запись 20 слов с маской, ответ после данных, чтение, ящик");

        // ---- итог ----
        $display("  SDRAM: нарушений %0d (из них при подборе %0d)", sdram.errors, sd_err_train);
        if (sdram.errors != sd_err_train) err("модель SDRAM нашла нарушения протокола после подбора");
        check("flash Tang: выборов CS и фронтов SCK", fl_moves, 0);
        check("flash Tang в конце: CS не выбран, SCK 0", {fl_cs_n, fl_sck}, 2'b10);
        $display("ошибок: %0d", errors);
        if (errors == 0) $display("ТЕСТ ПРОЙДЕН");
        $finish;
    end

    initial begin
        #60_000_000;
        err("предел времени стенда");
        $display("ошибок: %0d", errors);
        $finish;
    end
endmodule
