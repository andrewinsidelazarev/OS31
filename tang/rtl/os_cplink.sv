// SPDX-License-Identifier: Apache-2.0
//
// Связь с BL616 в ядре ОС (этап 8; GPU2D.md, раздел 14): BL616 — сопроцессор,
// он читает и пишет SDRAM ядра ОС (сжатые картинки — из памяти, готовые точки — в поверхности).
// Приёмник SPI — общий модуль cp_spi (тот же протокол, что у ядра FT812: WRITE C1, READ_REQ C2,
// STATUS C3, READ_DATA C4; shared/rtl/cp_spi.sv). Здесь — домен ядра (clk_mem): события
// приёмника → очередь → SDRAM (свой клиент моста); буфер чтения; снимок состояния; прерывание
// BL616; почтовый ящик S31 → BL616; слово ответа BL616 → S31.
//
// АДРЕСА BL616 (байтовые, 24 бита — как в посылках cp_spi):
//   0x000000…0x7FFFFC — SDRAM ядра ОС, 8 МБ (слово SDRAM = адрес / 4): запись и чтение;
//   0x800000…0xFFFFFC, чтение — почтовый ящик S31 → BL616, слово (адрес / 4) mod 512: так
//                       приходят задания и новая прошивка BL616;
//   0x800000…0xFFFFFC, запись — слово ответа BL616 (S31 читает его по LINK, регистр CP_INFO).
//
// ПОРЯДОК. Очередь (BSRAM 512 × 34) хранит адрес WRITE, слова WRITE и запросы чтения по порядку
// прихода, и исполняются они так же: чтение видит всё, что записано до него, а слово ответа
// появляется у S31 только после того, как все слова до него ушли в мост SDRAM. Мост держит порядок
// по приёму, поэтому команда ускорителя, которую S31 подаёт, прочитав ответ, видит эти слова.
//
// СЛИЯНИЕ ЗАПИСЕЙ. SDRAM пишется пакетами по 8 слов (у пакета — маска байтов). Слово за словом
// BL616 даёт ~0,8 млн слов в секунду; запись каждого слова отдельным пакетом отняла бы у ускорителя
// около пятой части тактов SDRAM. Поэтому слова одного пакета копятся в буфере (8 слов и маска) и
// уходят одной записью, когда: пакет полон; следующее слово — из другого пакета; пришло чтение или
// слово ответа (порядок выше); очередь пуста дольше 256 тактов (конец посылки — ~4 мкс, а слова
// посылки идут через ~1,2 мкс).
//
// СНИМОК STATUS (16 байтов, байт k — st_vec[8k +: 8]; снимается по коду STATUS):
//   0: 0xC5 (как у ядра FT812), 1: версия 1. Другую метку BL616 (прошивки 35–44) не принимает:
//      снимок с чужой меткой для него — «ядро не отвечает», и через 3 с он возвращает ПЛИС в
//      слот 0. Так и было на плате 18.12.2026 с меткой 0xC6: ядро ОС жило ~4 с. Что в ПЛИС ядро ОС,
//      а не FT812, BL616 знает и так: он сам его загрузил, а после своего сброса читает UserCode
//      (0x56443410 — метка «VD4» и личность 0x10) и ведёт его как чужое ядро — только снимки.
//   2: флаги {перезагрузка ПЛИС, 0, 0, 0, переполнение очереди, есть задание S31, всё выполнено
//             (очередь пуста, буфер записи пуст), чтение готово},
//   3: счётчик заданий S31 (растёт при каждой записи CP_DOOR),
//   4–7: слово задания (CP_DOOR), 8–11: 0, 12–13: свободно в очереди (слов), 14–15: 0.
// IRQ_N (к BL616) — низкий, пока задание S31 не взято (S31 записал CP_DOOR, BL616 ещё не снимал
// STATUS) или пока ядро просит перезагрузку ПЛИС (boot): свой RECONFIG_N ПЛИС не перезагружает,
// перезагрузку по адресу перехода делает BL616 командой JTAG Reconfig (как у ядра FT812).
//
module os_cplink (
    input  wire         clk,
    input  wire         rst_n,

    // cp_spi
    input  wire         sck,
    input  wire         spi_tg,
    input  wire [1:0]   spi_kind,
    input  wire [31:0]  spi_data,
    output reg  [127:0] st_vec,
    input  wire [8:0]   rb_addr,
    output reg  [31:0]  rb_q,

    // S31 (LINK): задание, ответ, почтовый ящик
    input  wire         door_we,        // такт: S31 записал слово задания
    input  wire [31:0]  door_wd,
    output reg  [31:0]  door,
    output reg  [31:0]  info,           // слово ответа BL616
    input  wire         mb_we,
    input  wire [8:0]   mb_waddr,
    input  wire [31:0]  mb_wdata,
    input  wire         boot,           // ядро просит перезагрузку ПЛИС

    output wire         irq_n,
    output wire         overflow,

    // клиент моста SDRAM (метка выдаётся снаружи): пакеты по 8 слов (m_len = 0)
    output reg          m_req,
    output reg          m_we,
    output reg  [20:0]  m_addr,
    input  wire         m_ack,
    input  wire         m_wr_take,      // слово записи wr_idx — в этом такте
    input  wire [2:0]   m_wr_idx,
    output wire [31:0]  m_wdata,
    output wire [3:0]   m_wmask,
    input  wire         m_rd_valid,
    input  wire [31:0]  m_rd_data
);
    localparam logic [1:0] EV_SNAP = 2'd0, EV_ADDR = 2'd1, EV_WORD = 2'd2, EV_RREQ = 2'd3;

    // --- события приёмника: переключатель через три триггера ----------------------------------------
    reg  [2:0] tg_s;
    always @(posedge clk) tg_s <= {tg_s[1:0], spi_tg};
    wire ev = tg_s[2] ^ tg_s[1];

    // --- очередь (BSRAM): {вид события, слово} ---------------------------------------------------------
    reg  [33:0] q_mem [0:511];
    reg  [33:0] q_q;                     // голова очереди
    reg  [8:0]  q_wr, q_rd;
    reg  [9:0]  q_cnt;
    wire        push = ev && spi_kind != EV_SNAP && q_cnt != 10'd512;
    reg         pop;
    // слово пишется в такте события: q_cnt станет не 0 тактом позже, а голова (q_q) читается
    // ещё через такт — уже записанной
    always @(posedge clk) begin
        if (push) q_mem[q_wr] <= {spi_kind, spi_data};
        q_q <= q_mem[q_rd];
    end

    // --- буфер чтения (BSRAM): запись — clk, чтение — SCK BL616 ----------------------------------------
    reg  [31:0] rb_mem [0:511];
    reg         rb_we;
    reg  [8:0]  rb_wa;
    reg  [31:0] rb_wd;
    always @(posedge clk) if (rb_we) rb_mem[rb_wa] <= rb_wd;
    always @(posedge sck) rb_q <= rb_mem[rb_addr];

    // --- почтовый ящик S31 → BL616 (BSRAM): запись — LINK (clk), чтение — исполнитель --------------------
    reg  [31:0] mb_mem [0:511];
    reg  [8:0]  mb_ra;
    reg  [31:0] mb_q;
    always @(posedge clk) begin
        if (mb_we) mb_mem[mb_waddr] <= mb_wdata;
        mb_q <= mb_mem[mb_ra];
    end

    // --- буфер слияния записей: 8 слов пакета (распределённая память) и маска ------------------------
    reg  [31:0] wc_d [0:7];
    reg         wc_we;
    reg  [2:0]  wc_wa;
    reg  [31:0] wc_wd;
    always @(posedge clk) if (wc_we) wc_d[wc_wa] <= wc_wd;
    reg  [7:0]  wc_m;                    // какие слова пакета записаны
    reg  [17:0] wc_pk;                   // пакет (слово SDRAM / 8)
    wire        wc_v = wc_m != 8'd0;
    // слово записи для моста — в такте wr_take, по его номеру
    assign m_wdata = wc_d[m_wr_idx];
    assign m_wmask = {4{wc_m[m_wr_idx]}};

    // --- исполнитель ------------------------------------------------------------------------------------
    // X_FL / X_FW — запись буфера слияния: запрос, затем 8 слов; X_RD / X_RW — чтение пакета для
    // буфера чтения: запрос, затем 8 слов; X_MB_W / X_MB_D — чтение почтового ящика: адрес, слово
    typedef enum logic [2:0] {X_IDLE, X_TAKE, X_FL, X_FW, X_RD, X_RW, X_MB_W, X_MB_D} xst_t;
    xst_t       xs;
    reg  [20:0] waddr;                   // слово SDRAM следующего слова WRITE
    reg         wsp;                     //   адрес WRITE — не SDRAM (слово ответа)
    reg  [20:0] raddr;                   // слово SDRAM, которое чтение ждёт следующим
    reg  [2:0]  rk;                      // слово пакета чтения, которое придёт следующим
    reg  [2:0]  fk;                      // слов записи моста взято − 1
    reg         r_done;                  // запрос чтения выполнен (остаток пакета — мимо)
    reg  [8:0]  r_i, r_last;
    reg  [3:0]  r_pend;                  // запросов чтения в очереди и в работе
    reg  [7:0]  q_idle;                  // тактов очередь пуста (для записи неполного пакета)
    reg         ovf;
    reg         door_new;
    reg  [7:0]  door_cnt;

    wire q_empty = q_cnt == 10'd0;
    wire idle    = q_empty && xs == X_IDLE && !wc_v;
    wire r_inc   = push && spi_kind == EV_RREQ;
    reg  r_dec;

    function automatic logic [9:0] q_free(input logic [9:0] n);
        q_free = 10'd512 - n;
    endfunction

    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            q_wr <= '0; q_rd <= '0; q_cnt <= '0; pop <= 1'b0;
            rb_we <= 1'b0; rb_wa <= '0; rb_wd <= '0;
            wc_we <= 1'b0; wc_wa <= '0; wc_wd <= '0; wc_m <= '0; wc_pk <= '0;
            xs <= X_IDLE; waddr <= '0; wsp <= 1'b0; raddr <= '0; rk <= '0; fk <= '0; r_done <= 1'b0;
            r_i <= '0; r_last <= '0; r_pend <= '0; r_dec <= 1'b0; q_idle <= '0;
            mb_ra <= '0; m_req <= 1'b0; m_we <= 1'b0; m_addr <= '0;
            ovf <= 1'b0; st_vec <= '0; info <= '0; door <= '0; door_new <= 1'b0; door_cnt <= '0;
        end else begin
            rb_we <= 1'b0;
            wc_we <= 1'b0;
            pop   <= 1'b0;
            r_dec <= 1'b0;

            // задание S31; снимок STATUS — его «взял» BL616
            if (door_we) begin
                door     <= door_wd;
                door_cnt <= door_cnt + 8'd1;
            end
            if (ev && spi_kind == EV_SNAP) begin
                st_vec <= {16'd0, 6'd0, q_free(q_cnt), 32'd0, door, door_cnt,
                           {boot, 3'd0, ovf, door_new, idle, r_pend == 4'd0},
                           8'h01, 8'hC5};
            end
            if (door_we) door_new <= 1'b1;
            else if (ev && spi_kind == EV_SNAP) door_new <= 1'b0;

            // событие — в очередь (очередь полна — переполнение, слово отброшено)
            if (ev && spi_kind != EV_SNAP) begin
                if (q_cnt == 10'd512) ovf <= 1'b1;
                else q_wr <= q_wr + 9'd1;
            end
            q_cnt  <= q_cnt + (push ? 10'd1 : 10'd0) - (pop ? 10'd1 : 10'd0);
            r_pend <= r_pend + (r_inc ? 4'd1 : 4'd0) - (r_dec ? 4'd1 : 4'd0);
            q_idle <= q_empty ? (q_idle == 8'hFF ? q_idle : q_idle + 8'd1) : 8'd0;

            case (xs)
                X_IDLE:
                    // голова очереди (q_q) уже прочитана: её слово записано раньше, чем q_cnt стал
                    // не 0, а после снятия прошлой проходит такт X_IDLE
                    if (!q_empty && !pop) xs <= X_TAKE;
                    else if (wc_v && q_idle == 8'hFF) xs <= X_FL;   // конец посылки — неполный пакет
                X_TAKE:
                    case (q_q[33:32])
                        EV_ADDR: begin
                            waddr <= q_q[22:2];
                            wsp   <= q_q[23];
                            pop   <= 1'b1;
                            q_rd  <= q_rd + 9'd1;
                            xs    <= X_IDLE;
                        end
                        EV_WORD:
                            if (wsp) begin
                                // слово ответа — после всех слов до него
                                if (wc_v) xs <= X_FL;
                                else begin
                                    info <= q_q[31:0];
                                    pop  <= 1'b1;
                                    q_rd <= q_rd + 9'd1;
                                    xs   <= X_IDLE;
                                end
                            end else if (wc_v && wc_pk != waddr[20:3]) begin
                                xs <= X_FL;                          // другой пакет — сначала этот
                            end else begin
                                wc_we <= 1'b1;
                                wc_wa <= waddr[2:0];
                                wc_wd <= q_q[31:0];
                                wc_m[waddr[2:0]] <= 1'b1;
                                wc_pk <= waddr[20:3];
                                waddr <= waddr + 21'd1;
                                pop   <= 1'b1;
                                q_rd  <= q_rd + 9'd1;
                                if (waddr[2:0] == 3'd7) xs <= X_FL;   // пакет полон
                                else                    xs <= X_IDLE;
                            end
                        default:                                     // EV_RREQ
                            if (wc_v) xs <= X_FL;                    // чтение видит прошлые записи
                            else begin
                                pop    <= 1'b1;
                                q_rd   <= q_rd + 9'd1;
                                r_i    <= '0;
                                r_last <= {1'b0, q_q[31:24]};
                                if (q_q[23]) begin                   // почтовый ящик
                                    mb_ra <= q_q[10:2];
                                    xs    <= X_MB_W;
                                end else begin
                                    raddr  <= q_q[22:2];
                                    r_done <= 1'b0;
                                    xs     <= X_RD;
                                end
                            end
                    endcase
                X_FL: begin
                    // запись буфера слияния одним пакетом
                    m_req  <= 1'b1;
                    m_we   <= 1'b1;
                    m_addr <= {wc_pk, 3'd0};
                    fk     <= '0;
                    if (m_req && m_ack) begin
                        m_req <= 1'b0;
                        xs    <= X_FW;
                    end
                end
                X_FW:
                    if (m_wr_take) begin
                        fk <= fk + 3'd1;
                        if (fk == 3'd7) begin
                            wc_m <= '0;
                            xs   <= X_IDLE;
                        end
                    end
                X_RD: begin
                    // чтение пакета, где лежит слово raddr
                    m_req  <= 1'b1;
                    m_we   <= 1'b0;
                    m_addr <= {raddr[20:3], 3'd0};
                    rk     <= '0;
                    if (m_req && m_ack) begin
                        m_req <= 1'b0;
                        xs    <= X_RW;
                    end
                end
                X_RW:
                    if (m_rd_valid) begin
                        rk <= rk + 3'd1;
                        if (!r_done && rk == raddr[2:0]) begin
                            rb_we <= 1'b1;
                            rb_wa <= r_i;
                            rb_wd <= m_rd_data;
                            raddr <= raddr + 21'd1;
                            r_i   <= r_i + 9'd1;
                            if (r_i == r_last) begin
                                r_done <= 1'b1;
                                r_dec  <= 1'b1;
                            end
                        end
                        // конец пакета: следующий (raddr уже в нём) или конец чтения
                        if (rk == 3'd7) begin
                            if (r_done || (rk == raddr[2:0] && r_i == r_last)) xs <= X_IDLE;
                            else                                               xs <= X_RD;
                        end
                    end
                X_MB_W:
                    xs <= X_MB_D;
                X_MB_D: begin
                    rb_we <= 1'b1;
                    rb_wa <= r_i;
                    rb_wd <= mb_q;
                    if (r_i == r_last) begin
                        r_dec <= 1'b1;
                        xs    <= X_IDLE;
                    end else begin
                        r_i   <= r_i + 9'd1;
                        mb_ra <= mb_ra + 9'd1;
                        xs    <= X_MB_W;
                    end
                end
                default: xs <= X_IDLE;
            endcase
        end
    end

    assign irq_n    = !(door_new || boot);
    assign overflow = ovf;

    initial tg_s = 3'b000;
endmodule
