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
    /* One to sixteen ordered n,k pairs, then a repeat count for qualification.
     * Keep the original single-pair invocation valid. */
    if (argc < 4 || argc > 34 || (argc & 1))
        return 2;
    const unsigned long count = number(argv[argc - 1], 256);
    if (!count || (argc != 4 && count != 1))
        return 2;
    mpz_t result;
    mpz_init(result);
    int rc = 0;
    for (int at = 1; at < argc - 1; at += 2) {
        const unsigned long n = number(argv[at], 4096);
        const unsigned long k = number(argv[at + 1], n);
        for (unsigned long i = 0; i < count; ++i)
            mpz_bin_uiui(result, n, k);
        char *decimal = mpz_get_str(NULL, 10, result);
        rc = puts(decimal);
        free(decimal);
        if (rc == EOF)
            break;
    }
    mpz_clear(result);
    return rc == EOF;
}
