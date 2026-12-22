/* Configuration for the unmodified OpenBLAS x86-64 ddot.c translation unit.
 * Its portable double-precision path needs no CPU-specific microkernel. */
#ifndef HOMESTEAD_DDOT_H
#define HOMESTEAD_DDOT_H
#define FLOAT double
#define BLASLONG long
#define CNAME homestead_ddot
double CNAME(BLASLONG n, FLOAT *x, BLASLONG inc_x, FLOAT *y, BLASLONG inc_y);
#endif
