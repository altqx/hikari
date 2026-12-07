#include <math.h>
#include <stdio.h>

int main(int argc, char **)
{
    const double x = 7.5 + argc;
    printf("%g %g %g %g %g %g %g %g %g\n", ceil(x), floor(x), fma(x, x, x), fmax(x, 2.0), fmin(x, 2.0), fmod(x, 2.0),
        round(x), sqrt(x), trunc(x));
}
