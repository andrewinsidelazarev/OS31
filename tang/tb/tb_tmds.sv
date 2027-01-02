// Стенд кодировщика os_tmds: символы должны совпасть с общим tmds_encoder в каждом такте. Поток — строки
// случайной длины из случайных точек, ровных участков и плавных переходов, между ними гашение со случайными
// управляющими разрядами, посреди строки — сброс.   sh tang/scripts/run_tmds_sim.sh
`timescale 1ns/1ps
module tb_tmds;
    reg clk = 0, rst_n = 0;
    always #6.734 clk = ~clk;
    reg [7:0] nx = 0, cur = 0;
    reg       de = 0;
    reg [1:0] ctl = 0;
    wire [9:0] a, b;
    os_tmds      dut (.pixel_clk(clk), .reset_n(rst_n), .next_data(nx),  .control_data(ctl), .data_enable(de), .tmds(a));
    tmds_encoder ref_(.pixel_clk(clk), .reset_n(rst_n), .video_data(cur), .control_data(ctl), .data_enable(de), .tmds(b));
    integer seed = 1, n, line, len, kind, errors = 0, shown = 0, points = 0, seen = 0;
    reg [255:0] values = '0;
    always @(negedge clk) if (rst_n) begin
        seen = seen + 1;
        if (a !== b) begin
            errors = errors + 1;
            if (shown < 5) begin shown = shown + 1; $display("  такт %0d: точка %h, пришло %b, нужно %b", seen, cur, a, b); end
        end
    end
    task tick(input [7:0] v, input d, input [1:0] c);
        begin
            @(posedge clk); #1;
            cur = nx; nx = v; de = d; ctl = c;
            if (d) begin points = points + 1; values[cur] = 1'b1; end
        end
    endtask
    initial begin
        repeat (4) @(posedge clk);
        #1 rst_n = 1;
        for (line = 0; line < 3000; line = line + 1) begin
            len = 1 + $unsigned($random(seed)) % 400; kind = $unsigned($random(seed)) % 4;
            for (n = 0; n < len; n = n + 1)
                tick(kind == 0 ? 8'($random(seed)) : kind == 1 ? 8'(line) : kind == 2 ? 8'(line + n) :
                     (n % 7 == 0 ? 8'($random(seed)) : nx), n != 0, 2'($random(seed)));
            for (n = 0; n < 1 + $unsigned($random(seed)) % 20; n = n + 1) tick(8'($random(seed)), 1'b0, 2'($random(seed)));
            if (line % 500 == 499) begin #2 rst_n = 0; tick(8'h5A, 1'b0, 2'd0); tick(8'hA5, 1'b0, 2'd0); #2 rst_n = 1; end
        end
        $display("точек %0d, разных значений %0d, неверных символов %0d", points, $countones(values), errors);
        if (errors == 0 && values == '1) $display("tb_tmds: ПРОЙДЕН"); else $display("tb_tmds: ОШИБКА");
        $finish;
    end
endmodule
