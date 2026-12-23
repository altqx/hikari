#include "hikari-cmath.h"

#if defined(__x86_64__)
#include <cpuid.h>

static int detect_fma(void)
{
  unsigned a, b, c, d;
  if (!__get_cpuid(1, &a, &b, &c, &d))
    return 0;
  const unsigned needed = bit_FMA | bit_AVX | bit_OSXSAVE;
  if ((c & needed) != needed)
    return 0;
  unsigned low, high;
  __asm__("xgetbv" : "=a"(low), "=d"(high) : "c"(0));
  return (low & 6) == 6;
}

static int has_fma(void)
{
  static int known = -1;
  int value = __atomic_load_n(&known, __ATOMIC_RELAXED);
  if (__builtin_expect(value < 0, 0)) {
    value = detect_fma();
    __atomic_store_n(&known, value, __ATOMIC_RELAXED);
  }
  return value;
}

#define UNARY(name) \
  double hk_##name##_fma(double); \
  double hk_##name##_base(double); \
  double hk_##name(double x) { return has_fma() ? hk_##name##_fma(x) : hk_##name##_base(x); }
#define BINARY(name) \
  double hk_##name##_fma(double, double); \
  double hk_##name##_base(double, double); \
  double hk_##name(double x, double y) { return has_fma() ? hk_##name##_fma(x, y) : hk_##name##_base(x, y); }
#else
#define UNARY(name) \
  double hk_##name##_fma(double); \
  double hk_##name(double x) { return hk_##name##_fma(x); }
#define BINARY(name) \
  double hk_##name##_fma(double, double); \
  double hk_##name(double x, double y) { return hk_##name##_fma(x, y); }
#endif

HK_UNARY_FUNCTIONS(UNARY)
HK_BINARY_FUNCTIONS(BINARY)
