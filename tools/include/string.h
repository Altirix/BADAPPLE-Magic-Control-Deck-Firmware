/* The little of the C library that the elliptic-curve code (p256-cortex-m4) needs. Rust brings the functions
   themselves. With this, LLVM alone builds the firmware: no Arm toolchain with a C library is needed. */
#ifndef DECK_STRING_H
#define DECK_STRING_H

#include <stddef.h>

int memcmp(const void *a, const void *b, size_t length);
void *memcpy(void *restrict to, const void *restrict from, size_t length);
void *memset(void *to, int value, size_t length);

#endif
