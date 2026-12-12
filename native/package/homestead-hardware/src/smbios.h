#ifndef HOMESTEAD_SMBIOS_H
#define HOMESTEAD_SMBIOS_H
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
// Fixed-width, identifier-free records. UINT32_MAX denotes unknown.
struct hs_dimm { uint32_t size_mib, type, speed, configured_speed, total_width, data_width; };
// Returns 0 on complete parse, -1 malformed, -2 output capacity exceeded.
int hs_smbios(const uint8_t *buf, size_t len, struct hs_dimm *out, size_t cap,
              size_t *count, uint32_t *ecc_mask);
#ifdef __cplusplus
}
#endif
#endif
