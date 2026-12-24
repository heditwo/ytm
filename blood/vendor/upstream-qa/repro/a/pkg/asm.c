#include <stdint.h>
#define LIB(lib) __asm__(".section .deplibs,\"MS\",%0x6fff4c04,1\n.asciz \"" lib "\"\n.previous")
LIB("m");
int32_t repro_value(void) { return 7; }
