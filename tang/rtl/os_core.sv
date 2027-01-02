// SPDX-License-Identifier: Apache-2.0
//
// Ядро ОС для Tang Nano 20K, этапы 1–5, 7 и 8 (GPU2D.md, раздел 16): вывод HDMI
// 1280×720 с плоскостями вывода и указателем мыши, LINK к ESP, быстрая SDRAM, 2D-ускоритель:
// таблица поверхностей, отсечение, быстрые пути FILL/COPY/UPLOAD, конвейер «покрытие × краска ×
// смешивание» (RECT, MASK, TEXT, круглые фигуры SHAPE, контуры TILE, градиенты, картинка IMAGE),
// FLIP, MARK, PLANE; порты карты microSD Tang и BL616.
//
// СОСТАВ
//   fb_link     — ведомый QSPI LINK (общий с другими ядрами): регистры и окно очереди команд;
//   os_cmdq     — очередь команд, 512 слов;
//   os_gpu      — 2D-ускоритель: разбор команд, состояние, отсечение (команды — в его начале);
//   os_fast     — быстрые пути ускорителя: заливка, копирование, выгрузка;
//   os_draw     — конвейер рисования: покрытие × краска × смешивание, точка за такт;
//   os_scan     — развёртка 720p60/50, рабочая область 100/95/90 %, подкачка строк, четыре
//                 плоскости вывода и указатель мыши поверх кадра (этап 7, команда PLANE);
//   os_sdcard   — мост к microSD Tang (SPI, кольцо): команды и блоки — S31 по LINK,
//                 поток STREAM — в SDRAM (os_sddma) мимо LINK;
//   cp_spi, os_cplink — связь с BL616: SPI (общий приёмник, ядро FT812) и доступ BL616 к SDRAM;
//   sd_bridge   — мост клиентов (clk_mem) к контроллеру на удвоенном такте (общий, ядро FT812);
//   sdram_train — контроллер SDRAM 121,5 МГц с подбором сдвига клока микросхемы (общий, ядро FT812);
//   os_hdmi_tx  — слова TMDS с пакетом AVI InfoFrame (копия hdmi_tx с VIC на ходу).
//
// ДОМЕНЫ: clk_mem 60,75 МГц — регистры, очередь, ускоритель, подкачка строк, порты карты и
// BL616; clk_sd 121,5 МГц — контроллер SDRAM; pixel_clk 74,25 МГц — развёртка и TMDS; link_sck —
// сдвиговые регистры LINK и чтение окна RX карты; cp_sck — приёмник SPI BL616 и чтение его буфера.
//
// КАРТА LINK (номер 32-битного слова; байтовый адрес = номер × 4)
//   чтение:
//     0x00 ID          0x56444334 «VDC4», как у всех ядер VDAC4
//     0x01 VERSION     {личность 0x10 — ядро ОС, протокол LINK 0x01, версия 0x000D — UPLOAD4 сглаживает швы
//                      блоков, стол под видео не подкачивается; 0x000C — UPLOAD4; 0x000B — увеличение
//                      RGB565 на плоскости 1 при развёртке; 0x000A — вывод держит
//                      SDRAM от ускорителя, пока подкачивает строку, — os_scan m_hold;
//                      0x0009 — этап 8: порты карты и BL616; 0x0008 — этап 7: плоскости вывода и указатель мыши,
//                      PLANE; 0x0007 — картинка 1 : 1 IMAGE;
//                      0x0006 — градиенты GRADIENT, PAINT_GRAD; 0x0005 — этап 4, контуры TILE;
//                      0x0004 — этап 3, круглые фигуры SHAPE; 0x0003 — этап 2)}
//     0x02 STATUS      0 SDRAM готова; 1 ускоритель свободен (очередь пуста, команд нет);
//                      2 ждёт смены кадра (FLIP); 3 ошибка команды — разбор стоит до CTRL;
//                      4 очередь переполнялась; 5 выводится 60 Гц; 7:6 размер; 8 строка не успела
//                      подкачаться (underrun) с последнего сброса признаков; 12 M_SEL (Evo держит
//                      монитор у VDAC4); 13 взвод сброса Evo — M_SEL был 1: его падение (F12)
//                      перезагрузит ПЛИС в слот 0 (os_evo_reset.sv)
//     0x03 MARK        значение последней исполненной команды MARK
//     0x04 CMD_FREE    [9:0] свободных слов очереди кодом Грея (из 512): значение читается из
//                      другого домена как есть, а код Грея при смене меняет один разряд
//     0x05 FRAMES      выведено кадров
//     0x06 SD_TRAIN    итог подбора SDRAM (sdram_train train_st)
//     0x07 SD_WIN      окно годных сдвигов (train_win)
//     0x08 SCAN_BASE   видимый кадр: начало (слово SDRAM)
//     0x09 SCAN_STRIDE видимый кадр: шаг строки (слов)
//     0x0A UNDERRUN    строк, не успевших подкачаться
//     0x0F SCRATCH     проверка канала
//     0x10 MODE        [0] 60 Гц (после включения — 1); [2:1] размер: 0 — 100 %, 1 — 95 %, 2 — 90 %;
//                      настройки пользователя ставит S31 при запуске (см. НАСТРОЙКИ ВЫВОДА)
//     0x14 CP_DOOR     последнее слово задания BL616
//     0x15 CP_INFO     слово ответа BL616 (BL616 пишет его по адресу 0x800000…, os_cplink)
//     0x16 CP_STAT     0 BL616 не взял задание (IRQ к BL616), 1 очередь связи переполнялась
//     0x18 SD_CTRL     мост к карте: [7:0] полупериод SCK − 1 (в тактах clk_mem), 8 CS активен;
//                      [31:16] такт, десятки кГц
//     0x19 SD_PTR      [8:0] слово буферов TX/RX, с которого идёт обмен; [26:16] байтов блока
//     0x1A SD_STAT     0 занят (и пока последний пакет потока не ушёл в мост SDRAM); 1 не
//                      дождались; 2 STREAM: CRC блока не сошёлся; [15:8] последний байт; [31:16] 0x5D01
//     0x1C SD_DMA      слово SDRAM, куда ляжет следующий пакет потока с карты
//     0x1D…0x1F   расширение карты (SDCARD.md): признак, счётчики, подробности
//     0x800…0x9FF SD_RX  ответ карты (512 слов, байт 0 — старший байт слова)
//     0x3C BOOT        {0x580, …, слот перехода, слот} — как у других ядер (слот 4, переход в 0)
//   запись:
//     0x0F SCRATCH; 0x10 MODE;
//     0x11 CTRL        [0] сброс ускорителя: очередь пуста, разбор с начала, ошибка снята;
//                      [1] снять признаки переполнения и underrun
//     0x14 CP_DOOR     задание BL616: слово — в снимок STATUS BL616, IRQ к BL616 — пока он его
//                      не взял (снимок STATUS)
//     0x18 SD_CTRL, 0x19 SD_PTR — как при чтении; 0x1A SD_CMD — [19:0] N, [22:20] операция: 0 XFER,
//                      1 FILL, 2 WAIT, 3 READ, 4 BUSY, 5 STREAM (os_sdcard.sv); 0x1B SD_STRM —
//                      [11:0] блоков STREAM; 0x1C SD_DMA — [20:3] пакет SDRAM, куда пойдёт поток
//                      STREAM (только пока поток стоит: неполный пакет сбрасывается)
//     0x3C BOOT        0x424F4F54 «BOOT» — перезагрузить ПЛИС по адресу перехода (в слот 0); ПЛИС
//                      перезагружает BL616 (флаг в его STATUS и IRQ), как у ядра FT812
//     0x800…0x9FF      (байты 0x2000…0x27FC) SD_TX: что уйдёт карте (512 слов)
//     0xA00…0xBFF      (байты 0x2800…0x2FFC) почтовый ящик S31 → BL616 (512 слов): BL616 читает
//                      его по адресам 0x800000…
//     0x1E…0x1F       задание серии и освобождение блоков RX
//     0xC00…0xD82     загрузка кольца TX по порядку, вместе с CRC16
//     0x10000…0x1FFFF  (байты 0x40000…0x7FFFF) окно очереди команд: слова транзакции записи любой
//                      длины идут в очередь по порядку; адрес внутри окна не важен
//
// НАСТРОЙКИ ВЫВОДА (50/60 Гц и размер) ядро у себя не хранит. После сброса оно выводит 60 Гц, 100 %,
// а выбранные пользователем значения хранит S31 и при запуске пишет их в MODE. Мост к flash Tang и
// чтение настроек из неё сразу после сброса (fb_flash, как у TS-Config) были на этапе 8 и убраны
// 18.12.2026: так освободилось ~400 ячеек логики, а такту clk_mem появился запас. Выводы flash Tang
// держит в покое os_top.
//
// SDRAM: четыре клиента моста — вывод (метка 0, первым), поток с карты (2), BL616 (3), ускоритель
// (1, последним: двум портам нужны единицы процентов тактов SDRAM, а ускоритель может занимать
// мост подряд долго).
//
module os_core #(
    parameter logic [7:0] BOOT_SLOT = 8'd4,
    parameter logic [7:0] BOOT_NEXT = 8'd0,
    parameter int         SD_KHZ    = 121_500,      // такт контроллера SDRAM, кГц; clk_mem — половина
    parameter int         SDRAM_INIT_US = 200,
    parameter logic [3:0] DEF_SD_PHASE  = 4'd12
) (
    input  wire        clk_mem,
    input  wire        rst_mem_n,
    input  wire        clk_sd,
    input  wire        rst_sd_n,
    input  wire        pixel_clk,
    input  wire        rst_pix_n,

    // LINK
    input  wire        link_sck,
    input  wire        link_cs_n,
    input  wire [3:0]  link_io_in,
    output wire [3:0]  link_io_out,
    output wire        link_io_oe,

    output reg         boot_req,
    input  wire        m_sel,          // FPGA73: Evo держит монитор у VDAC4 (VCONFIG #04); 0 после сброса Evo

    // microSD Tang (режим SPI)
    output wire        sd_cs_n,
    output wire        sd_sck,
    output wire        sd_mosi,
    input  wire        sd_miso,

    // BL616: SPI (BL616 — ведущий) и прерывание
    input  wire        cp_sck,
    input  wire        cp_cs_n,
    input  wire        cp_mosi,
    output wire        cp_miso,
    output wire        cp_irq_n,

    // SDRAM
    output wire        sdram_cs_n,
    output wire        sdram_ras_n,
    output wire        sdram_cas_n,
    output wire        sdram_we_n,
    output wire [10:0] sdram_a,
    output wire [1:0]  sdram_ba,
    output wire [3:0]  sdram_dqm,
    output wire [31:0] sdram_dq_out,
    output wire        sdram_dq_oe,
    input  wire [31:0] sdram_dq_in,
    output wire [3:0]  sdram_phase,      // сдвиг клока микросхемы (PSDA os_pll_sd)

    // TMDS
    output wire [9:0]  tmds_blue,
    output wire [9:0]  tmds_green,
    output wire [9:0]  tmds_red
);
    // ------------------------------------------------------------------
    // LINK
    // ------------------------------------------------------------------
    wire        lk_wr_stb;
    wire [17:0] lk_wr_addr;
    wire [31:0] lk_wr_data;
    wire [11:0] lk_rd_addr;
    reg  [31:0] lk_rd_data;

    fb_link #(.DUMMY(8)) link (
        .sck(link_sck), .cs_n(link_cs_n), .io_in(link_io_in), .io_out(link_io_out), .io_oe(link_io_oe),
        .clk(clk_mem), .rst_n(rst_mem_n),
        .wr_stb(lk_wr_stb), .wr_addr(lk_wr_addr), .wr_data(lk_wr_data),
        .rd_addr(lk_rd_addr), .rd_data(lk_rd_data)
    );

    wire lk_reg  = lk_wr_stb && lk_wr_addr[17:8] == '0;
    wire lk_fifo = lk_wr_stb && lk_wr_addr[17:16] == 2'b01;

    // ------------------------------------------------------------------
    // Регистры (домен clk_mem)
    // ------------------------------------------------------------------
    reg  [31:0] scratch;
    reg         mode60;
    reg  [1:0]  size;
    reg         q_flush;                  // такт: сброс ускорителя (CTRL 0)
    reg         ovf_seen, und_seen;
    reg  [31:0] frames, underruns;
    reg         flip_pend;
    reg  [20:0] cur_base, pend_base;
    reg  [11:0] cur_stride, pend_stride;
    wire        mem_ready;
    wire        q_overflow, scan_underrun, vblank;
    wire        flip_set;
    wire [20:0] flip_base;
    wire [11:0] flip_stride;
    // слой вывода (PLANE): os_gpu → os_scan
    wire        pl_win, pl_we, pl_on, pl_fmt, pl_sub;
    wire [2:0]  pl_k;
    wire [7:0]  pl_opac;
    wire [20:0] pl_start;
    wire [31:0] pl_stride;
    wire [10:0] pl_dx, pl_w;
    wire [9:0]  pl_dy, pl_h;

    // Сброс Evo (F12): M_SEL был 1 и упал — в слот 0, как по записи «BOOT»
    wire evo_msel, evo_armed, evo_reset;
    os_evo_reset evo (
        .clk(clk_mem), .rst_n(rst_mem_n), .m_sel(m_sel),
        .m_sel_s(evo_msel), .armed(evo_armed), .req(evo_reset)
    );

    always_ff @(posedge clk_mem or negedge rst_mem_n) begin
        if (!rst_mem_n) begin
            scratch <= '0; mode60 <= 1'b1; size <= '0; q_flush <= 1'b0; boot_req <= 1'b0;
            ovf_seen <= 1'b0; und_seen <= 1'b0; frames <= '0; underruns <= '0;
            flip_pend <= 1'b0; cur_base <= '0; pend_base <= '0; cur_stride <= 12'd640; pend_stride <= 12'd640;
        end else begin
            q_flush <= 1'b0;
            if (lk_reg) begin
                case (lk_wr_addr[7:0])
                    8'h0F: scratch <= lk_wr_data;
                    8'h10: begin mode60 <= lk_wr_data[0]; size <= lk_wr_data[2:1]; end
                    8'h11: begin
                        if (lk_wr_data[0]) q_flush <= 1'b1;
                        if (lk_wr_data[1]) begin ovf_seen <= 1'b0; und_seen <= 1'b0; end
                    end
                    8'h3C: if (lk_wr_data == 32'h424F_4F54) boot_req <= 1'b1;
                    default: ;
                endcase
            end
            if (evo_reset) boot_req <= 1'b1;
            if (q_overflow) ovf_seen <= 1'b1;
            if (scan_underrun) begin
                und_seen  <= 1'b1;
                underruns <= underruns + 32'd1;
            end
            // смена кадра: новый кадр ждёт начала гашения; os_scan берёт base и stride в тот же такт
            if (vblank) begin
                frames <= frames + 32'd1;
                if (flip_pend) begin
                    cur_base   <= pend_base;
                    cur_stride <= pend_stride;
                    flip_pend  <= 1'b0;
                end
            end
            if (flip_set) begin
                pend_base   <= flip_base;
                pend_stride <= flip_stride;
                flip_pend   <= 1'b1;
            end
        end
    end
    // кадр, который возьмёт os_scan в начале гашения
    wire [20:0] scan_base   = flip_pend ? pend_base : cur_base;
    wire [11:0] scan_stride = flip_pend ? pend_stride : cur_stride;

    // ------------------------------------------------------------------
    // Очередь команд и ускоритель
    // ------------------------------------------------------------------
    wire [9:0]  q_used;
    wire        q_valid, q_pop;
    wire [31:0] q_data;
    os_cmdq #(.AW(9)) cmdq (
        .clk(clk_mem), .rst_n(rst_mem_n), .flush(q_flush),
        .push(lk_fifo), .push_data(lk_wr_data), .overflow(q_overflow),
        .used(q_used), .q_valid(q_valid), .q_data(q_data), .q_pop(q_pop)
    );
    wire [9:0] q_free = 10'd512 - q_used;
    wire [9:0] q_free_gray = q_free ^ (q_free >> 1);

    wire        b_req, b_we, b_ack, b_wr_take, b_rd_valid, b_idle, b_err;
    wire [20:0] b_addr;
    wire [2:0]  b_len;
    wire [31:0] b_wdata, b_mark;
    wire [3:0]  b_wmask;
    wire [31:0] sd_rd_data;
    os_gpu blit (
        .clk(clk_mem), .rst_n(rst_mem_n), .abort(q_flush),
        .q_valid(q_valid), .q_data(q_data), .q_pop(q_pop),
        .flip_set(flip_set), .flip_base(flip_base), .flip_stride(flip_stride), .flip_pend(flip_pend),
        .mark(b_mark), .idle(b_idle), .err(b_err),
        .pl_win(pl_win), .pl_we(pl_we), .pl_k(pl_k), .pl_on(pl_on), .pl_fmt(pl_fmt), .pl_opac(pl_opac),
        .pl_start(pl_start), .pl_sub(pl_sub), .pl_stride(pl_stride),
        .pl_dx(pl_dx), .pl_dy(pl_dy), .pl_w(pl_w), .pl_h(pl_h),
        .m_req(b_req), .m_we(b_we), .m_addr(b_addr), .m_len(b_len), .m_ack(b_ack),
        .m_wr_take(b_wr_take), .m_wdata(b_wdata), .m_wmask(b_wmask),
        .m_rd_valid(b_rd_valid), .m_rd_data(sd_rd_data)
    );
    wire blit_idle = b_idle && !q_valid && q_used == '0;

    // ------------------------------------------------------------------
    // Вывод
    // ------------------------------------------------------------------
    wire        s_req, s_ack, s_rd_valid, s_hold;
    wire [20:0] s_addr;
    wire [2:0]  s_len;
    wire [7:0]  vr, vg, vb;
    wire        vde, vhs, vvs, vic60;
    os_scan scan (
        .pixel_clk(pixel_clk), .rst_pix_n(rst_pix_n),
        .r(vr), .g(vg), .b(vb), .de(vde), .hs(vhs), .vs(vvs), .vic60_pix(vic60),
        .clk(clk_mem), .rst_n(rst_mem_n), .mem_ready(mem_ready), .mode60(mode60), .size(size),
        .base(scan_base), .stride(scan_stride), .vblank_stb(vblank), .underrun(scan_underrun), .m_hold(s_hold),
        .pl_we(pl_we), .pl_k(pl_k), .pl_on(pl_on), .pl_fmt(pl_fmt), .pl_opac(pl_opac),
        .pl_start(pl_start), .pl_sub(pl_sub), .pl_stride(pl_stride),
        .pl_dx(pl_dx), .pl_dy(pl_dy), .pl_w(pl_w), .pl_h(pl_h), .pl_win(pl_win),
        .m_req(s_req), .m_addr(s_addr), .m_len(s_len), .m_ack(s_ack),
        .m_rd_valid(s_rd_valid), .m_rd_data(sd_rd_data)
    );

    os_hdmi_tx #(.HDMI(1'b1), .VS_HIGH(1'b1), .PIC_AR(2'b10)) hdmi (
        .pixel_clk(pixel_clk), .reset_n(rst_pix_n), .vic60(vic60),
        .r(vr), .g(vg), .b(vb), .de(vde), .hs(vhs), .vs(vvs),
        .tmds_blue(tmds_blue), .tmds_green(tmds_green), .tmds_red(tmds_red)
    );

    // ответы моста SDRAM (ниже) — нужны клиентам раньше
    wire        sd_ack, sd_wr_take, sd_rd_valid;
    wire [2:0]  sd_ack_tag, sd_wr_tag, sd_rd_tag;
    wire [5:0]  sd_wr_idx, sd_rd_idx;

    // ------------------------------------------------------------------
    // Порт карты microSD Tang: мост os_sdcard (команды и блоки — S31 по LINK) и поток STREAM в SDRAM
    // ------------------------------------------------------------------
    wire [31:0] sd_ctrl_rd, sd_ptr_rd, sd_stat, sd_rx_q;
    wire        r_valid, r_ready;
    wire [31:0] r_data;
    wire [31:0] sd_progress, sd_detail;
    os_sdcard #(.CLK_KHZ(SD_KHZ / 2)) sdspi (
        .clk(clk_mem), .rst_n(rst_mem_n),
        .sd_cs_n(sd_cs_n), .sd_sck(sd_sck), .sd_mosi(sd_mosi), .sd_miso(sd_miso),
        .ctrl_we(lk_reg && lk_wr_addr[7:0] == 8'h18), .ptr_we(lk_reg && lk_wr_addr[7:0] == 8'h19),
        .cmd_we(lk_reg && lk_wr_addr[7:0] == 8'h1A), .strm_we(lk_reg && lk_wr_addr[7:0] == 8'h1B),
        .batch_we(lk_reg && lk_wr_addr[7:0] == 8'h1E), .ack_we(lk_reg && lk_wr_addr[7:0] == 8'h1F),
        .progress(sd_progress), .detail(sd_detail),
        .wdata(lk_wr_data),
        .ctrl_rd(sd_ctrl_rd), .ptr_rd(sd_ptr_rd), .status(sd_stat),
        .tx_we(lk_wr_stb && lk_wr_addr[17:9] == 9'd4), .tx_waddr(lk_wr_addr[8:0]), .push(lk_wr_stb && lk_wr_addr[17:9] == 9'd6),
        .rd_clk(link_sck), .rd_addr(lk_rd_addr[8:0]), .rd_q(sd_rx_q),
        .r_valid(r_valid), .r_data(r_data), .r_ready(r_ready)
    );

    wire        d_req, d_ack, d_wr_take;
    wire        d_busy;
    wire [20:0] d_addr, d_ptr;
    wire [31:0] d_wdata;
    os_sddma sddma (
        .clk(clk_mem), .rst_n(rst_mem_n),
        .set(lk_reg && lk_wr_addr[7:0] == 8'h1C), .set_pk(lk_wr_data[20:3]), .ptr(d_ptr), .busy(d_busy),
        .r_valid(r_valid), .r_data(r_data), .r_ready(r_ready),
        .m_req(d_req), .m_addr(d_addr), .m_ack(d_ack), .m_wr_take(d_wr_take),
        .m_wr_idx(sd_wr_idx[2:0]), .m_wdata(d_wdata)
    );

    // ------------------------------------------------------------------
    // Порт BL616: приёмник SPI (домен cp_sck) и связь (clk_mem): доступ к SDRAM, задания, ответ
    // ------------------------------------------------------------------
    wire         cp_tg;
    wire [1:0]   cp_kind;
    wire [31:0]  cp_data, cp_rb_q, cp_door, cp_info;
    wire [127:0] cp_st;
    wire [8:0]   cp_rb_addr;
    wire         cp_ovf;
    cp_spi cpspi (
        .sck(cp_sck), .cs_n(cp_cs_n), .mosi(cp_mosi), .miso(cp_miso),
        .tg(cp_tg), .ev_kind(cp_kind), .ev_data(cp_data),
        .st_vec(cp_st), .rb_addr(cp_rb_addr), .rb_q(cp_rb_q)
    );

    wire        p_req, p_we, p_ack, p_wr_take, p_rd_valid;
    wire [20:0] p_addr;
    wire [31:0] p_wdata;
    wire [3:0]  p_wmask;
    os_cplink cplink (
        .clk(clk_mem), .rst_n(rst_mem_n),
        .sck(cp_sck), .spi_tg(cp_tg), .spi_kind(cp_kind), .spi_data(cp_data),
        .st_vec(cp_st), .rb_addr(cp_rb_addr), .rb_q(cp_rb_q),
        .door_we(lk_reg && lk_wr_addr[7:0] == 8'h14), .door_wd(lk_wr_data), .door(cp_door),
        .info(cp_info),
        .mb_we(lk_wr_stb && lk_wr_addr[17:9] == 9'd5), .mb_waddr(lk_wr_addr[8:0]), .mb_wdata(lk_wr_data),
        .boot(boot_req), .irq_n(cp_irq_n), .overflow(cp_ovf),
        .m_req(p_req), .m_we(p_we), .m_addr(p_addr), .m_ack(p_ack),
        .m_wr_take(p_wr_take), .m_wr_idx(sd_wr_idx[2:0]), .m_wdata(p_wdata), .m_wmask(p_wmask),
        .m_rd_valid(p_rd_valid), .m_rd_data(sd_rd_data)
    );

    // ------------------------------------------------------------------
    // SDRAM: четыре клиента → мост → контроллер. Метки: 0 — вывод, 1 — ускоритель, 2 — поток с
    // карты, 3 — BL616
    // ------------------------------------------------------------------

    // Вывод не ждёт: его запрос — первым; затем поток с карты и BL616 (пакеты по 8 слов), затем
    // ускоритель. Мост принимает запрос в такте take и отвечает ack тактом позже с меткой
    // принятого; пока клиент не увидел свой ack, он держит запрос (а мост в такт ack не принимает).
    // Ускоритель — только пока мост не нужен выводу (s_hold, os_scan: подкачка строки и окно перед
    // ней). Одного приоритета запроса мало: между кусками строки ускоритель ставил в очередь моста
    // свои команды по 64 слова, и строка 1 104 слов не успевала (дема OS2D на плате, 18.12.2026).
    // Запрос ускорителя при этом просто ждёт — как ждал бы занятый мост.
    wire        b_go    = b_req && !s_hold;
    wire        sel_s   = s_req;
    wire        sel_d   = !s_req && d_req;
    wire        sel_p   = !s_req && !d_req && p_req;
    wire        sd_req  = s_req || d_req || p_req || b_go;
    wire        sd_we   = sel_s ? 1'b0 : sel_d ? 1'b1 : sel_p ? p_we : b_we;
    wire [20:0] sd_addr = sel_s ? s_addr : sel_d ? d_addr : sel_p ? p_addr : b_addr;
    wire [2:0]  sd_len  = sel_s ? s_len : (sel_d || sel_p) ? 3'd0 : b_len;
    wire [2:0]  sd_tag  = sel_s ? 3'd0 : sel_d ? 3'd2 : sel_p ? 3'd3 : 3'd1;
    assign s_ack      = sd_ack && sd_ack_tag == 3'd0;
    assign b_ack      = sd_ack && sd_ack_tag == 3'd1;
    assign d_ack      = sd_ack && sd_ack_tag == 3'd2;
    assign p_ack      = sd_ack && sd_ack_tag == 3'd3;
    assign s_rd_valid = sd_rd_valid && sd_rd_tag == 3'd0;
    assign b_rd_valid = sd_rd_valid && sd_rd_tag == 3'd1;
    assign p_rd_valid = sd_rd_valid && sd_rd_tag == 3'd3;
    assign b_wr_take  = sd_wr_take && sd_wr_tag == 3'd1;
    assign d_wr_take  = sd_wr_take && sd_wr_tag == 3'd2;
    assign p_wr_take  = sd_wr_take && sd_wr_tag == 3'd3;
    // слово записи — того клиента, чьи слова берёт мост (wr_tag — из регистра моста)
    wire [31:0] sd_wdata = sd_wr_tag == 3'd2 ? d_wdata : sd_wr_tag == 3'd3 ? p_wdata : b_wdata;
    wire [3:0]  sd_wmask = sd_wr_tag == 3'd2 ? 4'hF    : sd_wr_tag == 3'd3 ? p_wmask : b_wmask;

    wire        c_req, c_we, c_ack, c_wr_take, c_rd_valid, c_init, c_tag, c_rd_tag;
    wire [20:0] c_addr;
    wire [2:0]  c_len;
    wire [31:0] c_wdata, c_rd_data;
    wire [3:0]  c_wmask;
    wire [22:0] sd_train_st, sd_train_win;

    // Метка 3'b111 (тексели растеризатора FT812 — своя очередь моста) здесь не встречается
    sd_bridge #(.TAGW(3), .TX_TAG(3'b111), .W2(1'b0), .PREFETCH_HEAD(1'b1)) bridge (
        .clk(clk_mem), .rst_n(rst_mem_n), .clk_sd(clk_sd), .rst_sd_n(rst_sd_n),
        .req(sd_req), .we(sd_we), .addr(sd_addr), .req_len(sd_len), .req_tag(sd_tag),
        .ack(sd_ack), .ack_tag(sd_ack_tag),
        .wr_take(sd_wr_take), .wr_idx(sd_wr_idx), .wr_tag(sd_wr_tag),
        .wdata(sd_wdata), .wmask(sd_wmask), .wdata2(32'd0),
        .rd_valid(sd_rd_valid), .rd_idx(sd_rd_idx), .rd_tag(sd_rd_tag), .rd_data(sd_rd_data),
        .rd_phase(2'd0), .init_done(mem_ready),
        .c_req(c_req), .c_we(c_we), .c_addr(c_addr), .c_len(c_len), .c_ack(c_ack),
        .c_wr_take(c_wr_take), .c_wdata(c_wdata), .c_wmask(c_wmask),
        .c_rd_valid(c_rd_valid), .c_rd_data(c_rd_data), .c_rd_phase(), .c_init_done(c_init),
        .c_tag(c_tag), .c_rd_tag(c_rd_tag)
    );

    // Такты из паспортных времён на 121,5 МГц, как у ядра FT812: tRCD 2, tRP 2, tWR 2, tRFC 8, CL 3
    sdram_train #(.TAGW(1), .CLK_KHZ(SD_KHZ), .CL(3), .T_RCD(2), .T_RP(2), .T_WR(2), .T_RFC(8),
                  .INIT_US(SDRAM_INIT_US), .DEF_PHASE(DEF_SD_PHASE)) sdram (
        .clk(clk_sd), .rst_n(rst_sd_n),
        .req(c_req), .we(c_we), .addr(c_addr), .req_len(c_len), .req_tag(c_tag),
        .ack(c_ack), .op_tag(), .wr_take(c_wr_take), .wr_idx(), .wdata(c_wdata), .wmask(c_wmask),
        .rd_valid(c_rd_valid), .rd_idx(), .rd_data(c_rd_data), .rd_tag(c_rd_tag), .init_done(c_init),
        .phase(sdram_phase), .train_st(sd_train_st), .train_win(sd_train_win),
        .sdram_cs_n(sdram_cs_n), .sdram_ras_n(sdram_ras_n), .sdram_cas_n(sdram_cas_n),
        .sdram_we_n(sdram_we_n), .sdram_a(sdram_a), .sdram_ba(sdram_ba), .sdram_dqm(sdram_dqm),
        .sdram_dq_out(sdram_dq_out), .sdram_dq_oe(sdram_dq_oe), .sdram_dq_in(sdram_dq_in)
    );

    // ------------------------------------------------------------------
    // Чтение регистров LINK: адрес — из домена LINK, значения — из clk_mem как есть
    // ------------------------------------------------------------------
    always_comb begin
        lk_rd_data = 32'd0;
        if (lk_rd_addr[11:9] == 3'b100) begin
            lk_rd_data = sd_rx_q;                 // ответ карты: из BSRAM по фронту SCK LINK
        end else if (lk_rd_addr[11:8] == 4'd0) begin
            case (lk_rd_addr[7:0])
                8'h00: lk_rd_data = 32'h5644_4334;
                8'h01: lk_rd_data = {8'h10, 8'h01, 16'h000D};
                8'h02: lk_rd_data = {18'd0, evo_armed, evo_msel, 3'd0, und_seen, size, mode60, ovf_seen, b_err, flip_pend,
                                     blit_idle, mem_ready};
                8'h03: lk_rd_data = b_mark;
                8'h04: lk_rd_data = {22'd0, q_free_gray};
                8'h05: lk_rd_data = frames;
                8'h06: lk_rd_data = {9'd0, sd_train_st};
                8'h07: lk_rd_data = {9'd0, sd_train_win};
                8'h08: lk_rd_data = {11'd0, cur_base};
                8'h09: lk_rd_data = {20'd0, cur_stride};
                8'h0A: lk_rd_data = underruns;
                8'h0F: lk_rd_data = scratch;
                8'h10: lk_rd_data = {29'd0, size, mode60};
                8'h14: lk_rd_data = cp_door;
                8'h15: lk_rd_data = cp_info;
                8'h16: lk_rd_data = {30'd0, cp_ovf, !cp_irq_n};
                8'h18: lk_rd_data = sd_ctrl_rd;
                8'h19: lk_rd_data = sd_ptr_rd;
                8'h1A: lk_rd_data = {sd_stat[31:1], sd_stat[0] || d_busy};   // занят — и пока поток не в SDRAM
                8'h1D: lk_rd_data = 32'h5344_0103;   // SD, протокол 1, три блока
                8'h1E: lk_rd_data = sd_progress;
                8'h1F: lk_rd_data = sd_detail;
                8'h1C: lk_rd_data = {11'd0, d_ptr};
                8'h3C: lk_rd_data = {11'h580, 1'b0, boot_req, 1'b0, 1'b0, 1'b0, BOOT_NEXT, BOOT_SLOT};
                default: lk_rd_data = 32'd0;
            endcase
        end
    end
endmodule
