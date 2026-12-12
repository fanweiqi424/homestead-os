#include "smbios.h"
static uint32_t le16(const uint8_t *p) { return uint32_t(p[0]) | (uint32_t(p[1]) << 8); }
static uint32_t le32(const uint8_t *p) { return le16(p) | (le16(p+2) << 16); }
static uint32_t known16(const uint8_t *p) { const auto v=le16(p); return v==0xffff || v==0 ? UINT32_MAX : v; }
extern "C" int hs_smbios(const uint8_t *buf, size_t len, hs_dimm *out, size_t cap, size_t *count, uint32_t *ecc_mask) {
    if (!buf || !count || !ecc_mask || (!out && cap)) return -1;
    *count=0; *ecc_mask=0;
    size_t pos=0;
    while (pos<len) {
        if (len-pos<4) return -1;
        const auto *p=buf+pos; const size_t n=p[1];
        if (n<4 || n>len-pos) return -1;
        size_t end=pos+n;
        while (len-end>=2 && (buf[end] || buf[end+1])) ++end;
        if (len-end<2) return -1;
        if (p[0]==16 && n>=7) {
            const uint32_t ecc=p[6]; *ecc_mask |= uint32_t(1) << (ecc>=1 && ecc<=7 ? ecc : 2);
        }
        if (p[0]==17 && n>=0x15) {
            if (*count>=cap) return -2;
            hs_dimm d{UINT32_MAX,p[0x12],UINT32_MAX,UINT32_MAX,known16(p+8),known16(p+10)};
            const uint32_t size=le16(p+0x0c);
            if (size==0x7fff) { if(n>=0x20) d.size_mib=le32(p+0x1c)&0x7fffffff; }
            else if (size!=0xffff) {
                // High bit indicates KiB: preserve unknown for fractional MiB.
                if (!(size&0x8000)) d.size_mib=size;
                else if (((size&0x7fff)%1024)==0) d.size_mib=(size&0x7fff)/1024;
            }
            if(n>=0x17) d.speed=known16(p+0x15);
            if(n>=0x22) d.configured_speed=known16(p+0x20);
            out[(*count)++]=d;
        }
        pos=end+2;
        if (p[0]==127) return 0;
    }
    return -1; // Require end-of-table marker; never report partial tables as complete.
}
