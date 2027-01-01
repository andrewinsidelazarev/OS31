// SPDX-License-Identifier: Apache-2.0
// Один и тот же экземпляр карты сначала видит ядро ОС, затем общий мост другого ядра.
// Даже служебные операции идут по четырём проводам настоящего fb_link на 26,6 МГц.
module tb_sdcard;
    reg clk=0, rst_n=0, old=0;
    always #8.23045 clk=!clk;
    reg sck=0, cs=1;
    reg [3:0] mo=15;
    wire [3:0] mi;
    wire oe, wr;
    wire [17:0] addr;
    wire [11:0] ra;
    wire [31:0] wd;
    reg [31:0] rd;
    fb_link link(.clk(clk),.rst_n(rst_n),.sck(sck),.cs_n(cs),.io_in(mo),.io_out(mi),
                 .io_oe(oe),.wr_stb(wr),.wr_addr(addr),.wr_data(wd),.rd_addr(ra),.rd_data(rd));
    wire [31:0] status,progress,detail,rx,ctrl,ptr,old_rx,old_status;
    wire new_cs,new_sck,new_mosi,old_cs,old_sck,old_mosi,di;
    wire [31:0] data;
    wire valid;
    wire tx=wr && addr[17:9]==4;
    os_sdcard #(.BUSY_CYCLES(120000),.TOKEN_BYTES(128)) dut(
        .clk(clk),.rst_n(rst_n),.sd_cs_n(new_cs),.sd_sck(new_sck),.sd_mosi(new_mosi),.sd_miso(di),
        .ctrl_we(!old && wr && addr=='h18),.ptr_we(!old && wr && addr=='h19),
        .cmd_we(!old && wr && addr=='h1A),.strm_we(wr && addr=='h1B),
        .batch_we(wr && addr=='h1E),.ack_we(wr && addr=='h1F),.wdata(wd),
        .ctrl_rd(ctrl),.ptr_rd(ptr),.status(status),.progress(progress),.detail(detail),
        .tx_we(!old && tx),.push(wr && addr[17:9]==6),.tx_waddr(addr[8:0]),
        .rd_clk(sck),.rd_addr(ra[8:0]),.rd_q(rx),.r_valid(valid),.r_data(data),.r_ready(1'b1));
    fb_sdspi #(.CLK_KHZ(60750)) other(
        .clk(clk),.rst_n(rst_n),.sd_cs_n(old_cs),.sd_sck(old_sck),.sd_mosi(old_mosi),.sd_miso(di),
        .ctrl_we(old && wr && addr=='h18),.ptr_we(old && wr && addr=='h19),
        .cmd_we(old && wr && addr=='h1A),.strm_we(1'b0),.wdata(wd),.status(old_status),
        .tx_we(old && tx),.tx_waddr(addr[8:0]),.tx_wdata(wd),
        .rd_clk(sck),.rd_addr(ra[8:0]),.rd_q(old_rx),.r_ready(1'b1));
    sd_strict card(.cs(old ? old_cs:new_cs),.sck(old ? old_sck:new_sck),
                   .mosi(old ? old_mosi:new_mosi),.miso(di));
    always @* begin
        case(ra)
            'h18: rd=ctrl;
            'h19: rd=ptr;
            'h1A: rd=old ? old_status:status;
            'h1E: rd=progress;
            'h1F: rd=detail;
            default: rd=old ? old_rx:rx;
        endcase
    end
    localparam real HALF=500.0/26.6;
    integer calls=0, overhead=0;
    reg [31:0] words[0:511], result;
    task automatic pulse;
        #(HALF) sck=1; #(HALF) sck=0;
    endtask
    task automatic link_io(input bit readback,input integer wordno,input integer length);
        reg [31:0] a;
        reg [7:0] cmd;
        a=wordno*4; cmd=readback ? 2:1;
        if (overhead) #(overhead);
        calls=calls+1; cs=0; #(2*HALF);
        for(integer i=7;i>=0;i=i-1) begin mo={3'b111,cmd[i]}; pulse(); end
        for(integer i=7;i>=0;i=i-1) begin mo=a[i*4+:4]; pulse(); end
        if (readback) repeat(8) pulse();
        for(integer j=0;j<length;j=j+1)
            for(integer k=7;k>=0;k=k-1) begin
                if (readback) begin
                    #(HALF);
                    if (oe!==1) $fatal(1,"LINK tristate");
                    words[j][k*4+:4]=mi; sck=1; #(HALF) sck=0;
                end else begin mo=words[j][k*4+:4]; pulse(); end
            end
        #(HALF) cs=1; #(4*HALF);
    endtask
    task automatic setreg(input integer a,input [31:0] v);
        words[0]=v; link_io(0,a,1);
    endtask
    task automatic poll(input integer a);
        reg [31:0] r;
        do begin
            link_io(1,a,1); r=words[0]; link_io(1,a,1);
        end while (words[0]!==r);
        result=r;
    endtask
    task automatic op(input integer id,input integer nbytes);
        setreg('h1A,(id<<20)|nbytes);
        do poll('h1A); while(result[0]);
        if (result[31:16]!==16'h5D01 || result[1]) $fatal(1,"legacy op %0d %h",id,result);
    endtask
    function automatic [7:0] crc7(input [39:0] packet);
        reg [7:0] v;
        v=0;
        for(integer k=39;k>=0;k=k-1) v={v[6:0],1'b0}^((v[7]^packet[k]) ? 8'h12:0);
        crc7=v|1;
    endfunction
    function automatic [15:0] update(input [15:0] x,input [7:0] b);
        reg [15:0] v;
        v=x;
        for(integer i=7;i>=0;i=i-1) v={v[14:0],1'b0}^((b[i]^v[15]) ? 16'h1021:0);
        update=v;
    endfunction
    task automatic command(input [5:0] idx,input [31:0] arg,input [7:0] want);
        reg [39:0] p;
        p={2'b01,idx,arg};
        words[0]=p[39:8]; words[1]={arg[7:0],crc7(p),16'hFFFF}; link_io(0,'h800,2);
        op(0,6);
        if (idx==12) op(1,1);
        op(2,16);
        if (result[15:8]!==want) $fatal(1,"CMD%0d expected %h got %h",idx,want,result);
    endtask
    task automatic stop_read;
        command(12,0,0); op(4,10000);
    endtask
    task automatic stop_write;
        words[0]=32'hFFFDFFFF; link_io(0,'h800,1);
        op(0,3); op(4,10000); command(13,0,0); op(1,1);
        if(result[15:8]!==0) $fatal(1,"CMD13");
    endtask
    task automatic wake;
        setreg('h18,75); op(1,10); setreg('h18,'h14B);
        command(0,0,1); command(8,'h1AA,1); op(1,4);
        command(55,0,1); command(41,'h40000000,0); command(58,0,0); op(1,4);
        command(59,1,0); setreg('h18,'h101);
    endtask
    task automatic switch_hs(input bit mode);
        reg [15:0] crc;
        command(6,{mode,31'h00FFFFF1},0);
        setreg('h19,66<<16); op(3,256); link_io(1,'h800,17);
        crc=0;
        for(integer i=0;i<66;i=i+1) crc=update(crc,words[i/4][31-8*(i%4)-:8]);
        if (crc!==0 || !words[3][17] || words[4][27:24]!==1 || words[7][17])
            $fatal(1,"switch status %h %h %h",crc,words[3],words[4]);
        op(1,1); setreg('h19,514<<16);
        if (card.hs!==mode) $fatal(1,"switch timing");
    endtask
    task automatic launch(input bit writing,input [7:0] n);
        setreg('h1E,{15'h2960,writing,~n,n});
    endtask
    task automatic ack(input [7:0] n);
        setreg('h1F,{16'hAC4B,~n,n});
    endtask
    task automatic finish_batch(input integer code,input integer good);
        do poll('h1E); while(result[28]);
        if (result[26:24]!==code[2:0] || result[7:0]!==good[7:0])
            $fatal(1,"batch %h detail %h expected %d/%d",result,detail,code,good);
    endtask
    function automatic [7:0] pattern(input integer sector,input integer i);
        pattern=(sector*19+i*17)^(i>>1)^8'hAD;
    endfunction
    task automatic fill(input integer pos,input integer sector,input [7:0] seqno);
        reg [15:0] c;
        c=0;
        for (integer i=0;i<512;i=i+1) begin
            words[pos+i/4][31-8*(i%4)-:8]=pattern(sector,i);
            c=update(c,pattern(sector,i));
        end
        words[pos+128]={c,~seqno,seqno};
    endtask
    task automatic send_block(input integer sector,input integer seqno);
        fill(0,sector,seqno); link_io(0,'hC00+129*(seqno%3),129);
    endtask
    task automatic check_rx(input integer idx,input integer sector);
        reg [15:0] c;
        reg [7:0] b;
        c=0;
        for(integer i=0;i<514;i=i+1) begin
            b=words[idx*129+i/4][31-8*(i%4)-:8];
            c=update(c,b);
            if(i<512 && b!==card.mem[sector*512+i])
                $fatal(1,"sector %0d byte %0d %h",sector,i,b);
        end
        if(c!==0 || words[idx*129+128][15:0]!==16'hFFFF) $fatal(1,"RX CRC/pad %h",c);
    endtask
    task automatic read_many(input integer first,input integer n,input integer max_blocks);
        integer i,m;
        i=0; launch(0,n);
        while(i<n) begin
            m=max_blocks;
            if(m>3-i%3) m=3-i%3;
            if(m>n-i) m=n-i;
            do begin
                poll('h1E);
                if(result[26:24]!==0 || result[15:8]!==i[7:0]) $fatal(1,"progress %h",result);
            end while(result[7:0]<i+m);
            link_io(1,'h800+129*(i%3),129*m);
            for(integer j=0;j<m;j=j+1) check_rx(j,first+i+j);
            i=i+m; ack(i);
        end
        finish_batch(0,n);
    endtask
    task automatic write_many(input integer first,input integer n);
        integer i;
        i=0; launch(1,n);
        while(i<n) begin
            do begin
                poll('h1E);
                if(result[26:24]!==0 || result[15:8]!==i[7:0]) $fatal(1,"write progress %h",result);
            end while(i-result[7:0]>=3);
            send_block(first+i,i); i=i+1;
        end
        finish_batch(0,n);
        for(integer j=0;j<n*512;j=j+1)
            if(card.mem[first*512+j]!==pattern(first+j/512,j%512)) $fatal(1,"written byte %d",j);
    endtask
    realtime t0, first_edge, last_edge;
    integer nedge, nc;
    always @(posedge new_sck) begin
        if (nedge==0) first_edge=$realtime;
        last_edge=$realtime; nedge=nedge+1;
    end
    task automatic bench(input integer extra,input integer count);
        overhead=extra;
        command(18,0,0); nc=calls; t0=$realtime; nedge=0;
        read_many(0,12,count);
        $display("READ 12 x512, max %0d, +%0d ns: %0.1f kB/s (%0d calls, %0d clocks, span %0.1f us)",
                 count,extra,6144.0e6/($realtime-t0),calls-nc,nedge,(last_edge-first_edge)/1000);
        stop_read();
        if(count==1) begin
            command(25,16,0); nc=calls; t0=$realtime; nedge=0;
            write_many(16,12);
            $display("WRITE 12 x512, +%0d ns: %0.1f kB/s (%0d calls, %0d clocks, span %0.1f us)",
                    extra,6144.0e6/($realtime-t0),calls-nc,nedge,(last_edge-first_edge)/1000);
            stop_write();
        end
        overhead=0;
    endtask
    integer k,base,w0;
    // Чистый участок без первых/последних операций LINK. Хост успевает
    // обслуживать очередь при непрерывном такте карты.
    realtime t1;
    always @(posedge clk) if (dut.st==7 && nedge>0 && overhead==0 && dut.total==12) begin
        if(dut.done==0) t1=$realtime;
        if(dut.done==11) $display("SPI %s: %0.1f kB/s (11 intervals)", dut.writing?"TX":"RX",5632.0e6/($realtime-t1));
    end
    initial begin
        #200; rst_n=1; #200;
        if ($test$plusargs("warm")) begin card.spi=1; card.idle=0; card.delay_ns=14.0; end
        $display("initial SPI=%b delay=%0.2f ns",card.spi,card.delay_ns);
        wake();
        card.no_hs=1; command(6,'h00FFFFF1,4); card.no_hs=0;
        command(17,1,0); op(3,1000); link_io(1,'h800,129); check_rx(0,1);
        if($test$plusargs("smoke")) begin $display("PASS smoke"); $finish; end
        switch_hs(0); switch_hs(1);
        card.launch_rising=1; setreg('h18,'h300);
        command(17,12,0); op(3,1000); link_io(1,'h800,129); check_rx(0,12);
        card.launch_rising=0;
        for (k=0;k<4;k=k+1) begin
            // Несколько разных фаз при разных задержках возврата. В последней пробе
            // добавлены 10 нс пути платы и ввода относительно фронта внутри кристалла.
            if (k==3) card.delay_ns=24;
            setreg('h18,'h300|(k<<10)); poll('h18);
            if (result[11:0]!==('h300|(k<<10))) $fatal(1,"CTRL %h",result);
            command(17,k,0); op(3,1000); link_io(1,'h800,129); check_rx(0,k);
        end
        card.delay_ns=$test$plusargs("warm") ? 14.0 : 2.5;
        setreg('h18,'h700);
        $display("PASS init, CMD6, CMD17, four taps"); $fflush;
        command(18,0,0); launch(0,7);
        do begin
            poll('h1E);
            if(!result[28]) $fatal(1,"RX stopped early %h %h",result,detail);
        end while(result[7:0]!=3);
        base=card.edges; #80000;
        if(card.edges!=base || new_sck!==0) $fatal(1,"RX full");
        link_io(1,'h800,387);
        for(k=0;k<3;k=k+1) check_rx(k,k);
        // Ошибка по пути RX -> S31. Повтор чтения до ACK обязан вернуть тот же блок.
        words[55]=words[55]^1;
        begin : link_crc
            reg [15:0] c;
            c=0;
            for (integer b=0;b<514;b=b+1) c=update(c,words[b/4][31-8*(b%4)-:8]);
            if (c===0) $fatal(1,"undetected LINK error");
        end
        link_io(1,'h800,129); check_rx(0,0);
        ack(3); ack(3);
        do begin
            poll('h1E);
            if(!result[28]) $fatal(1,"RX stopped early %h %h",result,detail);
        end while(result[7:0]!=6);
        setreg('h1E,'h53544F50); finish_batch(7,6); stop_read();
        command(18,4,0); read_many(4,2,2); read_many(6,3,3); stop_read();
        card.bad_crc=3; command(18,2,0); launch(0,4); finish_batch(2,1);
        link_io(1,'h800,129); check_rx(0,2); stop_read(); card.bad_crc=-1;
        card.bad_token=4; command(18,2,0); launch(0,4); finish_batch(1,2);
        if(detail[23:16]!==8) $fatal(1,"token"); stop_read(); card.bad_token=-1;
        for(k=0;k<4;k=k+1) begin
            command(18,0,0); launch(0,4); #(k*42000+1000);
            setreg('h1E,'h53544F50); finish_batch(7,0); stop_read();
        end
        $display("PASS full ring, retry, continuation, CRC, error token, CMD12"); $fflush;
        command(25,1,0); w0=card.written; launch(1,3);
        fill(0,1,0); link_io(0,'hC00,64);
        #50000;
        if (card.wn!=0 || progress[15:8]!=0) $fatal(1,"partial");
        link_io(0,'hC00+65,64); finish_batch(7,0);
        if(!result[30] || card.written!=w0) $fatal(1,"hole"); stop_write();
        command(25,1,0); launch(1,2); fill(0,1,1); link_io(0,'hC00,129);
        finish_batch(7,0); if(!result[30]) $fatal(1,"stale tag"); stop_write();
        command(25,1,0); launch(1,3); send_block(1,0);
        fill(0,2,1); words[19]=words[19]^32'h100; link_io(0,'hC00+129,129);
        send_block(3,2); finish_batch(4,1);
        if (detail[20:16]!==11 || card.written!=w0+1) $fatal(1,"bad LINK CRC");
        stop_read();
        card.reject=3; command(25,2,0); launch(1,3);
        for(k=0;k<3;k=k+1) send_block(2+k,k);
        finish_batch(4,1); if(detail[20:16]!==13) $fatal(1,"reject");
        stop_read(); card.reject=-1;
        command(25,3,0); write_many(3,3); write_many(6,2); stop_write();
        // Четвёртый блок до освобождения самого первого. Затереть его нельзя.
        command(25,10,0); launch(1,4);
        for(k=0;k<4;k=k+1) send_block(10+k,k);
        finish_batch(7,1);
        if (!result[30] || result[15:8]!=3) $fatal(1,"TX overflow");
        for (k=0;k<512;k=k+1) if(card.mem[10*512+k]!==pattern(10,k)) $fatal(1,"overwrite");
        stop_write();
        card.mute=1; command(25,2,0); launch(1,1); send_block(2,0); finish_batch(5,0);
        stop_write(); card.mute=0;
        card.program_ns=1600000; command(25,0,0); launch(1,2); send_block(0,0);
        #300000; setreg('h1E,'h53544F50); finish_batch(7,1);
        if ($realtime<card.ready_at) $fatal(1,"early busy stop");
        stop_write();
        card.program_ns=2200000; command(25,0,0); launch(1,2); send_block(0,0); send_block(1,1);
        finish_batch(6,0);
        if (!result[31] || $realtime>=card.ready_at) $fatal(1,"busy timeout");
        op(4,10000); stop_write(); card.program_ns=13000;
        $display("PASS CMD25 holes, stale tag, CRC, reject, retry, silence, busy, timeout"); $fflush;
        if (!$test$plusargs("short")) begin
            bench(0,1); bench(40000,1); bench(40000,2);
        end
        if (!$test$plusargs("warm")) begin
            command(18,0,0); card.removed=1; card.miso=1;
            launch(0,2); finish_batch(3,0);
            setreg('h18,75);
            card.removed=0; card.read_mode=0; card.front=card.back;
            $display("PASS removal"); $fflush;
        end else begin
            setreg('h18,75); op(1,1);
        end
        // Повторная инициализация той же карты без сброса питания.
        old=1; wake(); command(17,10,0); op(3,1024); link_io(1,'h800,129); check_rx(0,10);
        setreg('h18,75); op(1,1);
        $display("PASS handover to fb_sdspi, %0d commands, %0d writes",card.commands,card.written); $fflush;
        $finish;
    end
    initial begin #70000000; $fatal(1,"watchdog st=%h detail=%h",progress,detail); end
endmodule
