#define HK_JOIN2(name, variant) hk_##name##_##variant
#define HK_JOIN(name, variant) HK_JOIN2(name, variant)
#define cr_sin HK_JOIN(sin, HK_VARIANT)
#define cr_cos HK_JOIN(cos, HK_VARIANT)
#define cr_tan HK_JOIN(tan, HK_VARIANT)
#define cr_asin HK_JOIN(asin, HK_VARIANT)
#define cr_acos HK_JOIN(acos, HK_VARIANT)
#define cr_atan HK_JOIN(atan, HK_VARIANT)
#define cr_sinh HK_JOIN(sinh, HK_VARIANT)
#define cr_cosh HK_JOIN(cosh, HK_VARIANT)
#define cr_tanh HK_JOIN(tanh, HK_VARIANT)
#define cr_exp HK_JOIN(exp, HK_VARIANT)
#define cr_log HK_JOIN(log, HK_VARIANT)
#define cr_log2 HK_JOIN(log2, HK_VARIANT)
#define cr_log10 HK_JOIN(log10, HK_VARIANT)
#define cr_cbrt HK_JOIN(cbrt, HK_VARIANT)
#define cr_atan2 HK_JOIN(atan2, HK_VARIANT)
#define cr_pow HK_JOIN(pow, HK_VARIANT)
#define cr_hypot HK_JOIN(hypot, HK_VARIANT)

#if defined(__x86_64__) && !defined(__FMA__)
/* The system's fma isn't exact everywhere, and roundeven is missing on Windows. */
double hk_soft_fma(double x, double y, double z);
double hk_soft_roundeven(double x);
#define __builtin_fma hk_soft_fma
#define __builtin_roundeven hk_soft_roundeven
#endif
