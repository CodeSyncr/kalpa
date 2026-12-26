/* Included before the musl files whose functions libSystem has from
 * elsewhere, or wraps (build.sh): each is renamed, and hidden.
 *   j1: libm.cpp gives j1(-inf) a Mac's sign;
 *   asinh, atanh: libm.cpp raises the flags musl's miss for tiny x;
 *   lgammal: libm.cpp gives lgamma's sign a Mac's rules;
 *   tgammal: libm.cpp corrects the sign musl gets wrong below -13. */
#define j1 __anuvad_musl_j1
#define asinh __anuvad_musl_asinh
#define atanh __anuvad_musl_atanh
#define lgammal __anuvad_musl_lgammal
#define tgammal __anuvad_musl_tgammal
hidden double j1(double);
hidden double asinh(double);
hidden double atanh(double);
hidden long double lgammal(long double);
hidden long double tgammal(long double);
/* lgammal.c's own name for lgammal_r, which musl's libm.h doesn't declare. */
hidden long double __lgammal_r(long double, int *);
