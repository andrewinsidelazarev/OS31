// Распаковка UPLOAD4 (слот 4, ревизия 000D): блоки 4×4 → точки RGB565, со сглаживанием швов между
// блоками и синим шумом при округлении цвета. Сила — младшие разряды слова команды (look):
//   0 — полностью: порог шва 18 из 255, шум на весь шаг цвета. Ноль, чтобы служба экрана, которая силу
//       не задаёт, сразу показывала сглаженное видео;
//   1 — мягко: порог 5, шум только там, где округление ровно посередине;
//   2, 3 — без сглаживания и шума: точка в точку как у ревизии 000C.
// СРЕДНИЕ РЯДЫ. Память блоков отдаёт одно слово за такт. Шву между рядами блоков нужны точки двух
// блоков — два чтения на канал цвета. В рядах 1 и 2 блока такого шва нет: хватает одного чтения, и
// канал идёт за такт, а не за два. В среднем 4,5 такта на точку вместо 6.
//
// КАК УСТРОЕН БЛОК. Блок 4×4 — два слова: цвета A и B (RGB565) и карта, по два бита на точку. Точка
// берёт A, B или одну из двух смесей между ними. Цвета соседних блоков ничем не связаны, поэтому на
// плавных переходах граница блоков видна как сетка — шов. Здесь он и сглаживается.
// ПОРЯДОК. Полоса — ряд блоков шириной в картинку. Память держит две полосы: свою и соседнюю, сверху
// или снизу. Точка проходит два сглаживания: сначала через шов между полосами, затем через шов между
// блоками в строке. Каналы цвета идут по очереди: зелёный, красный, синий.

