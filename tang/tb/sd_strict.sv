// SPDX-License-Identifier: Apache-2.0
// Побитовая модель SDHC для tb_sdcard. Содержимое секторов живёт только в симуляторе.
// Адреса и контрольные суммы берутся с проводов. Неверный порядок команд — ошибка стенда.
module sd_strict(input wire cs, sck, mosi, output reg miso);
    reg [7:0] mem[0:32767], buf_w[0:513], fifo[0:1023];
    integer front=0, back=0, count=0, bits=0, idle_clocks=0, blockno=0;
    integer read_mode=0, write_mode=0, wn=0, bad_crc=-1, bad_token=-1, reject=-1;
    integer written=0, stops=0, refusals=0, commands=0, edges=0, gap=40;
    reg spi=0, idle=1, app=0, crc_on=0, hs=0, removed=0, no_hs=0, mute=0;
    reg [47:0] cmd;
    reg [7:0] isr, osr;
    realtime delay_ns=2.5, program_ns=13000, ready_at=0, clk_at=0, fall_at=0, data_at=0;
    integer switch_at=0;
    initial begin
        miso=1;
        for (integer i=0;i<32768;i=i+1) mem[i]=(i*59)^(i>>3)^(i>>9);
    end
    function automatic [15:0] add(input [15:0] a,input [7:0] v);
        reg [15:0] c;
        c=a ^ {v,8'h00};
        for(integer i=0;i<8;i=i+1) c=c[15] ? (c<<1)^16'h1021 : c<<1;
        add=c;
    endfunction
    task automatic put(input [7:0] v);
        if (back-front>=1024) $fatal(1,"FIFO overflow");
        fifo[back%1024]=v; back=back+1;
    endtask
    task automatic data_block;
        reg [15:0] c;
        repeat(gap) put(255);
        if (blockno==bad_token || blockno>=64) begin put(8'h08); read_mode=0; end
        else begin
            put(254); c=0;
            for (integer i=0;i<512;i=i+1) begin
                put(mem[blockno*512+i]); c=add(c,mem[blockno*512+i]);
            end
            if (blockno==bad_crc) c=c^1;
            put(c[15:8]); put(c[7:0]);
            blockno=blockno+1;
        end
    endtask
    task automatic execute;
        reg [5:0] k;
        reg [31:0] arg;
        reg [6:0] crc7;
        reg [15:0] crc16;
        reg [7:0] v;
        k=cmd[45:40]; arg=cmd[39:8]; commands=commands+1;
        crc7=0;
        for (integer i=47;i>=8;i=i-1) crc7=(crc7<<1)^((cmd[i]^crc7[6])?7'h09:0);
        if (cmd[7:0]!=={crc7,1'b1}) $fatal(1,"CRC7 CMD%0d %h",k,cmd);
        if (!spi && (k!=0 || idle_clocks<74)) $fatal(1,"SPI entry");
        if (idle && !(k==0 || k==8 || k==55 || k==41 || k==59)) $fatal(1,"idle CMD%0d",k);
        if (read_mode && k!=12) $fatal(1,"missing CMD12");
        if (k==12) begin
            read_mode=0; write_mode=0; front=back; put(8'h3C); stops=stops+1;
        end
        put(255);
        case (k)
            0: begin spi=1; idle=1; hs=0; crc_on=0; put(1); end
            8: begin put(1); put(0); put(0); put(1); put(8'hAA); end
            55: put(idle);
            41: begin
                if (!app || !arg[30]) $fatal(1,"ACMD41");
                idle=0; put(0);
            end
            58: begin put(0); put(8'hC0); put(255); put(128); put(0); end
            59: begin crc_on=arg[0]; put(0); end
            6: if (no_hs) put(4);
            else begin
                if (arg[30:0]!=31'h00FFFFF1) $fatal(1,"CMD6 arg");
                put(0); repeat(4) put(255); put(254); crc16=0;
                for (integer i=0;i<64;i=i+1) begin
                    case(i)
                        1:v=90;
                        13:v=3;
                        16:v=1;
                        17:v=1;
                        default:v=0;
                    endcase
                    put(v); crc16=add(crc16,v);
                end
                put(crc16[15:8]); put(crc16[7:0]);
                if (arg[31]) switch_at=edges+8*(back-front+1);
            end
            17: begin put(0); blockno=arg; data_block(); end
            18: begin put(0); blockno=arg; read_mode=1; end
            12: begin put(0); repeat(7) put(0); end
            25: begin
                if (!crc_on) $fatal(1,"CMD25 without CMD59");
                put(0); blockno=arg; write_mode=1;
            end
            13: begin put(0); put(0); end
            default:$fatal(1,"unexpected CMD%0d",k);
        endcase
        app=k==55;
    endtask
    task automatic receive_byte(input [7:0] v);
        reg [15:0] c;
        if ($realtime<ready_at && v!=255) $fatal(1,"command during busy %h",v);
        if (write_mode==2) begin
            buf_w[wn]=v; wn=wn+1;
            if (wn==514) begin
                c=0;
                for(integer i=0;i<514;i=i+1) c=add(c,buf_w[i]);
                write_mode=1;
                if (c!==0 || blockno==reject) begin
                    refusals=refusals+1; put(c!==0 ? 8'hEB : 8'hED);
                end else begin
                    for(integer i=0;i<512;i=i+1) mem[blockno*512+i]=buf_w[i];
                    written=written+1; blockno=blockno+1;
                    if (!mute) put(8'hE5);
                end
                if (!mute) begin
                    put(255); // карта имеет право начать занятость с задержкой
                    ready_at=$realtime+program_ns;
                end
            end
        end else if (count!=0 || v[7:6]==1) begin
            cmd={cmd[39:0],v}; count=count+1;
            if (count==6) begin count=0; execute(); end
        end else if (write_mode==1 && v==8'hFC) begin wn=0; write_mode=2; end
        else if (write_mode==1 && v==8'hFD) begin
            write_mode=0; put(255); ready_at=$realtime+13000; stops=stops+1;
        end else if (v!==255) $fatal(1,"unexpected MOSI byte %h",v);
    endtask
    always @(negedge cs) begin bits=0; osr=255; miso=1; end
    always @(posedge cs) begin
        if (!removed && (write_mode!=0 || read_mode!=0 || $realtime<ready_at))
            $fatal(1,"card abandoned");
        miso=1;
    end
    always @(mosi) begin
        if (!cs && $realtime-clk_at<2.0) $fatal(1,"MOSI hold");
        data_at=$realtime;
    end
    // Вариант со сменой данных после предыдущего фронта и распространённый
    // SPI-вариант со сменой по спаду. Интервал до следующей выборки различен.
    reg launch_rising=0;
    task automatic drive_next;
        if ((bits%8)==0) begin
            if (front==back && read_mode) data_block();
            if (front!=back) begin osr=fifo[front%1024]; front=front+1; end
            else osr=$realtime<ready_at ? 0 : 255;
        end else osr={osr[6:0],1'b1};
        miso <= #(delay_ns) osr[7];
    endtask
    always @(posedge sck) begin
        if ($realtime>100 && !removed) begin
            if ($realtime-clk_at<(idle ? 2499.0 : hs ? 19.99 : 39.99))
                $fatal(1,"clock period %f hs=%d idle=%d",$realtime-clk_at,hs,idle);
            if (!cs && ($realtime-data_at<6.0 || $realtime-fall_at<7.0))
                $fatal(1,"MOSI setup / SCK low");
        end
        clk_at=$realtime; edges=edges+1;
        if (switch_at==edges) hs=1;
        if (cs && mosi) idle_clocks=idle_clocks+1;
        if (!cs && !removed) begin
            isr={isr[6:0],mosi}; bits=bits+1;
            if ((bits%8)==0) receive_byte(isr);
            if (launch_rising) drive_next();
        end
    end
    always @(negedge sck) begin
        fall_at=$realtime;
        if (!cs && !removed) begin
            if ($realtime-clk_at<7.0) $fatal(1,"SCK high");
            if (!launch_rising) drive_next();
        end else miso<=1;
    end
endmodule
