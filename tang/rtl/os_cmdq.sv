// SPDX-License-Identifier: Apache-2.0
//
// Очередь команд ядра ОС: 512 слов по 32 бита в блоке памяти ПЛИС (BSRAM).
//
// ЗАЧЕМ. ESP присылает команды ускорителю по LINK пачками, а исполняет их ускоритель со своей
// скоростью. Очередь сглаживает разницу: ESP пишет, пока есть место (регистр CMD_FREE), и не
// ждёт конца каждой команды.
//
// КАК УСТРОЕНА. Кольцевой буфер: указатель записи wp и указатель чтения rp, у каждого на разряд
// больше, чем нужно для адреса, — так «пусто» (wp == rp) отличается от «полно» (разность AW+1).
// Блок памяти отдаёт слово только на следующем такте после адреса (синхронное чтение), поэтому
// выход сделан «с заглядыванием вперёд» (show-ahead): слово головы очереди заранее переносится в
// выходной регистр q_data, и q_valid говорит, что оно там есть. Потребитель смотрит на q_data и,
// если берёт слово, поднимает q_pop в том же такте.
//
// Скорость выхода — слово за два такта (чтение памяти, затем перенос в выходной регистр). Этого
// с избытком хватает: LINK приносит слово примерно за 22 такта clk.
//
module os_cmdq #(
    parameter int AW = 9                 // 2^AW слов
) (
    input  wire          clk,
    input  wire          rst_n,
    input  wire          flush,          // такт: выбросить всё (сброс ускорителя)

    input  wire          push,           // такт: слово push_data — в очередь
    input  wire [31:0]   push_data,
    output reg           overflow,       // такт: очередь была полна, слово потеряно

    output wire [AW:0]   used,           // слов в памяти очереди (без выходного регистра)

    output reg           q_valid,        // в q_data — слово головы очереди
    output reg  [31:0]   q_data,
    input  wire          q_pop           // такт: слово q_data взято
);
    localparam int N = 1 << AW;

    reg [31:0] mem [0:N-1];
    reg [AW:0] wp, rp;
    reg        pend;                     // чтение памяти выдано, слово придёт в mem_q
    reg [31:0] mem_q;

    assign used = wp - rp;
    wire full  = used == N[AW:0];
    wire empty = used == '0;

    // Выдать чтение можно, если в памяти есть слово, прошлое чтение уже пришло и выходной регистр
    // к следующему такту будет свободен (пуст или его как раз забирают).
    wire issue = !empty && !pend && (!q_valid || q_pop);

    // Запись в память — отдельным блоком: так синтез узнаёт блок памяти с двумя портами
    always_ff @(posedge clk) begin
        if (push && !full) mem[wp[AW-1:0]] <= push_data;
        if (issue) mem_q <= mem[rp[AW-1:0]];
    end

    always_ff @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            wp <= '0; rp <= '0; pend <= 1'b0; q_valid <= 1'b0; q_data <= '0; overflow <= 1'b0;
        end else if (flush) begin
            wp <= '0; rp <= '0; pend <= 1'b0; q_valid <= 1'b0; overflow <= 1'b0;
        end else begin
            overflow <= push && full;
            if (push && !full) wp <= wp + 1'b1;
            if (q_pop) q_valid <= 1'b0;
            if (issue) rp <= rp + 1'b1;
            pend <= issue;
            if (pend) begin                // слово из памяти — в выходной регистр
                q_valid <= 1'b1;
                q_data  <= mem_q;
            end
        end
    end
endmodule
