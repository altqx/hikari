#include <math.h>

double hk_soft_roundeven(double x)
{
  double rounded = round(x);
  if (fabs(rounded - x) == 0.5)
    rounded = 2.0 * round(x * 0.5);
  return copysign(rounded, x);
}
