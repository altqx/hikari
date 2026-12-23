/* Correctly rounded maths functions: the same bits on every system and processor. */
#ifndef HIKARI_CMATH_H
#define HIKARI_CMATH_H

#define HK_UNARY_FUNCTIONS(_) \
  _(sin) _(cos) _(tan) _(asin) _(acos) _(atan) _(sinh) _(cosh) _(tanh) \
  _(exp) _(log) _(log2) _(log10) _(cbrt)
#define HK_BINARY_FUNCTIONS(_) _(atan2) _(pow) _(hypot)

#ifdef __cplusplus
extern "C" {
#endif

#define HK_UNARY(name) double hk_##name(double x);
#define HK_BINARY(name) double hk_##name(double x, double y);
HK_UNARY_FUNCTIONS(HK_UNARY)
HK_BINARY_FUNCTIONS(HK_BINARY)
#undef HK_UNARY
#undef HK_BINARY

#ifdef __cplusplus
}
#endif

#endif
