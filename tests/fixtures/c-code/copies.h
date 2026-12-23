#include <string.h>

/* Each file that includes this brings a COMDAT copy with its own unwind record.
   The array makes MSVC add a stack cookie. */
__declspec(noinline) __inline unsigned sum_bytes(unsigned seed)
{
    volatile unsigned char buffer[32];
    unsigned index, sum = 0;
    for (index = 0; index < sizeof(buffer); index++)
        buffer[index] = (unsigned char)(seed + index);
    for (index = 0; index < sizeof(buffer); index++)
        sum += buffer[index];
    return sum;
}
