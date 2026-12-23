#include "copies.h"

unsigned shared_total;

unsigned second_sum(unsigned seed)
{
    return shared_total + sum_bytes(seed);
}
