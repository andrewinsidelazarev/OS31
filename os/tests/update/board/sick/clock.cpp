#include "os.h"
int main() { os_serve("clock"); os_sleep_ms(1500); *reinterpret_cast<volatile int*>(4) = 1; return 0; }
