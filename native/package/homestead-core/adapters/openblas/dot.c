/* Bounded integer vectors. Every product and partial sum fits exactly
 * in binary64, including cancellation, since 256 * 32768^2 = 2^38. */
#include "common.h"
#include <stdio.h>
#include <stdlib.h>

static int number(const char *s, int low, int high)
{
    int negative = *s == '-';
    if (negative)
        ++s;
    if (!*s || (*s == '0' && (negative || s[1])))
        exit(2);
    int v = 0;
    for (; *s; ++s) {
        if (*s < '0' || *s > '9')
            exit(2);
        v = v * 10 + (*s - '0');
        if (v > 32768)
            exit(2);
    }
    v = negative ? -v : v;
    if (v < low || v > high)
        exit(2);
    return v;
}

int main(int argc, char **argv)
{
    if (argc < 5 || argc > 2 + 16 * 513)
        return 2;
    const int repeats = number(argv[argc - 1], 1, 256);
    double x[256], y[256];
    int rows = 0;
    for (int at = 1; at < argc - 1;) {
        int n = number(argv[at++], 1, 256);
        if (argc - 1 - at < 2 * n || ++rows > 16 || (rows > 1 && repeats != 1))
            return 2;
        for (int i = 0; i < n; ++i)
            x[i] = number(argv[at++], -32768, 32767);
        for (int i = 0; i < n; ++i)
            y[i] = number(argv[at++], -32768, 32767);
        double sum = 0;
        for (int i = 0; i < repeats; ++i)
            sum = homestead_ddot(n, x, 1, y, 1);
        if (!(sum >= -0x1p38 && sum <= 0x1p38) || sum != (double)(long long)sum)
            return 3;
        if (printf("%lld\n", (long long)sum) < 0)
            return 1;
    }
    return 0;
}
