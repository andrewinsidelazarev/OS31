// SPDX-License-Identifier: Apache-2.0
//
// Поток с карты microSD Tang — прямо в SDRAM ядра ОС (этап 8; GPU2D.md, раздел 13). Мост к карте
// fb_sdspi в операции STREAM отдаёт слова целых блоков CMD18 (shared/rtl/fb_sdspi.sv); этот
// модуль кладёт их в SDRAM подряд, с адреса, который задал S31 (регистр SD_DMA). Файловая система
// — на S31: он находит кластеры файла, шлёт CMD18 и число блоков, а данные идут мимо LINK и
// мимо S31. Потом ускоритель берёт их как поверхность (COPY, IMAGE), BL616 — чтением SDRAM.
//
// Слова копятся по 8 (пакет SDRAM) и уходят одной записью; пока пакет пишется, поток ждёт
// (r_ready = 0: мост карты держит SCK — режим SPI это допускает; ~20 тактов на 8 слов, а 8 слов
// с карты идут ~1 000 тактов). Блок карты — 128 слов, поэтому пакет всегда полный.
// Адрес — только растёт: S31 задаёт место и следит за ним (регистр SD_DMA читается как адрес
// следующего пакета). Новое место — когда поток стоит: запись SD_DMA сбрасывает и неполный пакет.
// Мост карты кончает STREAM раньше, чем последний пакет уходит в мост SDRAM (~20 тактов): пока
// пакет не пуст, ядро держит «занят» в SD_STAT (busy) — S31, дождавшись конца операции, видит
// SD_DMA уже за последним пакетом, и команда ускорителя после этого читает все слова потока.
//
module os_sddma (
    input  wire        clk,
    input  wire        rst_n,

    input  wire        set,              // такт: новое место (S31, регистр SD_DMA)
    input  wire [17:0] set_pk,           //   пакет SDRAM (слово / 8)
    output wire [20:0] ptr,              // слово SDRAM, куда ляжет следующий пакет
    output wire        busy,             // в пакете есть слова, ещё не взятые мостом

    // поток fb_sdspi
    input  wire        r_valid,
    input  wire [31:0] r_data,
    output wire        r_ready,

    // клиент моста SDRAM (метка выдаётся снаружи): запись пакета 8 слов (m_len = 0)
    output reg         m_req,
    output wire [20:0] m_addr,
    input  wire        m_ack,
    input  wire        m_wr_take,
    input  wire [2:0]  m_wr_idx,
    output wire [31:0] m_wdata
);
    reg  [31:0] buf_d [0:7];             // пакет (распределённая память)
    reg  [3:0]  n;                       // слов в пакете; 8 — полон, идёт запись
    reg  [17:0] pk;                      // пакет SDRAM, куда он уйдёт
    reg         wr;                      // запрос принят, мост берёт слова
    reg  [2:0]  k;                       // слов взято мостом − 1

    assign r_ready = !n[3];
    assign busy    = n != 4'd0;
    assign ptr     = {pk, 3'd0};
    assign m_addr  = {pk, 3'd0};
    assign m_wdata = buf_d[m_wr_idx];

    always @(posedge clk) if (r_valid && r_ready) buf_d[n[2:0]] <= r_data;

    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            n <= '0; pk <= '0; wr <= 1'b0; k <= '0; m_req <= 1'b0;
        end else if (set) begin
            n <= '0; pk <= set_pk; wr <= 1'b0; k <= '0; m_req <= 1'b0;
        end else begin
            if (r_valid && r_ready) begin
                n <= n + 4'd1;
                if (n == 4'd7) m_req <= 1'b1;         // пакет полон — запрос записи
            end
            if (m_req && m_ack) begin
                m_req <= 1'b0;
                wr    <= 1'b1;
                k     <= '0;
            end
            if (wr && m_wr_take) begin
                k <= k + 3'd1;
                if (k == 3'd7) begin                  // мост взял все 8 слов
                    wr <= 1'b0;
                    n  <= '0;
                    pk <= pk + 18'd1;
                end
            end
        end
    end
endmodule
