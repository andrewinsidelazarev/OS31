// SPDX-License-Identifier: Apache-2.0
//
// PLL контроллера SDRAM ядра ОС (слот 4). PLL — умножитель частоты: из кварца 27 МГц делает такт
// 27 × MUL / DIV. Этот модуль отделён от общего fb_pll_sd, которым пользуются ядра FT812 и видео: частоту
// ядра ОС можно менять, не трогая их. Меняя MUL и DIV в os_top.sv, поправить и constraints/os_top.sdc.
module os_pll_sd #(
    parameter int MUL = 9,        // такт контроллера = 27 МГц × MUL / DIV
    parameter int DIV = 2
) (
    input  wire       clkin,      // кварц 27 МГц
    input  wire [3:0] phase,      // сдвиг CLKOUTP, 1/16 периода
    output wire       clk_sd,     // 27 × MUL / DIV: при 9 / 2 — 121,5 МГц
    output wire       clk_mem,    // вдвое ниже: 60,75 МГц
    output wire       clkoutp,    // клок микросхемы SDRAM
    output wire       lock
);
`ifndef SIMULATION
    wire gnd = 1'b0;
    wire unused_d3;
    rPLL pll (
        .CLKOUT(clk_sd), .LOCK(lock), .CLKOUTP(clkoutp),
        .CLKOUTD(clk_mem), .CLKOUTD3(unused_d3),
        .RESET(gnd), .RESET_P(gnd), .CLKIN(clkin), .CLKFB(gnd),
        .FBDSEL(6'b0), .IDSEL(6'b0), .ODSEL(6'b0), .PSDA(phase),
        .DUTYDA(phase + 4'd8), .FDLY(4'b1111)        // FDLY 1111 — без тонкой задержки
    );
    defparam pll.FCLKIN = "27";
    defparam pll.IDIV_SEL = DIV - 1;
    defparam pll.FBDIV_SEL = MUL - 1;
    defparam pll.ODIV_SEL = 8;
    defparam pll.DYN_SDIV_SEL = 2;
    defparam pll.CLKOUTD_SRC = "CLKOUT";
    defparam pll.CLKOUTD3_SRC = "CLKOUT";
    defparam pll.DYN_IDIV_SEL = "false";
    defparam pll.DYN_FBDIV_SEL = "false";
    defparam pll.DYN_ODIV_SEL = "false";
    defparam pll.PSDA_SEL = "0000";
    defparam pll.DYN_DA_EN = "true";
    defparam pll.DUTYDA_SEL = "1000";
    defparam pll.CLKFB_SEL = "internal";
    defparam pll.CLKOUT_BYPASS = "false";
    defparam pll.CLKOUTP_BYPASS = "false";
    defparam pll.CLKOUTD_BYPASS = "false";
    defparam pll.DEVICE = "GW2AR-18C";
`else
    reg s = 1'b0, m = 1'b0, p = 1'b0;
    realtime last_edge = 0, period = 0;
    always @(posedge clkin) begin
        if (last_edge != 0) period = $realtime - last_edge;
        last_edge = $realtime;
    end
    always begin
        if (period == 0) #1 s = 1'b0;
        else begin
            #(period * DIV / MUL / 2.0) s = ~s;               // полпериода clk_sd
            if (s) m = ~m;
        end
    end
    always @(s) p <= #(phase * period * DIV / MUL / 16.0) s;  // сдвиг phase/16 периода clk_sd
    assign clk_sd = s;
    assign clk_mem = m;
    assign clkoutp = p;
    assign lock = (period != 0);
`endif
endmodule
