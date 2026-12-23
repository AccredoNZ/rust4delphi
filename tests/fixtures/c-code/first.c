#include "copies.h"

/* A tentative definition, which MSVC emits as a common symbol. */
unsigned shared_total;

unsigned second_sum(unsigned seed);

unsigned c_code_first(unsigned seed)
{
    shared_total = sum_bytes(seed);
    return second_sum(seed);
}

__declspec(dllimport) void __stdcall RaiseException(
    unsigned long code, unsigned long flags, unsigned long count, const void *arguments);

/* Raises an exception through this frame after it writes length bytes. */
void c_code_raise(unsigned length)
{
    volatile char buffer[8];
    unsigned index;
    for (index = 0; index < length; index++)
        buffer[index] = 'A';
    RaiseException(0xE0000001UL, 0, 0, 0);
    buffer[0] = 0;
}

static __declspec(thread) unsigned calls = 40;

/* Counts the calls of each thread. The count starts at 40. */
unsigned c_code_count(void)
{
    return ++calls;
}

/* Writes past the buffer when length is larger than 8. */
void c_code_fill(unsigned length)
{
    volatile char buffer[8];
    unsigned index;
    for (index = 0; index < length; index++)
        buffer[index] = 'A';
}
