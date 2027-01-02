// Сжатый UPLOAD только для кадров AVI. Блок 4х4 хранит два цвета
// RGB565 и карту из шестнадцати индексов. За командой следуют пары
// {B,A}, map, младшие два бита карты соответствуют левому верхнему пикселю.
// В очереди остаются только сжатые данные. Одна полоса хранится в BSRAM.
module os_unpack4 (
    input wire clk, rst_n, abort, start,
    input wire [7:0] columns,
    input wire [9:0] groups,
    input wire in_valid, input wire [31:0] in_word, output wire in_take,
    output wire out_valid, output wire [31:0] out_word, input wire out_take
);
    localparam [3:0] WAIT_CMD=0, LOAD=1, ADDR=2, COLORS=3, INDEX=4,
                     SUM=5, PALETTE=6, PICK=7, SEND=8;
    reg [3:0] state;
    reg [8:0] addr, last;
    reg [9:0] left;
    reg [1:0] row;
    reg second;
    reg [31:0] strip [0:319];
    reg [31:0] rd, endpoints;
    reg [7:0] bits;
    reg [15:0] c1, c2;
    reg [26:0] ab, triple;
    reg [31:0] pixels;
    assign in_take = state == LOAD && in_valid && !abort;
    assign out_valid = state == SEND && !abort;
    assign out_word = pixels;
    always @(posedge clk) begin
        if (in_take) strip[addr] <= in_word;
        rd <= strip[addr];
    end

    // Суммируем каналы в отдельных полях по 9 бит, 8*63+4 помещается.
    function automatic [26:0] lanes(input [15:0] c);
        lanes = {4'd0,c[15:11],3'd0,c[10:5],4'd0,c[4:0]};
    endfunction
    function automatic [15:0] round565(input [26:0] x);
        round565 = {x[25:21],x[17:12],x[7:3]};
    endfunction
    function automatic [15:0] color(input [1:0] i);
        case(i)
          0: color = endpoints[15:0];
          1: color = c1;
          2: color = c2;
          default: color = endpoints[31:16];
        endcase
    endfunction
    always_ff @(posedge clk or negedge rst_n) begin
        if (!rst_n) state <= WAIT_CMD;
        else if (abort) state <= WAIT_CMD;
        else if (start) begin
            state <= LOAD;
            addr <= 0;
            last <= {columns,1'b0} - 1'b1;
            row <= 0;
            left <= groups;
        end else case (state)
          LOAD: if (in_valid) begin
              if (addr == last) begin addr <= 0; state <= ADDR; end
              else addr <= addr + 1'b1;
          end
          ADDR: begin addr <= addr + 1'b1; state <= COLORS; end
          COLORS: begin endpoints <= rd; state <= INDEX; end
          INDEX: begin
              bits <= rd[{row,3'd0} +: 8];
              // 3(A+B)+4 = 3(A+B+1)+1. Сдвиг освобождает
              // младшие биты всех трёх полей для добавления единицы.
              ab[26:18] <= {4'd0,endpoints[15:11]} + {4'd0,endpoints[31:27]} + 1'b1;
              ab[17:9]  <= {3'd0,endpoints[10:5]} + {3'd0,endpoints[26:21]} + 1'b1;
              ab[8:0]   <= {4'd0,endpoints[4:0]} + {4'd0,endpoints[20:16]} + 1'b1;
              state <= SUM;
          end
          SUM: begin
              triple <= ab + ((ab << 1) | {3{9'd1}});
              state <= PALETTE;
          end
          PALETTE: begin
              c1 <= round565(triple + (lanes(endpoints[15:0]) << 1));
              c2 <= round565(triple + (lanes(endpoints[31:16]) << 1));
              second <= 0;
              state <= PICK;
          end
          PICK: begin
              pixels <= {color(bits[3:2]),color(bits[1:0])};
              bits <= bits >> 4;
              state <= SEND;
          end
          SEND: if (out_take) begin
              if (!second) begin
                  second <= 1;
                  pixels <= {color(bits[3:2]),color(bits[1:0])};
              end
              else if (addr != last) begin addr <= addr + 1'b1; state <= ADDR; end
              else begin
                  addr <= 0;
                  row <= row + 1'b1;
                  if (row != 3) state <= ADDR;
                  else begin
                      left <= left - 1'b1;
                      state <= left == 1 ? WAIT_CMD : LOAD;
                  end
              end
          end
          default: state <= WAIT_CMD;
        endcase
    end
endmodule
