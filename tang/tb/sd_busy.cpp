// SPDX-License-Identifier: Apache-2.0
// Дополнение к tb_sdcard для Verilator. Параметры моста — реальные.
// Нулевой сектор имеет CRC16=0. Вернув E5, карта держит ноль все пять секунд.
#include "Vmain.h"
#include <cstdio>
#include <cstdlib>

int main(int argc, char **argv) {
    Verilated::commandArgs(argc, argv);
    Vmain d;
    unsigned bits=0;
    auto tick = [&]() {
        bool high = d.sd_sck;
        d.clk=1;
        d.eval();
        if (high && !d.sd_sck) {
            ++bits;
            if (bits>=516*8 && bits<517*8)
                d.sd_miso=(0xE5>>(7-(bits&7)))&1;
            if (bits>=517*8) d.sd_miso=0;
        }
        d.clk=0;
        d.eval();
    };
    d.clk=0; d.rst_n=0; d.sd_miso=1; d.rd_clk=0; d.rd_addr=0;
    d.tx_we=0; d.ctrl_we=0; d.ptr_we=0; d.cmd_we=0; d.strm_we=0;
    d.batch_we=0; d.ack_we=0; d.wdata=0; d.push=0; d.tx_waddr=0;
    d.r_ready=1;
    for(int i=0;i<8;i++) tick();
    d.rst_n=1; d.ctrl_we=1; d.wdata=0x700; tick();
    d.ctrl_we=0; d.batch_we=1; d.wdata=0x52C1FE01; tick();
    d.batch_we=0; d.push=1;
    for (int i=0;i<=128;i++) {
        d.tx_waddr=i;
        d.wdata=i==128 ? 0xFF00 : 0;
        tick();
    }
    d.push=0;
    int wait=0;
    while (((d.detail>>9)&15)!=6 && wait++<40000) tick();
    if (!(d.progress>>31) || wait>40000) {
        std::printf("response missing: %08x %08x %u\n",d.progress,d.detail,bits);
        return 1;
    }
    unsigned n=0;
    constexpr unsigned limit=60750000u*5;
    while ((d.status&1) && n<limit+64) { tick(); ++n; }
    std::printf("PROGRAM %u cycles, %0.9f s, progress=%08x detail=%08x status=%08x\n",
                n,n/60750000.0,d.progress,d.detail,d.status);
    if (n<limit || n>=limit+24 || (d.progress&0x9FFFFFFF)!=0x8E010100 ||
        (d.status&7)!=2 || d.sd_sck || d.sd_cs_n) return 1;
    std::puts("PASS 5 s");
    d.final();
    return 0;
}
