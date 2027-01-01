// Проверка развёртки слота 4. Сравнить каждую точку на выходе с независимым
// расчётом, в том числе поля, первую и последнюю строки и переход между режимами.
`timescale 1ns/1ps
module tb_video;
    logic pixel_clk = 0, clk = 0, rst_n = 0;
    // То же отношение, что у 74,25 и 60,75 МГц.
    always #9 pixel_clk = !pixel_clk;
    always #11 clk = !clk;

    wire [7:0] r, g, b;
    wire de, vs, underrun, pl_win, req;
    wire [20:0] address;
    wire [2:0] len;
    logic pl_we = 0, pl_on = 0, mode60 = 1;
    logic [1:0] size = 0;
    logic [31:0] step = 0;
    logic [10:0] dx, dw;
    logic [9:0] dy, dh;
    localparam int VIDEO = 32'h00100000;
    integer pitch, left = 0, next_addr;
    wire ack = req && left == 0;
    logic [31:0] data;
    logic valid = 0;
    os_scan dut(.pixel_clk(pixel_clk), .rst_pix_n(rst_n), .r(r), .g(g), .b(b), .de(de), .hs(), .vs(vs), .vic60_pix(),
        .clk(clk), .rst_n(rst_n), .mem_ready(1'b1), .mode60(mode60), .size(size), .base(21'd0), .stride(12'd640),
        .vblank_stb(), .underrun(underrun), .m_hold(), .pl_we(pl_we), .pl_k(3'd1), .pl_on(pl_on), .pl_fmt(1'b0),
        .pl_opac(8'd255), .pl_start(21'(VIDEO)), .pl_sub(1'b0), .pl_stride(step),
        .pl_dx(dx), .pl_dy(dy), .pl_w(dw), .pl_h(dh), .pl_win(pl_win),
        .m_req(req), .m_addr(address), .m_len(len), .m_ack(ack), .m_rd_valid(valid), .m_rd_data(data));

    function automatic [15:0] dot(input int x, y);
        dot = 16'((x * 5051 + y * 2477) ^ (x >> 3) ^ (y << 10) ^ 'h51ca);
    endfunction
    // Мост принимает кусок, затем выдаёт слово за такт. Фон рабочего стола чёрный.
    always @(posedge clk) begin : memory
        integer x,y;
        if (underrun) $fatal(1,"underrun at %0t",$time);
        valid <= left != 0;
        if (ack) begin
            left <= (int'(len) + 1) * 8;
            next_addr <= int'(address);
        end else if (left != 0) begin
            left <= left - 1;
            next_addr <= next_addr + 1;
            if (next_addr < VIDEO) data <= 0;
            else begin
                x = 2 * ((next_addr-VIDEO) % pitch);
                y = (next_addr-VIDEO) / pitch;
                data <= {dot(x+1,y), dot(x,y)};
            end
        end
    end

    task automatic check(input integer sw, sh, w, h, x0, y0, view, input bit zoom, enable, hz60);
        integer x, y, a, c, errors, count;
        reg [15:0] p;
        reg [23:0] rgb;
        begin
            size = 2'(view);
            mode60 = hz60;
            @(posedge pl_win);
            @(negedge clk);
            pitch = ((sw+15)/16)*8;
            step = pitch | (zoom ? (sh << 22) | (sw << 12) | 1 : 0);
            dx = 11'(x0); dy = 10'(y0); dw = 11'(w); dh = 10'(h);
            pl_on = enable; pl_we = 1;
            @(negedge clk); pl_we = 0;
            @(posedge vs);
            @(negedge vs);
            errors = 0; count = 0;
            while (count < 720*1280) begin
                @(negedge pixel_clk);
                if (vs) $fatal(1,"short frame %0d",count);
                if (de) begin
                    x = (count % 1280) - 32*view - x0;
                    y = (count / 1280) - 18*view - y0;
                    p = 0;
                    if (enable && x >= 0 && y >= 0 && x < w && y < h) begin
                        a = (x*sw)/w; c = (y*sh)/h;
                        p = dot(a,c);
                    end
                    rgb = {p[15:11],p[15:13],p[10:5],p[10:9],p[4:0],p[4:2]};
                    if (rgb !== {r,g,b}) begin
                        if (errors<4) $display("x=%0d y=%0d expected %h got %h",x,y,rgb,{r,g,b});
                        errors = errors+1;
                    end
                    count = count+1;
                end
            end
            if (errors != 0) $fatal(1,"%0d wrong pixels",errors);
            $display("PASS %0d x %0d -> %0d x %0d at %0d,%0d zoom=%b on=%b 60Hz=%b",sw,sh,w,h,x0,y0,zoom,enable,hz60);
        end
    endtask

    initial begin
        repeat(5) @(negedge clk);
        rst_n = 1;
        check(640,360, 1280,720, 0,0, 0, 1,1,1);
        check(640,360, 800,450, 231,87, 0, 1,1,1);
        check(428,240, 1280,720, 0,0, 0, 1,1,1);
        check(428,240, 800,450, 240,96, 0, 1,1,1);
        check(256,126, 1280,630, 0,45, 0, 1,1,1);
        check(256,126, 800,393, 240,123, 0, 1,1,1);
        // Нижние 104 строки заняты панелью во время движения мыши.
        check(640,308, 1280,616, 0,0, 0, 1,1,1);
        check(428,205, 1280,616, 0,0, 0, 1,1,1);
        check(256,114, 1280,571, 0,45, 0, 1,1,1);
        check(640,360, 1216,684, 0,0, 1, 1,1,1);
        check(428,240, 1152,648, 0,0, 2, 1,1,0);
        check(640,360, 640,360, 319,161, 0, 0,1,1);
        check(640,360, 640,360, 319,161, 0, 0,0,1);
        $finish;
    end
    initial #400000000 $fatal(1,"timeout");
endmodule
