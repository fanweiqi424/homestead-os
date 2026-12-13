/* One loopback TLS exchange in the offline QEMU suite. No key is serialized. */
#include <arpa/inet.h>
#include <fcntl.h>
#include <openssl/pem.h>
#include <openssl/ssl.h>
#include <openssl/x509v3.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>

static int certificate(SSL_CTX *ctx) {
    EVP_PKEY *key = EVP_PKEY_Q_keygen(NULL, NULL, "ED25519");
    X509 *cert = X509_new();
    if (!key || !cert || !X509_set_version(cert, 2) ||
        !ASN1_INTEGER_set(X509_get_serialNumber(cert), 1) ||
        !X509_gmtime_adj(X509_getm_notBefore(cert), -300) ||
        !X509_gmtime_adj(X509_getm_notAfter(cert), 3600) ||
        !X509_set_pubkey(cert, key)) return 0;
    X509_NAME *name = X509_get_subject_name(cert);
    if (!name || !X509_NAME_add_entry_by_txt(name, "CN", MBSTRING_ASC,
            (const unsigned char *)"Homestead local test", -1, -1, 0) ||
        !X509_set_issuer_name(cert, name)) return 0;
    X509_EXTENSION *san = X509V3_EXT_conf_nid(NULL, NULL, NID_subject_alt_name, "IP:127.0.0.1");
    if (!san || !X509_add_ext(cert, san, -1) || !X509_sign(cert, key, NULL) ||
        !SSL_CTX_use_certificate(ctx, cert) || !SSL_CTX_use_PrivateKey(ctx, key)) return 0;
    X509_EXTENSION_free(san);
    EVP_PKEY_free(key);
    FILE *file = fopen("/etc/homestead/provider.crt", "wx");
    if (!file || !PEM_write_X509(file, cert) || fclose(file)) return 0;
    X509_free(cert);
    return 1;
}

static int exchange(SSL *tls) {
    const char *body = "{\"model\":\"test-api\",\"choices\":[{\"finish_reason\":\"stop\","
        "\"message\":{\"role\":\"assistant\",\"content\":\"{\\\"tool\\\":\\\"finish\\\","
        "\\\"answer\\\":\\\"offline-api-ok\\\"}\"}}]}";
    char header[128] = {0}, request[16384] = {0}, response[1024];
    FILE *f = fopen("/etc/homestead/provider.token", "r");
    if (!f || !fgets(header, sizeof(header), f) || fclose(f)) return 0;
    size_t used = 0;
    while (used < sizeof(request) - 1) {
        int n = SSL_read(tls, request + used, sizeof(request) - used - 1);
        if (n <= 0) return 0;
        used += (size_t)n;
        char *boundary = strstr(request, "\r\n\r\n");
        if (!boundary) continue;
        char *length = strcasestr(request, "\r\nContent-Length: ");
        unsigned int size = 0;
        if (!length || length >= boundary || sscanf(length, "\r\nContent-Length: %u", &size) != 1 ||
            size > 8192) return 0;
        if (used < (size_t)(boundary - request) + 4 + size) continue;
        const char *auth = strstr(request, header);
        if (strncmp(request, "POST /v1/chat/completions HTTP/1.1\r\n", strlen("POST /v1/chat/completions HTTP/1.1\r\n")) ||
            !auth || auth >= boundary || strstr(boundary, header + strlen("Authorization: Bearer ")) ||
            !strstr(boundary, "test-api") || !strstr(boundary, "fixture-question")) return 0;
        int bytes = snprintf(response, sizeof(response),
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %zu\r\nConnection: close\r\n\r\n%s",
            strlen(body), body);
        return bytes > 0 && (size_t)bytes < sizeof(response) && SSL_write(tls, response, bytes) == bytes;
    }
    return 0;
}

int main(void) {
    char cmdline[4096] = {0};
    FILE *boot = fopen("/proc/cmdline", "r");
    if (!boot || !fgets(cmdline, sizeof(cmdline), boot) || fclose(boot) ||
        !strstr(cmdline, "homestead.test=1") || !strstr(cmdline, "homestead.suite=pilot") ||
        !strstr(cmdline, "homestead.profile=offline-vm")) return 1;
    alarm(40);
    umask(0077);
    SSL_CTX *ctx = SSL_CTX_new(TLS_server_method());
    int fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    struct sockaddr_in addr = {.sin_family = AF_INET, .sin_port = htons(443),
                               .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
    if (!ctx || fd < 0 || bind(fd, (struct sockaddr *)&addr, sizeof(addr)) ||
        listen(fd, 1) || !certificate(ctx)) return 2;
    puts("ready");
    fflush(stdout);
    int conn = accept(fd, NULL, NULL);
    close(fd);
    SSL *tls = SSL_new(ctx);
    if (conn < 0 || !tls || !SSL_set_fd(tls, conn) || SSL_accept(tls) != 1) return 3;
    int result = exchange(tls);
    SSL_shutdown(tls);
    SSL_free(tls);
    SSL_CTX_free(ctx);
    close(conn);
    return result ? 0 : 4;
}
