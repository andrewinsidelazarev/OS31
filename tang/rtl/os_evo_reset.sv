// SPDX-License-Identifier: Apache-2.0
//
// Сброс Evo (F12) — ядро ОС уходит в слот 0 (TS-Config), как ядра Next и Amiga (next_evo_reset.sv).
//
// КАК ЭТО УЗНАТЬ. Вывод M_SEL (FPGA73) ведёт ПЛИС Evo: это её разряд VCONFIG #04 «монитор — у
// VDAC4». Пусковая программа приложения ESP (ESP App SPG, esp_app.asm) ставит его в 1 до запуска
// приложения и держит, пока приложение работает. Сброс Evo (F12 или кнопка) обнуляет VCONFIG —
// M_SEL падает в 0. Значит: был M_SEL = 1, стал 0 и держится — Evo сбросили, приложения больше нет,
// экран нужно вернуть TS-Config. Тогда ядро само просит перезагрузку ПЛИС (boot — тот же запрос,
// что и запись «BOOT» по LINK: RECONFIG_N, адрес перехода — слот 0).
//
// ВЗВОД. Ядро могут загрузить и без Evo (консоль ESP, стенд), когда M_SEL всё время 0, — тогда
// уходить нельзя. Поэтому сначала взвод: M_SEL = 1 дольше 2^ARM_BIT тактов. Запрос — M_SEL = 0
// дольше 2^FIRE_BIT тактов после взвода: короткие помехи на линии не считаются. Запрос держится до
// перезагрузки ПЛИС. При clk 60,75 МГц: ARM_BIT 19 — ~8,6 мс, FIRE_BIT 22 — ~69 мс.
//
// armed и m_sel — наружу, в STATUS (видно с ESP, что Evo держит монитор).
module os_evo_reset #(
    parameter int ARM_BIT  = 19,
    parameter int FIRE_BIT = 22
) (
    input  wire clk,
    input  wire rst_n,
    input  wire m_sel,          // асинхронно к clk — сначала через триггеры
    output wire m_sel_s,        // M_SEL после синхронизатора
    output reg  armed,          // M_SEL был 1 достаточно долго
    output reg  req             // такт за тактом: Evo сброшена — перезагрузиться в слот 0
);
    (* ASYNC_REG = "TRUE" *) reg [2:0] s;
    reg [FIRE_BIT:0] cnt;       // тактов с последней смены уровня (стоит на 2^FIRE_BIT)

    assign m_sel_s = s[2];

    always_ff @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            s <= 3'b000; cnt <= '0; armed <= 1'b0; req <= 1'b0;
        end else begin
            s <= {s[1:0], m_sel};
            if (s[2] != s[1])
                cnt <= '0;                       // уровень сменился — считать заново
            else if (!cnt[FIRE_BIT])
                cnt <= cnt + 1'b1;
            if (s[2] && cnt[ARM_BIT])
                armed <= 1'b1;
            if (!s[2] && cnt[FIRE_BIT] && armed)
                req <= 1'b1;
        end
    end
endmodule
