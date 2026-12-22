/* Disposable guest only. Same binary64 inputs, compiler flags and timing loop
 * for the reviewed kernel and a plain unit-stride scalar reference. */
#define _POSIX_C_SOURCE 200809L
#include "common.h"
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/prctl.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

enum { iterations = 65536, trials = 8 };
static double x[256], y[256];
static int64_t exact[256];
typedef double (*kernel)(long, double *, long, double *, long);

static double scalar(long n, double *a, long sx, double *b, long sy)
{
    /* The control is specialised to the same contiguous inputs as the adapter. */
    (void)sx;
    (void)sy;
    double sum = 0;
    for (long i = 0; i < n; i++)
        sum += a[i] * b[i];
    return sum;
}

static uint64_t clock_ns(void)
{
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t))
        exit(2);
    return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

static uint64_t batch(kernel function, int n)
{
    /* A volatile pointer forces the same indirect call on every iteration. */
    kernel volatile call = function;
    double expected = (double)exact[n - 1];
    uint64_t start = clock_ns();
    for (int i = 0; i < iterations; i++)
        if (call(n, x, 1, y, 1) != expected)
            exit(3);
    return clock_ns() - start;
}

int main(void)
{
    if (!geteuid() || prctl(PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) != 1 ||
        socket(AF_INET, SOCK_STREAM, 0) != -1 || errno != EPERM)
        return 4;

    int64_t sum = 0;
    printf("DOT_RESULT {\"iterations\":%d,\"answers\":[", iterations);
    for (int i = 0; i < 256; i++) {
        int a = (40503 * i % 65536) - 32768;
        int b = ((193 * i * i + 7919 * i + 65535) % 65536) - 32768;
        x[i] = a;
        y[i] = b;
        exact[i] = sum += (int64_t)a * b;
        double result = homestead_ddot(i + 1, x, 1, y, 1);
        if (result != sum || scalar(i + 1, x, 1, y, 1) != sum)
            return 3;
        printf("%s%lld", i ? "," : "", (long long)result);
    }
    printf("],\"series\":{");
    for (int n = 64; n <= 256; n *= 4) {
        printf("%s\"%d\":[", n == 64 ? "" : ",", n);
        kernel functions[2] = {scalar, homestead_ddot};
        batch(scalar, n);
        batch(homestead_ddot, n);
        for (int i = 0; i < trials; i++) {
            uint64_t elapsed[2];
            int first = i % 2;
            elapsed[first] = batch(functions[first], n);
            elapsed[1 - first] = batch(functions[1 - first], n);
            printf("%s[%llu,%llu]", i ? "," : "", (unsigned long long)elapsed[0],
                   (unsigned long long)elapsed[1]);
        }
        putchar(']');
    }
    puts("}}");
    return 0;
}
