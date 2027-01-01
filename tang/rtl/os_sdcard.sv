// SPDX-License-Identifier: Apache-2.0
//
// Порт карты только для ядра ОС. Байтовые операции и STREAM имеют интерфейс fb_sdspi.
// Номер команды SD, адрес сектора, CRC7, CMD6, CMD12 и завершение CMD25 остаются у S31.
// Здесь после ответа R1 можно запустить сразу N блоков. Подробности — SDCARD.md.
//
// В каждом из двух старых буферов помещаются три места по 129 слов (512 + 2 байта
// и полслова). У каждого места один хозяин. Счётчик done передаёт место от SPI
// процессору, peer — обратно. Между ними максимум три блока, в задании максимум 255.
// При чтении публикуем лишь проверенный блок, при записи — только целиком загруженный.
module os_sdcard #(
    parameter integer CLK_KHZ = 60750,
    parameter integer BUSY_CYCLES = CLK_KHZ * 5000,
    parameter integer TOKEN_BYTES = 1048575
) (
    input wire clk, rst_n,
    output wire sd_cs_n,
    output reg sd_sck, sd_mosi,
    input wire sd_miso,
    input wire ctrl_we, ptr_we, cmd_we, strm_we, batch_we, ack_we,
    input wire [31:0] wdata,
    output wire [31:0] ctrl_rd, ptr_rd, status, progress, detail,
    input wire tx_we, push,
    input wire [8:0] tx_waddr,
    input wire rd_clk,
    input wire [8:0] rd_addr,
    output reg [31:0] rd_q,
    output reg r_valid,
    output wire [31:0] r_data,
    input wire r_ready
);
    localparam [7:0] DEF_DIV = (CLK_KHZ + 799) / 800 - 1;
    localparam [15:0] CLK_10K = CLK_KHZ / 10;
    localparam [2:0] XFER=0, FILL=1, WAIT_R=2, READ_R=3, WAIT_FF=4, STREAM=5, GET=6, PUT=7;
    localparam [3:0] IDLE=0, SPACE=1, TOKEN=2, DATA=3, PREFIX=4, RESPONSE=5,
                     PROGRAM=6, RETIRE=7;
    localparam [2:0] OK=0, BAD_TOKEN=1, BAD_CRC=2, NO_TOKEN=3, REJECT=4,
                     NO_RESP=5, STUCK=6, CANCEL=7;
    reg [3:0] st;
    reg [2:0] op, reason;
    reg [7:0] div, last, done, peer, total;
    reg [1:0] tap, lane, slot;
    reg cs_on, tmo, crc_bad, stop, fault, writing, got_accept;
    reg [8:0] ptr, wa, expected_word;
    reg [10:0] blk_len;
    reg [11:0] blocks;
    reg [19:0] left;
    reg [15:0] crc;
    wire busy = st != IDLE;
    wire batch = op == GET || op == PUT;
    wire from_tx = op == XFER || op == PUT;
    wire [7:0] arg = wdata[7:0];
    wire checked = wdata[15:8] == ~arg;
    wire start = batch_we && !busy && cs_on && checked && arg != 0 && wdata[31:17] == 15'h2960;
    wire cancel_req = batch_we && wdata == 32'h53544F50; // STOP
    wire halt = stop || fault || cancel_req;
    assign sd_cs_n = !cs_on;
    assign ctrl_rd = {CLK_10K,4'b0,tap,div==0,cs_on,div};
    assign ptr_rd = {5'b0,blk_len,7'b0,ptr};
    assign status = {16'h5D01,last,5'b0,crc_bad,tmo,busy};
    assign progress = {got_accept,fault,stop,busy && batch,writing,reason,total,peer,done};
    assign detail = {8'hD1,last,3'd0,st,expected_word};

    // TX хранит исходную сумму S31. В конце места идут CRC16, ~номер, номер.
    // Слова строго по порядку. Пропущен кусок, неверный номер, повтор или нет места —
    // закрываем вход до следующего задания. Уже начатый сектор всегда дописываем.
    wire final_word = expected_word==128 || expected_word==257 || expected_word==386;
    wire [1:0] queued = peer[1:0] - done[1:0];   // разность 0..3, в том числе через границу 4
    wire [1:0] ready = done[1:0] - peer[1:0];
    wire ingest = push && busy && op==PUT && !fault && !stop;
    wire valid_word = tx_waddr == expected_word && queued != 3 && peer != total &&
                      (!final_word || (checked && arg == peer));
    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            expected_word <= 0; peer <= 0; fault <= 0; stop <= 0;
        end else if (start) begin
            expected_word <= 0; peer <= 0; fault <= 0; stop <= 0;
        end else begin
            if (cancel_req && busy && batch) stop <= 1;
            if (ingest) begin
                if (!valid_word) fault <= 1;
                else begin
                    expected_word <= expected_word==386 ? 0 : expected_word+1'b1;
                    if (final_word) peer <= peer+1'b1;
                end
            end
            // Абсолютная квитанция. Повтор той же записи ничего не освобождает.
            if (ack_we && !writing && checked && wdata[31:16]==16'hAC4B &&
                arg>=peer && arg<=done) peer <= arg;
        end
    end

    reg [31:0] txm [0:511] /* synthesis syn_ramstyle = "block_ram" */;
    reg [31:0] rxm [0:511] /* synthesis syn_ramstyle = "block_ram" */;
    reg [31:0] tx_q, tx_wd, rxw;
    reg [8:0] tx_wa, rx_wa;
    reg tx_wr, rx_wr;
    always @(posedge clk) begin
        tx_wr <= (tx_we && !(busy && batch)) || (ingest && valid_word);
        tx_wa <= tx_waddr;
        tx_wd <= wdata;
        if (tx_wr) txm[tx_wa] <= tx_wd;
        tx_q <= txm[wa];
        if (rx_wr) rxm[rx_wa] <= rxw;
    end
    always @(posedge rd_clk) rd_q <= rxm[rd_addr];
    assign r_data = {rxw[7:0],rxw[15:8],rxw[23:16],rxw[31:24]};

    // SCK и MOSI выходят через последние триггеры без обратной связи.
    // Внутренний фронт в такт t, фронт на выводе в t+1. IDDR в такт t+3 выдаёт
    // пробы t+2 и t+2,5. Вместе с предыдущей парой получаем 0, 0,5, 1, 1,5
    // такта относительно фронта на выводе. Используем выбранный бит в t+4.
    reg high;
    reg [7:0] tsr, rsr, tick;
    reg [2:0] bitn;
    reg shifting;
    reg [3:0] sample, tail;
    always @(posedge clk) begin
        sd_sck <= high;
        sd_mosi <= tsr[7];
    end
    wire p, n;
`ifdef SIMULATION
    reg a,b,c,d;
    always @(posedge clk) begin a<=sd_miso; c<=a; d<=b; end
    always @(negedge clk) b<=sd_miso;
    assign p=c;
    assign n=d;
`else
    IDDR capture (.CLK(clk), .D(sd_miso), .Q0(p), .Q1(n));
`endif
    reg pp, nn;
    always @(posedge clk) begin pp<=p; nn<=n; end
    wire sampled = tap[1] ? (tap[0] ? n : p) : (tap[0] ? nn : pp);
    wire edge_en = shifting && tick==0;
    wire end_byte = edge_en && high && bitn==7;
    wire complete = tail[3];
    // Внутри слова на высшей частоте пауз нет. Следующий байт уже сдвигается,
    // когда заканчиваем разбор предыдущего. Между словами даём BSRAM сменить адрес.
    wire chain = st==DATA && div==0 && lane!=3 && left!=1;
    wire [1:0] sel = shifting ? lane+2'd1 : lane;
    wire [7:0] tx_byte = tx_q[31-8*sel -: 8];
    wire [7:0] outgoing = st==PREFIX ? (left==1 ? 8'hFC : 8'hFF) :
                          st==DATA && from_tx ? tx_byte : 8'hFF;
    reg fetch;
    wire exchange = st==TOKEN || st==DATA || st==PREFIX || st==RESPONSE || st==PROGRAM;
    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            shifting<=0; high<=0; tick<=0; bitn<=0; tsr<=8'hFF; rsr<=8'hFF;
            sample<=0; tail<=0; fetch<=0;
        end else begin
            sample <= {sample[2:0],edge_en && !high};
            tail <= {tail[2:0],end_byte};
            fetch <= complete || !exchange;
            if (sample[3]) rsr <= {rsr[6:0],sampled};
            if (!shifting) begin
                if (exchange && tail==0 && !fetch && !r_valid) begin
                    shifting<=1; tsr<=outgoing; tick<=div; bitn<=0;
                end
            end else if (tick!=0) tick <= tick-1'b1;
            else begin
                tick<=div; high<=!high;
                if (high) begin
                    bitn<=bitn+1'b1;
                    tsr<={tsr[6:0],1'b1};
                    if (bitn==7) begin
                        shifting<=chain;
                        if (chain) tsr<=outgoing;
                    end
                end
            end
        end
    end

    // Считаем время занятости в тактах, даже при смене скорости между заданиями.
    // После ошибки ответа тоже даём карте закончить программирование.
    reg [28:0] watchdog;
    reg was_ff;
    always @(posedge clk) begin
        if (st!=PROGRAM) watchdog <= BUSY_CYCLES-1;
        else if (watchdog!=0) watchdog <= watchdog-1'b1;
    end
    wire good = rsr[4:0]==5'h05;
    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            st<=IDLE; op<=XFER; div<=DEF_DIV; tap<=0; cs_on<=0; ptr<=0; blk_len<=514;
            tmo<=0; crc_bad<=0; last<=8'hFF; r_valid<=0; rx_wr<=0; rxw<='1; rx_wa<=0;
            left<=0; wa<=0; lane<=0; blocks<=0; crc<=0; slot<=0;
            writing<=0; total<=0; done<=0; reason<=OK; was_ff<=0; got_accept<=0;
        end else begin
            rx_wr<=0;
            if (r_ready) r_valid<=0;
            if (ctrl_we && !busy) begin
                div<=arg==0 && !wdata[9] ? 8'd1 : arg;
                tap<=wdata[11:10]; cs_on<=wdata[8];
            end
            if (ptr_we && !busy) begin ptr<=wdata[8:0]; blk_len<=wdata[26:16]; end
            if (strm_we && !busy) blocks<=wdata[11:0];
            if (sample[3] && st==DATA)
                crc <= {crc[14:0],1'b0} ^ ((crc[15]^sampled) ? 16'h1021 : 16'h0000);
            case (st)
                IDLE: if (start) begin
                    op<=wdata[16] ? PUT : GET;
                    writing<=wdata[16]; total<=arg; done<=0; slot<=0;
                    tmo<=0; crc_bad<=0; reason<=OK; got_accept<=0; st<=SPACE;
                end else if (cmd_we && wdata[22:20]<=STREAM) begin
                    op<=wdata[22:20]; left<=wdata[19:0]; wa<=ptr; lane<=0;
                    tmo<=0; crc_bad<=0;
                    if (wdata[19:0]==0 || (wdata[22:20]==STREAM && blocks==0))
                        tmo<=wdata[22:20]>=WAIT_R;
                    else st<=wdata[22:20]<=FILL ? DATA : TOKEN;
                end
                SPACE: begin
                    // slot * 129 без умножителя
                    wa<={slot,5'd0,slot}; lane<=0;
                    if (done==total) st<=IDLE;
                    else if (halt) begin st<=IDLE; reason<=CANCEL; end
                    else if (writing && queued!=0) begin
                        st<=PREFIX; left<=2; got_accept<=0;
                    end else if (!writing && ready!=3) begin
                        st<=TOKEN; left<=TOKEN_BYTES;
                    end
                end
                TOKEN: if (complete) begin
                    last<=rsr; left<=left-1'b1;
                    if (op==GET && halt) begin reason<=CANCEL; st<=IDLE; end
                    else if (op==WAIT_FF ? rsr==8'hFF : rsr!=8'hFF) begin
                        if (rsr==8'hFE && (op==GET || ((op==READ_R || op==STREAM) && blk_len!=0))) begin
                            st<=DATA; left<=op==GET ? 20'd514 : {9'b0,blk_len};
                            lane<=0; crc<=0;
                        end else begin
                            if (op==GET) reason<=BAD_TOKEN;
                            st<=IDLE;
                        end
                    end else if (left==1) begin
                        st<=IDLE; tmo<=1;
                        if (op==GET) reason<=NO_TOKEN;
                    end
                end
                PREFIX: if (complete) begin
                    left<=left-1'b1;
                    if (left==1) begin st<=DATA; left<=514; end
                end
                DATA: if (complete) begin
                    left<=left-1'b1;
                    lane<=lane+1'b1;
                    if (lane==3) wa<=wa+1'b1;
                    if (op!=PUT && (op!=STREAM || left>2)) begin
                        if (lane==0) rxw<={rsr,24'hFFFFFF};
                        else rxw[31-8*lane -: 8]<=rsr;
                        if (lane==3 || left==1) begin
                            rx_wa<=wa;
                            if (op==STREAM) r_valid<=lane==3;
                            else rx_wr<=1;
                        end
                    end
                    if (op==XFER || op==FILL) last<=rsr;
                    if (op==GET && halt && (lane==3 || left==1)) begin
                        reason<=CANCEL; st<=IDLE;
                    end else if (left==1) begin
                        st<=IDLE;
                        case (op)
                            STREAM: begin
                                if (crc!=0) crc_bad<=1;
                                blocks<=blocks-1'b1;
                                if (blocks!=1) begin st<=TOKEN; left<=20'hFFFFF; end
                            end
                            GET: if (crc!=0) begin reason<=BAD_CRC; crc_bad<=1; end
                                 else st<=RETIRE;
                            PUT: begin st<=RESPONSE; left<=8; end
                            default: ;
                        endcase
                    end
                end
                RESPONSE: if (complete) begin
                    left<=left-1'b1; last<=rsr;
                    if (rsr!=8'hFF || left==1) begin
                        st<=PROGRAM; was_ff<=0; got_accept<=good;
                        if (rsr==8'hFF) begin reason<=NO_RESP; tmo<=1; end
                        else if (!good) reason<=REJECT;
                    end
                end
                PROGRAM: if (complete) begin
                    was_ff<=rsr==8'hFF;
                    if (was_ff && rsr==8'hFF) st<=got_accept ? RETIRE : IDLE;
                    else if (watchdog==0) begin st<=IDLE; tmo<=1; reason<=STUCK; end
                end
                RETIRE: begin
                    done<=done+1'b1; slot<=slot==2 ? 0 : slot+1'b1; st<=SPACE;
                end
                default: st<=IDLE;
            endcase
        end
    end
endmodule