// СГЛАЖИВАНИЕ ОДНОГО ШВА. Четыре точки подряд поперёк шва: a — с нашей стороны, дальняя; b — наша, у
// шва (её и правим); c и d — за швом. Новая b = (6a + 5b + 4c + d + 8) / 16. Если точки различаются
// сильнее порога, это не шов, а край предмета в самой картинке, — b остаётся прежней. Разброс
// меряется по зелёному, он идёт первым; решение держится и для красного с синим.
//
// УЗЕЛ ОДИН НА ОБА ШВА. Точки у шва между полосами (ряды 0 и 3) идут по такту через один, и
// свободный такт достаётся шву в строке; в рядах 1 и 2 шва между полосами нет, и узел весь отдан
// строке. across — какой шов сейчас: 1 — в строке. Решение у каждого шва своё (pass): их точки в
// конвейере перемешаны. en = 0 останавливает все ступени разом. От входа до результата — 4 такта.
//
// ТРИГГЕРЫ. Цепочку сдвига синтез Gowin сам переносит в память RAM16, а она занимает место шести ячеек
// логики. Ячейки в кристалле на исходе (98 %), триггеров же свободна треть, поэтому у цепочек стоит
// пометка syn_srlstyle = "registers": 19 блоков RAM16 вернулись в триггеры.
//
// СЛОЖЕНИЯ. 6a + 5b + 4c + d + 8 = 4(s + c) + s + u + 2, где s = a + b + 1, u = a + d + 1: пять сложений
// без единого умножения. Единицы прибавляет перенос — лишний младший разряд с единицей у обоих чисел.
module os_dbk (
    input wire clk, en,
    input wire [8:0] a,b,c,d, input wire green, filter, across, input wire [1:0] look,
    output reg [8:0] result
);
    function automatic [8:0] lo(input [8:0] u,v); lo = u < v ? u : v; endfunction
    function automatic [8:0] hi(input [8:0] u,v); hi = u < v ? v : u; endfunction
    reg [8:0] l0,h0,l1,h1, mn,mx, c0;
    reg [8:0] b0 /* synthesis syn_srlstyle = "registers" */, b1 /* synthesis syn_srlstyle = "registers" */, b2 /* synthesis syn_srlstyle = "registers" */;
    reg [9:0] s,u;
    reg [10:0] v,w;
    reg [12:0] total;
    reg [1:0] g /* synthesis syn_srlstyle = "registers" */, ok /* synthesis syn_srlstyle = "registers" */;
    reg [2:0] side /* synthesis syn_srlstyle = "registers" */;
    reg [1:0] pass;
    wire [10:0] s2 = {a,1'b1} + {b,1'b1};
    wire [10:0] u2 = {a,1'b1} + {d,1'b1};
    wire [11:0] w2 = {s,1'b1} + {u,1'b1};
    wire [13:0] t2 = {v,2'b00,1'b1} + {2'b00,w,1'b1};
    always @(posedge clk) if(en) begin
        g <= {g[0],green}; ok <= {ok[0],filter}; side <= {side[1:0],across};
        b0 <= b; b1 <= b0; b2 <= b1;
        l0 <= lo(a,b); l1 <= lo(c,d); h0 <= hi(a,b); h1 <= hi(c,d);
        mn <= lo(l0,l1); mx <= hi(h0,h1);
        // Q5.3 (красный, синий) / Q6.3 (зелёный): порог в половинах шага 8-битного зелёного
        if (g[1]) pass[side[1]] <= ok[1] && (mx - mn < (look[1] ? 9'd0 : look[0] ? 9'd10 : 9'd36));
        s <= s2[10:1]; u <= u2[10:1]; c0 <= c;
        v <= s + c0; w <= w2[11:1];
        total <= t2[13:1];
        result <= pass[side[2]] ? total[12:4] : b2;
    end
endmodule

module os_unpack4 (
    input wire clk, rst_n, abort, start,
    input wire [1:0] look,
    input wire [7:0] columns, input wire [9:0] groups,
    input wire in_valid, input wire [31:0] in_word, output wire in_take,
    output wire out_valid, output wire [31:0] out_word, input wire out_take
);
    localparam [2:0] IDLE=0, LOAD=1, RUN=2, TAIL=3, WAIT_LAST=4;
    reg [2:0] state;
    reg [9:0] left;
    reg [7:0] last;
    reg [9:0] x;
    reg [1:0] row,ch;
    reg curr,bank,first,part;
    reg [31:0] pixels;
    reg pending;
    reg [13:0] val /* synthesis syn_srlstyle = "registers" */;                       // по разряду на ступень конвейера: в ней есть точка (см. «МЕТКИ»)
    wire run = state == RUN || state == TAIL;
    wire step = !pending || out_take;
    wire [8:0] addr = {bank ^ (state == LOAD ? !first : !curr),x[9:2]};
    wire atend = x[9:2] == last;
    // следующий отсчёт — в среднем ряду блока: соседний блок читать не надо, curr остаётся 1
    wire eol = ch==2 && atend && x[1:0]==3;
    wire plain = state==RUN && (eol ? !row[1] : row[1]^row[0]);
    // Полосу принимаем, когда начало конвейера пусто: последние точки ряда 2 должны пройти узел
    // сглаживания раньше, чем в него придут точки ряда 3. Ожидание — до четырёх тактов на полосу.
    wire fresh = state == LOAD && in_valid && val[3:0] == 4'd0;
    assign in_take = fresh && !abort;
    assign out_word = pixels;
    assign out_valid = pending && !abort;
    reg [31:0] ep [0:511], maps [0:511];
    reg [31:0] e, idx;
    always @(posedge clk) begin
        if(in_take && !part) ep[addr] <= in_word;
        if(in_take && part) maps[addr] <= in_word;
        if(step) begin e <= ep[addr]; idx <= maps[addr]; end
    end
    // СИНИЙ ШУМ. При переводе в RGB565 цвет теряет младшие разряды, и плавный переход распадается на
    // ступени. Перед отбрасыванием к цвету прибавляется число из таблицы 64×64, своё у каждой точки:
    // ступени рассыпаются в мелкое зерно, которое глаз усредняет. Место в таблице (seed) у каждой
    // команды UPLOAD4 новое, иначе зерно стояло бы на экране неподвижным узором.
    reg [15:0] seed;
    reg [4:0] nx;
    reg [5:0] ny;
    reg [8:0] outcol;
    reg odd;
    wire [7:0] noise;
    vp_noise_rom grain(.clk(clk), .addr({ny,nx}), .q(noise));
    // ОБХОД. LOAD принимает полосу: слово цветов, слово карты, и так по всем блокам. RUN идёт по точкам:
    // у каждого канала сначала читается соседняя полоса (curr = 0), затем своя (curr = 1). Соседняя —
    // верхняя для ряда 0 и нижняя для ряда 3, поэтому перед рядом 3 принимается следующая полоса.
    // TAIL — ещё две точки за концом последней строки: они выталкивают из конвейера последние точки.
    always @(posedge clk or negedge rst_n) begin
        if(!rst_n) begin state<=IDLE; seed<=16'hace1; end
        else if(abort) state<=IDLE;
        else if(start) begin
            state<=LOAD; first<=1; left<=groups; last<=columns-1'b1;
            bank<=0; row<=0; x<=0; part<=0; ch<=0; curr<=0;
            seed<=(seed>>1) ^ (seed[0] ? 16'hb400:16'h0);
        end else case(state)
            LOAD: if(fresh) begin
                part<=!part;
                if(part) begin
                    if(atend) begin x<=0;state<=RUN;end
                    else x<=x+10'd4;
                end
            end
            RUN,TAIL: if(step) begin
                curr<=!curr || plain;
                if(curr) begin
                    if(ch!=2) ch<=ch+1'b1;
                    else begin
                        ch<=0;
                        if(state==TAIL) begin
                            x<=1;
                            if(x[0]) state<=WAIT_LAST;
                        end else if(atend && x[1:0]==3) begin
                            x<=0;row<=row+1'b1;
                            if(row==2) begin
                                first<=0;
                                if(left!=1) state<=LOAD;
                            end
                            if(row==3) begin
                                if(left==1) state<=TAIL;
                                left<=left-1'b1;bank<=!bank;
                            end
                        end else x<=x+1'b1;
                    end
                end
            end
            default: ;
        endcase
    end
    // ЦВЕТ ТОЧКИ. lane — один канал цвета RGB565. color — сам цвет с тремя разрядами дроби: A и B как
    // есть (×8) или смеси 5A + 3B и 3A + 5B. Из полосы нужны две точки: у шва (anchor) и следующая.
    function automatic [5:0] lane(input [15:0] z,input [1:0] sel);
        case(sel)
            0:lane=z[10:5];1:lane={1'b0,z[15:11]};default:lane={1'b0,z[4:0]};
        endcase
    endfunction
    function automatic [8:0] color(input [1:0] i,input [5:0] a,b,input [8:0] c1,c2);
        case(i)
            0:color={a,3'b0};1:color=c1;2:color=c2;default:color={b,3'b0};
        endcase
    endfunction
    reg [1:0] chan,ix;
    reg half,anchor;
    reg [5:0] a1,b1,a2,b2,a3,b3;
    reg [6:0] ab;
    reg [8:0] triple;
    reg [3:0] pick1,pick2,pick3;
    reg [8:0] outer,inner;
    wire [1:0] ii0 = idx[{half,anchor,ix,1'b0} +: 2];
    wire [1:0] ii1 = idx[{half,!anchor,ix,1'b0} +: 2];
    wire [5:0] av=lane(e[15:0],chan), bv=lane(e[31:16],chan);
    wire [8:0] cc1=triple+{a2,1'b0}, cc2=triple+{b2,1'b0};
    reg [8:0] mixa,mixb;
    always @(posedge clk) if(step) begin
        chan<=ch; ix<=x[1:0];half<=row[1]^!curr;anchor<=row[0]^!curr;
        a1<=av;b1<=bv;ab<=av+bv; pick1<={ii1,ii0};
        a2<=a1;b2<=b1;triple<=(ab<<1)+ab;pick2<=pick1;
        a3<=a2;b3<=b2;mixa<=cc1;mixb<=cc2;pick3<=pick2;
        inner<=color(pick3[1:0],a3,b3,mixa,mixb);
        outer<=color(pick3[3:2],a3,b3,mixa,mixb);
    end
    reg [8:0] other0,other1;
    always @(posedge clk) if(step) begin other0<=inner;other1<=outer;end
    // МЕТКИ. Вместе с цветом по конвейеру едут признаки: чей это канал (g, r), есть ли рядом шов (vflat,
    // hflat), с какой он стороны (reverse) и есть ли в такте точка вообще (val). Номер разряда — сколько
    // тактов прошло с чтения памяти: 4 — шов между полосами, 9 — шов в строке, 13 — готовый цвет. Между
    // ними нечётное число тактов, поэтому в рядах 0 и 3 два шва попадают в узел по очереди.
    reg [13:0] g /* synthesis syn_srlstyle = "registers" */, r /* synthesis syn_srlstyle = "registers" */;
    reg [9:0] reverse /* synthesis syn_srlstyle = "registers" */, hflat /* synthesis syn_srlstyle = "registers" */;
    reg [8:0] vflat /* synthesis syn_srlstyle = "registers" */;
    wire vedge = (row==0 && !first) || (row==3 && left!=1);
    wire hedge = |x[9:2] && (x[1]^x[0]);
    always @(posedge clk) if(step) begin
        g<={g[12:0],ch==0}; r<={r[12:0],ch==1};
        vflat<={vflat[7:0],vedge};
        hflat<={hflat[8:0],hedge}; reverse<={reverse[8:0],x[1]};
    end
    always @(posedge clk) begin
        if(!rst_n || abort || start) val<=0;
        else if(step) val<={val[12:0],run && curr};
    end
    // Точка без шва между полосами узла не занимает: ждёт своей очереди в aside те же четыре такта.
    wire [8:0] final_channel;
    reg [35:0] aside /* synthesis syn_srlstyle = "registers" */;
    reg [8:0] vert;
    always @(posedge clk) if(step) begin
        aside<={aside[26:0],inner};
        vert<=vflat[8] ? final_channel : aside[35:27];
    end
    // ШОВ В СТРОКЕ. hist — четыре прошлые точки по три канала. Шов проходит между точками 4k−1 и 4k, обе
    // правятся из одних и тех же четырёх точек: левая — в прямом порядке, правая — в обратном (rev).
    reg [8:0] hist [0:11] /* synthesis syn_srlstyle = "registers" */;
    integer n;
    always @(posedge clk) if(step && val[9]) begin
        hist[0]<=vert;
        for(n=1;n<12;n=n+1) hist[n]<=hist[n-1];
    end
    wire rev=reverse[9];
    wire line=val[9];                     // узел занят швом в строке
    os_dbk smooth(.clk(clk),.en(step),
        .a(line ? (rev?hist[2]:hist[8])  : outer),
        .b(line ? hist[5]                : inner),
        .c(line ? (rev?hist[8]:hist[2])  : other0),
        .d(line ? (rev?hist[11]:vert)    : other1),
        .green(line ? g[9] : g[4] && val[4] && vflat[4]),.filter(line ? hflat[9] : 1'b1),.across(line),
        .look(look),.result(final_channel));
    // СБОРКА СЛОВА. Второму сглаживанию нужны две точки впереди, поэтому первые две точки из конвейера
    // пустые — warm их пропускает. Дальше точки складываются парами: чётная в младшую половину слова.
    reg [1:0] warm;
    // Добавка округления берётся на зелёном и держится на весь цвет точки: адрес шума для следующей
    // пары точек уходит уже на красном, иначе при такте на канал шум опаздывал бы.
    wire [3:0] nib=odd?noise[7:4]:noise[3:0];
    wire [2:0] grade=look[1] ? 3'd4 : look[0] ? (nib[3] ? 3'd4:3'd3) : nib[3:1];
    reg [2:0] kept;
    wire [2:0] t=g[13] ? grade:kept;
    wire [8:0] quant=final_channel+t;
    reg [5:0] gg;
    reg [4:0] rr;
    always @(posedge clk) begin
        if(!rst_n || abort || start) begin
            pending<=0;odd<=0;warm<=0;outcol<=0;
            nx<=seed[5:1];ny<=seed[11:6] ^ {seed[0],5'b0};
        end else if(step) begin
            pending<=0;
            if(val[13]) begin
                if(g[13]) begin gg<=quant[8:3];kept<=grade;end
                else if(r[13]) begin
                    rr<=quant[7:3];
                    if(odd && warm[1]) begin
                        if(outcol=={last,1'b1}) begin
                            outcol<=0;nx<=seed[4:0];ny<=ny+1'b1;
                        end else begin
                            nx<=nx+1'b1;outcol<=outcol+1'b1;
                        end
                    end
                end
                else if(!warm[1]) warm<=warm+1'b1;
                else begin
                    pixels<={rr,gg,quant[7:3],pixels[31:16]};
                    odd<=!odd;
                    if(odd) pending<=1;
                end
            end
        end
    end
endmodule
