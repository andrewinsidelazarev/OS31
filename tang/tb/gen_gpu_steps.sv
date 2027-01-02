// Составитель памяти программ ускорителя: 256 слов функции dec модуля os_gpu (номер программы — старшие три
// разряда адреса, номер шага — младшие пять) в файл os_gpu_steps.hex. Запуск: sh tang/scripts/gen_gpu_steps.sh
// Текст dec сценарий вырезает из os_gpu.sv в dec.svh, поэтому второй копии программ нет.
`timescale 1ns/1ps
module gen_gpu_steps;
`include "dec.svh"
    integer f, i;
    initial begin
        f = $fopen("os_gpu_steps.hex", "wb");
        for (i = 0; i < 256; i = i + 1) $fwrite(f, "%09x\n", dec(i[7:5], i[4:0]));
        $fclose(f);
        $finish;
    end
endmodule
