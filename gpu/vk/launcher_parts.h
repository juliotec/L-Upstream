#pragma once
#include "launcher_fit.h"

// Match the indexed draw against the locally resolved launcher and chain.
// Inactive rules never inspect vertices. Never select by draw order alone.
namespace launcher_fit {
struct Key {
    uint64_t count,fmt,ih,vh,role,part,lod,pos,bone,weight,stride,links;
};
inline std::vector<Key> keys(const uint64_t* rows) {
    std::vector<Key> out;
    for (unsigned i = 0; i < 64; ++i) {
        const auto* v = rows + i * 12;
        if (!v[0]) break;
        Key k{v[0],v[1],v[2],v[3],v[4],v[5],v[6],v[7],v[8],v[9],v[10],v[11]};
        if(k.count<12||k.count>200000||k.fmt>2||k.role<1||k.role>3||k.part>15||
           k.stride>256||!k.links||k.links>4||k.bone>256||k.weight>256||k.pos>256||
           k.pos+6>k.stride||k.bone+k.links>k.stride||(k.links>1&&k.weight+k.links>k.stride)) return {};
        out.push_back(k);
    }
    return out;
}
static constexpr uint64_t basis=14695981039346656037ULL;
inline uint64_t fnv(const unsigned char* p,size_t n,uint64_t h=basis){
    while(n--) h=(h^*p++)*1099511628211ULL;
    return h;
}
inline Vec place(const Matrix &m, Vec v) {
    Vec out=column(m,3);
    for (unsigned j=0;j<3;j++) out=add(out,times(column(m,j),v[j]));
    return out;
}
inline float half_component(const unsigned char* p) {
    unsigned h=p[0]+256u*p[1], ex=(h>>10)&31, q=h&1023;
    float f=ex==31 ? NAN : std::ldexp(float(ex?1024+q:q),ex?int(ex)-25:-24);
    return h&32768?-f:f;
}
inline bool skin(Vec local, Vec origin,const Matrix* m,unsigned n,
                 const unsigned char* joint_id,const unsigned char* weight,unsigned count, Vec& world) {
    if(!count||count>4) return false;
    unsigned sum=0;
    Vec a{};
    for(unsigned i=0;i<count;i++) {
        unsigned w=count==1?255:weight[i];
        if(!w) continue;
        if(joint_id[i]>=n) return false;
        a=add(a,times(place(m[joint_id[i]],local),float(w)/255.f));
        sum+=w;
    }
    world=add(a,origin);
    return sum>=252 && sum<=258 && finite3(world);
}

} // namespace launcher_fit
