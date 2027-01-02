// Кодировщик TMDS 8b/10b (DVI 1.0, раздел 3.2.2) в два такта для ядра OS31.
//
// Байт цвета превращается в символ из десяти разрядов за два шага:
//   1) XOR или XNOR соседних разрядов, чтобы в символе было меньше переключений (qm), и подсчёт,
//      на сколько единиц в нём больше, чем нулей (bal);
//   2) символ прямо или наоборот, чтобы за строку единиц и нулей в кабеле было поровну. Для этого
//      кодировщик помнит накопленный перевес rd.
// Общий tmds_encoder делает оба шага за один такт пикселя, цепочкой в 14 логических ступеней. Кристалл
// ядра OS31 заполнен почти целиком, соединения длинные, и запаса у этой цепочки не оставалось. Здесь
// между шагами стоит регистр. Задержка при этом не растёт: шаг 1 берёт точку из линии задержки
// os_hdmi_tx на ступень раньше, и регистр заменяет её последнюю ступень.
//
// next_data — точка СЛЕДУЮЩЕГО такта; control_data и data_enable — текущего. Символы те же, что у общего
// кодировщика, это сверяет стенд tb/tb_tmds.sv. Балансы чётные, поэтому хранятся половины.
module os_tmds (
    input  wire       pixel_clk, reset_n,
    input  wire [7:0] next_data,
    input  wire [1:0] control_data,
    input  wire       data_enable,
    output reg  [9:0] tmds
);
    // ---- шаг 1 ----
    // Правило стандарта: XNOR, если единиц больше четырёх или ровно четыре при нулевом младшем разряде.
    // Это то же самое, что «среди разрядов 7…1 единиц не меньше четырёх».
    wire [3:0] ones = ({3'd0, next_data[1]} + {3'd0, next_data[2]} + {3'd0, next_data[3]}) +
                      ({3'd0, next_data[4]} + {3'd0, next_data[5]} + {3'd0, next_data[6]} + {3'd0, next_data[7]});
    wire       xn_d = ones >= 4'd4;
    // Разряд b цепочки XOR — чётность разрядов b…0. XNOR отличается только инверсией нечётных мест.
    wire [7:0] px;
    for (genvar b = 0; b < 8; b = b + 1) begin : g_px
        assign px[b] = ^next_data[b:0];
    end
    wire [2:0] even = ({2'd0, px[0]} + {2'd0, px[2]}) + ({2'd0, px[4]} + {2'd0, px[6]});
    wire [2:0] odd  = ({2'd0, px[1]} + {2'd0, px[3]}) + ({2'd0, px[5]} + {2'd0, px[7]});
    reg              xn;
    reg        [7:0] qm;
    reg signed [3:0] bal;                        // (единиц − нулей) / 2
    always_ff @(posedge pixel_clk) begin
        xn  <= xn_d;
        qm  <= px ^ (xn_d ? 8'hAA : 8'h00);
        bal <= xn_d ? $signed({1'b0, even}) - $signed({1'b0, odd})
                    : $signed({1'b0, even}) + $signed({1'b0, odd}) - 4'sd4;
    end

    // ---- шаг 2 ----
    reg signed [3:0] rd;                         // накопленный перевес / 2
    always_ff @(posedge pixel_clk or negedge reset_n) begin
        if (!reset_n) begin
            tmds <= 10'b1101010100;
            rd   <= '0;
        end else if (!data_enable) begin         // гашение: управляющие символы, счёт с нуля
            rd <= '0;
            case (control_data)
                2'b00:   tmds <= 10'b1101010100;
                2'b01:   tmds <= 10'b0010101011;
                2'b10:   tmds <= 10'b0101010100;
                default: tmds <= 10'b1010101011;
            endcase
        end else if (rd == 0 || bal == 0) begin
            tmds <= {xn, !xn, xn ? ~qm : qm};
            rd   <= rd + (xn ? -bal : bal);
        end else if (rd[3] == bal[3]) begin      // перевес в ту же сторону — символ наоборот
            tmds <= {1'b1, !xn, ~qm};
            rd   <= rd + (xn ? 4'sd0 : 4'sd1) - bal;
        end else begin
            tmds <= {1'b0, !xn, qm};
            rd   <= rd - (xn ? 4'sd1 : 4'sd0) + bal;
        end
    end
endmodule
