/* Homestead's bounded decimal adapter to the upstream mini-gmp API.
 * The Forge worker supplies canonical unsigned integers. No shell or files. */
#include "mini-gmp.h"
#include <stdio.h>
#include <stdlib.h>

static unsigned long number(const char *s, unsigned long limit)
{
    unsigned long v = 0;
    if (!*s || (*s == '0' && s[1]))
        exit(2);
    for (; *s; ++s) {
        if (*s < '0' || *s > '9')
            exit(2);
        v = v * 10 + (unsigned long)(*s - '0');
        if (v > limit)
            exit(2);
    }
    return v;
}

int main(int argc, char **argv)
{
    if (argc != 4)
        return 2;
    const unsigned long n = number(argv[1], 4096);
    const unsigned long k = number(argv[2], n);
    const unsigned long count = number(argv[3], 256);
    if (!count)
        return 2;
    mpz_t result;
    mpz_init(result);
    for (unsigned long i = 0; i < count; ++i)
        mpz_bin_uiui(result, n, k);
    char *decimal = mpz_get_str(NULL, 10, result);
    int rc = puts(decimal);
    free(decimal);
    mpz_clear(result);
    return rc == EOF;
}
