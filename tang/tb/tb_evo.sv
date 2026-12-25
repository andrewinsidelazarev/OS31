`timescale 1ns/1ps
//
// Стенд os_evo_reset.sv — сброс Evo (F12) уводит ядро ОС в слот 0. Пороги укорочены (ARM_BIT 4 —
// 16 тактов, FIRE_BIT 6 — 64 такта), иначе ждать 70 мс модельного времени.
//
// ЧТО ПРОВЕРЯЕТСЯ
//   1. M_SEL всё время 0 (ядро загрузили без Evo, с консоли ESP) — запроса нет никогда.
//   2. Короткая единица (меньше порога взвода), потом 0 — не взведено, запроса нет.
//   3. M_SEL = 1 долго — взвод; короткий 0 (помеха, меньше порога) и снова 1 — запроса нет.
//   4. M_SEL = 0 дольше порога — запрос; он держится, даже если M_SEL снова 1.
//   5. Сброс снимает всё.
//
// Запуск: sh tang/scripts/run_evo_sim.sh
//
module tb_evo;
    reg clk = 1'b0, rst_n = 1'b0, m_sel = 1'b0;
    always #8 clk = ~clk;                       // ~60 МГц
    wire m_sel_s, armed, req;
    os_evo_reset #(.ARM_BIT(4), .FIRE_BIT(6)) dut (
        .clk(clk), .rst_n(rst_n), .m_sel(m_sel), .m_sel_s(m_sel_s), .armed(armed), .req(req)
    );

    integer errors = 0;
    task automatic expect_state(input bit a, input bit r, input string what);
        begin
            if (armed !== a || req !== r) begin
                $display("ОШИБКА: %0s — взвод %b, запрос %b (ждали %b, %b)", what, armed, req, a, r);
                errors = errors + 1;
            end else $display("  %0s: взвод %b, запрос %b", what, armed, req);
        end
    endtask
    task automatic hold(input bit v, input integer n);
        begin m_sel = v; repeat (n) @(posedge clk); end
    endtask

    initial begin
        $display("=== сброс Evo (os_evo_reset)");
        repeat (3) @(posedge clk);
        rst_n = 1'b1;
        hold(0, 300);
        expect_state(0, 0, "1. M_SEL всё время 0");
        hold(1, 10); hold(0, 200);
        expect_state(0, 0, "2. короткая единица, потом 0");
        hold(1, 40);
        expect_state(1, 0, "3. M_SEL = 1 дольше порога — взвод");
        hold(0, 40); hold(1, 100);
        expect_state(1, 0, "3. помеха 0 короче порога");
        hold(0, 100);
        expect_state(1, 1, "4. M_SEL = 0 дольше порога — запрос");
        hold(1, 100);
        expect_state(1, 1, "4. запрос держится");
        rst_n = 1'b0; @(posedge clk); #1;
        expect_state(0, 0, "5. сброс");
        $display("ошибок: %0d", errors);
        if (errors == 0) $display("ТЕСТ ПРОЙДЕН");
        $finish;
    end
endmodule
