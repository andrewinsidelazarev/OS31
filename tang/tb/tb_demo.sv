// SPDX-License-Identifier: Apache-2.0
//
// Показ: сцена из команд ускорителя ядра ОС → картинка. Ускоритель (os_cmdq + os_gpu) работает с
// той же моделью моста SDRAM, что и стенд tb_gpu (tb/sdram_bridge_model.svh), включая чтение
// вывода кадра 720p60. Эталона здесь нет: правильность проверяет tb_gpu, а этот стенд даёт
// посмотреть глазами, что получилось, и сколько тактов заняла каждая часть сцены.
//
// Вход (папка +dir=…, её готовит scripts/demo_scene.py):
//   demo_cmd.hex   — слова команд по одному в строке (шестнадцатеричные), всего +n=… слов;
//                    части сцены разделены командами MARK 1, 2, 3…
// Выход (в той же папке):
//   demo_mem.hex   — слова SDRAM с 0 по +dump=… (кадр и всё, что выше него);
//   demo_marks.txt — номер MARK и такт, когда он дошёл.
//
module tb_demo;
    localparam real TCLK = 16.461;              // clk_mem 60,75 МГц
    reg clk = 1'b0;
    always #(TCLK / 2.0) clk = ~clk;
    reg rst_n = 1'b0;
    reg abort = 1'b0;

    integer errors = 0;
    task automatic err(input string msg);
        begin
            if (errors < 40) $display("[%0t] ОШИБКА: %0s", $time, msg);
            errors = errors + 1;
        end
    endtask

    // ------------------------------------------------------------------
    // Очередь команд и ускоритель
    // ------------------------------------------------------------------
    reg         push = 1'b0;
    reg  [31:0] push_data = '0;
    wire [9:0]  used;
    wire        q_valid, q_pop, q_ovf;
    wire [31:0] q_data;
    os_cmdq #(.AW(9)) cq (
        .clk(clk), .rst_n(rst_n), .flush(abort), .push(push), .push_data(push_data),
        .overflow(q_ovf), .used(used), .q_valid(q_valid), .q_data(q_data), .q_pop(q_pop)
    );

    wire        m_req, m_we;
    wire [20:0] m_addr;
    wire [2:0]  m_len;
    reg         m_ack = 1'b0, m_wr_take = 1'b0, m_rd_valid = 1'b0;
    wire [31:0] m_wdata;
    wire [3:0]  m_wmask;
    reg  [31:0] m_rd_data = '0;
    wire        flip_set, g_idle, g_err;
    wire [20:0] flip_base;
    wire [11:0] flip_stride;
    wire [31:0] g_mark;
    reg         flip_pend = 1'b0;

    os_gpu dut (
        .clk(clk), .rst_n(rst_n), .abort(abort),
        .q_valid(q_valid), .q_data(q_data), .q_pop(q_pop),
        .flip_set(flip_set), .flip_base(flip_base), .flip_stride(flip_stride), .flip_pend(flip_pend),
        .pl_win(1'b1),                                          // слои (PLANE) можно менять всегда: развёртки в этом стенде нет
        .mark(g_mark), .idle(g_idle), .err(g_err),
        .m_req(m_req), .m_we(m_we), .m_addr(m_addr), .m_len(m_len), .m_ack(m_ack),
        .m_wr_take(m_wr_take), .m_wdata(m_wdata), .m_wmask(m_wmask),
        .m_rd_valid(m_rd_valid), .m_rd_data(m_rd_data)
    );

    // ------------------------------------------------------------------
    // Память и модель моста SDRAM: без отказов и случайных добавок — как замер скорости в tb_gpu
    // ------------------------------------------------------------------
    localparam int MW = 1 << 21;
    logic [31:0] mem [0:MW-1];
    `include "sdram_bridge_model.svh"

    always @(posedge clk) if (flip_set) flip_pend <= 1'b0;    // FLIP в сцене не нужен

    // ------------------------------------------------------------------
    // Подача команд: по слову за такт, пока в очереди есть место
    // ------------------------------------------------------------------
    localparam int CW = 1 << 21;
    reg  [31:0] cmd [0:CW-1];
    integer     n_cmd = 0, c_rd = 0;
    always @(posedge clk) begin
        push <= 1'b0;
        if (rst_n && c_rd < n_cmd && used < 10'd500) begin   // used отстаёт на 1–2 такта: запас 12 мест
            push      <= 1'b1;
            push_data <= cmd[c_rd];
            c_rd      <= c_rd + 1;
        end
    end

    // ------------------------------------------------------------------
    // Сцена
    // ------------------------------------------------------------------
    string  dir;
    integer dump, fd, i, last_mark;
    longint t0, t;
    initial begin
        if (!$value$plusargs("dir=%s", dir)) dir = ".";
        if (!$value$plusargs("n=%d", n_cmd)) n_cmd = 0;
        if (!$value$plusargs("dump=%d", dump)) dump = 460800;
        take_gate = 0; jit = 0; scan_per = 34;
        for (i = 0; i < MW; i = i + 1) mem[i] = 32'd0;
        $readmemh({dir, "/demo_cmd.hex"}, cmd, 0, n_cmd - 1);
        $display("=== показ: %0d слов команд", n_cmd);
        repeat (5) @(posedge clk);
        rst_n = 1'b1;
        fd = $fopen({dir, "/demo_marks.txt"}, "w");
        last_mark = 0;
        t0 = cyc;
        // ждать каждую MARK; конец — когда все команды поданы, ускоритель свободен и мост пуст
        t = 0;
        while (!(c_rd == n_cmd && !q_valid && used == 0 && g_idle && bridge_idle()) && !g_err && t < 200_000_000) begin
            @(posedge clk);
            t = t + 1;
            if (g_mark != last_mark) begin
                last_mark = g_mark;
                $fdisplay(fd, "%0d %0d", g_mark, cyc - t0);
                $display("  MARK %0d — такт %0d", g_mark, cyc - t0);
            end
        end
        repeat (50) @(posedge clk);
        if (g_err) err("ускоритель остановился с ошибкой команды");
        if (q_ovf) err("очередь переполнилась");
        $fdisplay(fd, "end %0d", cyc - t0);
        $fclose(fd);
        $writememh({dir, "/demo_mem.hex"}, mem, 0, dump - 1);
        $display("  всего тактов: %0d (%0.2f мс при 60,75 МГц)", cyc - t0, (cyc - t0) / 60750.0);
        $display("ошибок: %0d", errors);
        $finish;
    end
endmodule
