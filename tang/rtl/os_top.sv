// SPDX-License-Identifier: Apache-2.0
//
// Верхний модуль ядра ОС для Tang Nano 20K на плате VDAC4 (этапы 1 и 8, GPU2D.md разделы 13–15).
//
// ВЫВОДЫ. Порты — те же, что у ts_fb_hdmi_top: ядро собирается с тем же файлом выводов
// shared/constraints/ts_fb_hdmi_top.cst. С этапа 8 в работе карта microSD Tang и BL616 (SPI и
// прерывание). Выводы, которыми ядро ОС не пользуется, держат безопасные уровни, как у ядер FT812
// и видео без Evo: выходы к Evo — в покое, flash Tang не выбрана (мост к ней убран 18.12.2026).
// Независимость от разводки (GPU2D.md, раздел 14) начнётся с порта HOST: сейчас он — LINK на QSPI.
//
// ТАКТЫ (обе PLL — от кварца 27 МГц):
//   PLL 1 (fb_pll_xtal, HD): 371,25 МГц — сериализаторы TMDS; ÷5 — точки 74,25 МГц;
//   PLL 2 (os_pll_sd):       121,5 МГц — контроллер SDRAM; ÷2 — clk_mem 60,75 МГц; CLKOUTP — клок
//                            микросхемы SDRAM со сдвигом, который после включения подбирает
//                            sdram_train (схема ядра FT812 1.38+, на плате с 27.10.2026).
// СЛОТ. Ядро ОС живёт в слоте 4 flash Tang (0x400000; слоты 0–3 заняты: TS-Config, FT812,
// шрифты FT812, ядро видео). Номер слота ядро только сообщает в регистре BOOT; адрес перехода
// битстрима (gowin_os.tcl) — 0: по BOOT ПЛИС возвращается в слот 0.
//
module os_top #(
    parameter logic [7:0] BOOT_SLOT = 8'd4,
    parameter logic [7:0] BOOT_NEXT = 8'd0
) (
    input  wire        clk27,

    output tri         reconfig_n,

    // видео с carrier (ядру ОС не нужно)
    input  wire        pclk_in,
    input  wire [7:0]  mux_d,
    input  wire        hsync_in,
    input  wire        vsync_in,
    input  wire        m_sel,
    output wire        mux_sel,

    // SPI Evo для FT812 (ядру ОС не нужно)
    output wire        ft_int_n,
    input  wire        ft_sck,
    input  wire        ft_cs_n,
    input  wire        ft_mosi,
    output wire        ft_miso,

    // BL616 (сопроцессор, этап 8)
    input  wire        cp_sck,
    input  wire        cp_cs_n,
    input  wire        cp_mosi,
    output wire        cp_miso,
    output wire        cp_irq_n,

    // LINK к ESP
    input  wire        link_sck,
    input  wire        link_cs_n,
    inout  wire [3:0]  link_io,
    output tri         link_irq_n,

    // flash Tang (ядру ОС не нужна: выводы в покое)
    output wire        flash_sck,
    output wire        flash_cs_n,
    output wire        flash_mosi,
    input  wire        flash_miso,

    // microSD Tang (порт карты, этап 8)
    output wire        sd_cs_n,
    output wire        sd_mosi,
    output wire        sd_sck,
    input  wire        sd_miso,

    input  wire [1:0]  btn,
    output wire        pa_en,

    output wire        tmds_clk_p,
    output wire        tmds_clk_n,
    output wire [2:0]  tmds_data_p,
    output wire [2:0]  tmds_data_n,

    output wire        O_sdram_clk,
    output wire        O_sdram_cke,
    output wire        O_sdram_cs_n,
    output wire        O_sdram_cas_n,
    output wire        O_sdram_ras_n,
    output wire        O_sdram_wen_n,
    output wire [3:0]  O_sdram_dqm,
    output wire [10:0] O_sdram_addr,
    output wire [1:0]  O_sdram_ba,
    inout  wire [31:0] IO_sdram_dq
);
    // ------------------------------------------------------------------
    // Такты и сбросы
    // ------------------------------------------------------------------
    wire clk_serial, pixel_clk, clk_sd, clk_mem, sdram_clk_p;
    wire lock_xtal, lock_mem;
    wire unused_mem_x, unused_sd_x;
    wire [3:0] sd_phase;

    fb_pll_xtal #(.HD(1'b1), .OUT768(1'b0)) pll_xtal (
        .clkin(clk27), .reset(1'b0),
        .clk_serial(clk_serial), .clk_mem(unused_mem_x), .clk_sd(unused_sd_x), .lock(lock_xtal)
    );
    ts_clkdiv5 clkdiv (.hclkin(clk_serial), .resetn(lock_xtal), .clkout(pixel_clk));
    localparam int SD_MUL = 9, SD_DIV = 2;         // такт SDRAM = 27 МГц × SD_MUL / SD_DIV
    os_pll_sd #(.MUL(SD_MUL), .DIV(SD_DIV)) pll_sd (.clkin(clk27), .phase(sd_phase), .clk_sd(clk_sd), .clk_mem(clk_mem),
                      .clkoutp(sdram_clk_p), .lock(lock_mem));

    // Сброс каждого домена снимается через 4 такта после захвата своей PLL. Начальный ноль — как у
    // триггеров ПЛИС после загрузки: сброс действует с самого начала, даже если LOCK ни разу не
    // падал (без этого в симуляции сдвиговые регистры начинали с x и ядро не сбрасывалось вовсе).
    reg [3:0] rst_mem_sr = '0, rst_sd_sr = '0, rst_pix_sr = '0;
    always_ff @(posedge clk_mem or negedge lock_mem)
        if (!lock_mem) rst_mem_sr <= '0; else rst_mem_sr <= {rst_mem_sr[2:0], 1'b1};
    always_ff @(posedge clk_sd or negedge lock_mem)
        if (!lock_mem) rst_sd_sr <= '0; else rst_sd_sr <= {rst_sd_sr[2:0], 1'b1};
    always_ff @(posedge pixel_clk or negedge lock_xtal)
        if (!lock_xtal) rst_pix_sr <= '0; else rst_pix_sr <= {rst_pix_sr[2:0], 1'b1};

    // ------------------------------------------------------------------
    // Ядро
    // ------------------------------------------------------------------
    wire [31:0] dq_out;
    wire        dq_oe;
    wire [3:0]  link_io_out;
    wire        link_io_oe;
    wire [9:0]  t_blue, t_green, t_red;
    wire        boot_req;

    os_core #(.SD_KHZ(27_000 * SD_MUL / SD_DIV), .BOOT_SLOT(BOOT_SLOT), .BOOT_NEXT(BOOT_NEXT)) core (
        .clk_mem(clk_mem), .rst_mem_n(rst_mem_sr[3]),
        .clk_sd(clk_sd), .rst_sd_n(rst_sd_sr[3]),
        .pixel_clk(pixel_clk), .rst_pix_n(rst_pix_sr[3]),
        .link_sck(link_sck), .link_cs_n(link_cs_n),
        .link_io_in(link_io), .link_io_out(link_io_out), .link_io_oe(link_io_oe),
        .boot_req(boot_req), .m_sel(m_sel),
        .sd_cs_n(sd_cs_n), .sd_sck(sd_sck), .sd_mosi(sd_mosi), .sd_miso(sd_miso),
        .cp_sck(cp_sck), .cp_cs_n(cp_cs_n), .cp_mosi(cp_mosi), .cp_miso(cp_miso), .cp_irq_n(cp_irq_n),
        .sdram_cs_n(O_sdram_cs_n), .sdram_ras_n(O_sdram_ras_n), .sdram_cas_n(O_sdram_cas_n),
        .sdram_we_n(O_sdram_wen_n), .sdram_a(O_sdram_addr), .sdram_ba(O_sdram_ba),
        .sdram_dqm(O_sdram_dqm), .sdram_dq_out(dq_out), .sdram_dq_oe(dq_oe),
        .sdram_dq_in(IO_sdram_dq), .sdram_phase(sd_phase),
        .tmds_blue(t_blue), .tmds_green(t_green), .tmds_red(t_red)
    );

    assign IO_sdram_dq = dq_oe ? dq_out : 32'hzzzz_zzzz;
    assign O_sdram_cke = 1'b1;
    assign O_sdram_clk = sdram_clk_p;
    assign link_io     = link_io_oe ? link_io_out : 4'hz;

    tmds_serializer_gowin serializer (
        .pixel_clk(pixel_clk), .serial_clk(clk_serial), .reset(~rst_pix_sr[3]),
        .channel0(t_blue), .channel1(t_green), .channel2(t_red),
        .tmds_clk_p(tmds_clk_p), .tmds_clk_n(tmds_clk_n),
        .tmds_data_p(tmds_data_p), .tmds_data_n(tmds_data_n)
    );

    // ------------------------------------------------------------------
    // Выводы, которыми ядро ОС пока не пользуется: покой
    // ------------------------------------------------------------------
    assign mux_sel    = 1'b0;
    assign ft_int_n   = 1'b1;
    assign ft_miso    = 1'b0;
    assign pa_en      = 1'b0;
    // flash Tang: CS неактивен — микросхему читает только загрузка ПЛИС; MISO не используется
    assign flash_sck  = 1'b0;
    assign flash_cs_n = 1'b1;
    assign flash_mosi = 1'b0;
    // LINK_IRQ_N не ведём: неактивную единицу держит подтяжка на Tang (как у других ядер)
    assign link_irq_n = 1'bz;
    // RECONFIG_N: открытый сток, по BOOT — 0
    assign reconfig_n = boot_req ? 1'b0 : 1'bz;
endmodule
