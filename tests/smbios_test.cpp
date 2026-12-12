#include "smbios.h"
#include <cassert>
#include <vector>
#include <cstring>
static void record(std::vector<uint8_t>&v,const std::vector<uint8_t>&r) {v.insert(v.end(),r.begin(),r.end());v.push_back(0);v.push_back(0);}
int main(){
    std::vector<uint8_t> v, a(0x17), b(0x22), e(4);
    a[0]=16;a[1]=a.size();a[6]=6;record(v,a);
    b[0]=17;b[1]=b.size();b[8]=72;b[10]=64;b[0x0c]=0xff;b[0x0d]=0x7f;b[0x1d]=0x80;
    b[0x12]=0x1a;b[0x15]=0x80;b[0x16]=0x0c;b[0x20]=0x55;b[0x21]=0x08;
    record(v,b);e[0]=127;e[1]=4;record(v,e);
    hs_dimm d[2]{};size_t count=0;uint32_t ecc=0;
    assert(hs_smbios(v.data(),v.size(),d,2,&count,&ecc)==0);
    assert(count==1&&ecc==(1u<<6)&&d[0].size_mib==32768&&d[0].type==0x1a);
    assert(d[0].speed==3200&&d[0].configured_speed==2133&&d[0].total_width==72&&d[0].data_width==64);
    for(size_t i=0;i<v.size();++i)assert(hs_smbios(v.data(),i,d,2,&count,&ecc)!=0);
    assert(hs_smbios(v.data(),v.size(),d,0,&count,&ecc)==-2);
    auto malformed=v;malformed[1]=2;assert(hs_smbios(malformed.data(),malformed.size(),d,2,&count,&ecc)==-1);
    malformed=v;malformed[1]=255;assert(hs_smbios(malformed.data(),malformed.size(),d,2,&count,&ecc)==-1);
    a[6]=2;std::vector<uint8_t> mixed;record(mixed,a);a[6]=6;record(mixed,a);record(mixed,e);
    assert(hs_smbios(mixed.data(),mixed.size(),d,2,&count,&ecc)==0&&ecc==((1u<<2)|(1u<<6)));
    b[0x0c]=0xff;b[0x0d]=0xff;std::vector<uint8_t> unknown;record(unknown,b);record(unknown,e);
    assert(hs_smbios(unknown.data(),unknown.size(),d,2,&count,&ecc)==0&&d[0].size_mib==UINT32_MAX);
    // Exercise all possible mutations of the record length on a fixed buffer.
    for(unsigned i=0;i<256;++i){malformed=v;malformed[1]=uint8_t(i);(void)hs_smbios(malformed.data(),malformed.size(),d,2,&count,&ecc);}
}
