// Fit the indexed chain surface to the launcher of this draw.
#pragma once
#include "grapple_chain.h"
#include <memory>
#include <vector>
#include <cstdint>
#include <cstdlib>
#include <cstring>

namespace launcher_fit {
using namespace grapple_chain;

inline Vec add(Vec a, Vec b) {return {a[0]+b[0], a[1]+b[1], a[2]+b[2]};}
inline bool finite3(Vec a) {return std::isfinite(a[0]) && std::isfinite(a[1]) && std::isfinite(a[2]);}

// The depth prepass often has no colour attachment. Skipping the fit there
// puts depth at the old endpoint even when colour uses the new one.
// Target setup removes trailing empty colour slots before this call.
template<class Target>
inline bool accepts_pass(const Target& at) {
    if (!at.depth) return false;
    if (at.n==0) return !at.private_depth && !at.depth_level && !at.depth_layer;
    return at.n>0 && at.color[0] && !at.color_level[0] && !at.color_layer[0];
}

struct Skin {
    float z;
    unsigned char joint[4], weight[4];
};
struct Anchor {
    Vec head{}, axis{};
    float span=0;
    unsigned copies=0;
};
constexpr float kGuard=2.f;

// Along the firing line the final skin is a sum of clipped joint translations.
// Locate its outermost point after skinning. The nose of the last ring can
// project past its joint and the amount depends on which links have folded.
inline float edge(const std::vector<Skin>& mesh, float start, float limit) {
    float pull[kJoints+1]{};
    for (unsigned j=0;j<=kJoints;j++) {
        const float rest=j?(kJoints+1-j)*kStep:0;
        pull[j]=std::min(start,limit-rest);
    }
    float result=-1e9f;
    for (const auto& v:mesh) {
        float z=0;
        for (unsigned j=0;j<4;j++) if (v.weight[j])
            z+=(pull[v.joint[j]]-v.z)*float(v.weight[j]);
        result=std::max(result,z);
    }
    return result/255.f;
}

// The original chain stays in charge until its full length would no longer
// reach the launcher. Signed projections use the same head and axis as section().
inline bool fit(const Pose& p, const Run& run, Vec origin, const std::vector<Vec>& barrel,
                const std::vector<Skin>& mesh, Anchor& a) {
    if (barrel.empty()||mesh.empty()) return false;
    const Vec head=run.copies?run.head:joint(p[kJoints],kStep);
    Vec axis=run.copies?run.axis:times(column(p[kJoints],2),-1.f);
    if (!finite3(head)||!finite3(origin)||!(std::abs(dot(axis,axis)-1.f)<.002f)) return false;
    axis=times(axis,1/std::sqrt(dot(axis,axis)));
    float distance=1e9f;
    for (auto v:barrel) {
        const Vec delta=difference(difference(v,origin),head);
        const float along=dot(delta,axis);
        if (!finite3(delta)||!close(delta,times(axis,along),1.f)) return false;
        distance=std::min(distance,along+kStep);
    }
    // The experimental shot can cross eight complete link runs. Keep one
    // span of headroom and the existing per-pose guard at the launcher.
    if (!(distance>0 && distance<9*kLength && std::abs(distance-(kLength+run.extra))<kGuard)) return false;
    if (!run.copies && distance<=kLength) return false;
    // Keep the tip, orientation and link spacing. One small overlap into
    // the launcher avoids a daylight seam at a rounded lip.
    const float target=distance+kOverlap/8;
    const unsigned copies=1u+unsigned(std::ceil(std::max(0.f,target-kLength)/kAdvance));
    const float start=(copies-1)*kAdvance;
    float lo=start-kStep, hi=start+kLength;
    for (unsigned i=0;i<14;i++) {
        const float mid=(lo+hi)*.5f;
        if (edge(mesh,start,mid)<target) lo=mid;
        else hi=mid;
    }
    const float extent=edge(mesh,start,hi);
    if (!(std::abs(extent-target)<.01f)) return false;
    a={head,axis,hi,copies};
    return true;
}

inline unsigned reserve(const Run& r) {
    return 1u+unsigned(std::ceil((std::max(0.f,r.extra)+kGuard+kOverlap)/kAdvance));
}
inline void make(const Pose& original,const Run& run,const Anchor& a,unsigned i,Pose& out) {
    if (!a.copies && !run.copies && !i) {out=original;return;}
    const unsigned n=a.copies?a.copies:run.copies;
    if (i>=n) {
        // Reserved for a late launcher draw but not needed. No triangles.
        out={};
        const Vec at=column(original[1],3);
        for (auto& m:out) for (unsigned j=0;j<3;j++) m[4*j+3]=at[j];
        return;
    }
    if (!a.copies) {section(original,run,i,out);return;}
    const float stop=(i+1==n)?a.span:kLength+(n-1)*kAdvance;
    Run fixed{a.head,a.axis,stop-kLength,n,run.folded};
    if (!run.copies) {
        // The native chain may still have a few folded joints as it reaches the
        // handoff. They can face backwards. Start the new straight run with the
        // nearest forward-facing roll rather than rotating an antiparallel pair.
        Pose open=original;
        for (unsigned j=kJoints-1;j>0;--j) {
            const Vec z=column(open[j],2);
            if (!(dot(z,a.axis)<-.5f)) open[j]=open[j+1];
        }
        section(open,fixed,i,out);
    } else {
        section(original,fixed,i,out);
    }
}
// A completed fit can serve another pass in either order. The picture alone
// owns its pending draws. Clearing the pass list at the recording boundary
// expires their subscriptions before another fit can touch the mapped stream.
struct Pending;
struct FrameFit {
    uint64_t frame=0, indices=0, positions=0, skin=0;
    Vec origin{};
    Pose input{};
    Anchor solved{};
    std::vector<std::weak_ptr<Pending>> waiting;
    void advance(uint64_t f) {
        if(f!=frame) { frame=f; solved={}; waiting.clear(); }
    }
    void resolve();
};
struct FitIdentity {
    FrameFit* slot=nullptr;
    uint64_t frame=0, indices=0, positions=0, skin=0;
    bool get(const Pose& p,Vec at,Anchor& out) const {
        if(!slot||frame!=slot->frame||!slot->solved.copies||
           slot->indices!=indices||slot->positions!=positions||slot->skin!=skin||
           std::memcmp(at.data(),slot->origin.data(),sizeof(at))||
           std::memcmp(p.data(),slot->input.data(),sizeof(p))) return false;
        out=slot->solved;
        return true;
    }
    void put(const Pose& p,Vec at,const Anchor& a) const {
        if(!slot||frame!=slot->frame||!a.copies) return;
        slot->indices=indices;
        slot->positions=positions;
        slot->skin=skin;
        slot->origin=at;
        slot->input=p;
        slot->solved=a;
        slot->resolve();
    }
};

struct Pending {
    Vec origin;
    std::vector<Skin> links;
    Pose submitted;
    Run run;
    uint8_t* dst;
    uint64_t stride;
    unsigned capacity;
    FitIdentity identity{};

    void apply(const Anchor& a) const {
        if (!a.copies || a.copies>capacity) return;
        for (unsigned i=0;i<capacity;i++) {
            Pose out;
            make(submitted,run,a,i,out);
            std::memcpy(dst+i*stride,out.data(),sizeof(out));
        }
    }
    void complete(const std::vector<Vec>& barrel) {
        Anchor a{};
        if (!fit(submitted,run,origin,barrel,links,a)||a.copies>capacity) return;
        apply(a);
        dst=nullptr;   // already filled by this pass
        identity.put(submitted,origin,a);
    }
};

inline void FrameFit::resolve() {
    std::erase_if(waiting, [](const auto& entry) {
        auto q=entry.lock();
        if (!q || !q->dst) return true;
        Anchor a{};
        if (!q->identity.get(q->submitted,q->origin,a)) return false;
        q->apply(a);
        return true;
    });
}

// A late body may only finish the dedicated stream slices of this recording.
// Nothing here is shared between render threads, and no player data is retained.
struct Picture {
    std::vector<Vec> body;
    unsigned mask=0;
    std::vector<std::shared_ptr<Pending>> waiting;
    bool complete() const {return mask==15;}
    void part(unsigned i,const std::vector<Vec>& vertices) {
        if(i>3||vertices.empty()||(mask&(1u<<i))) return;
        body.insert(body.end(),vertices.begin(),vertices.end());
        mask|=1u<<i;
        if(!complete()) return;
        for(auto& q:waiting) q->complete(body);
        waiting.clear();
    }
};
struct Binding {
    Picture* target=nullptr;
    Vec origin{};
    std::vector<Skin> links;
    FitIdentity identity{};
    bool near_span(const Pose& p) const {
        if(!target) return false;
        Vec d=difference(joint(p[1],kLength),joint(p[kJoints],kStep));
        return dot(d,d)>(kLength-kGuard-kStep)*(kLength-kGuard-kStep);
    }
    void queue(const Pose& p,const Run& run,uint8_t* dst,uint64_t stride,unsigned n) const {
        if(!target||target->complete()||target->waiting.size()>=4) return;
        auto q=std::make_shared<Pending>(Pending{origin,links,p,run,dst,stride,n,identity});
        target->waiting.push_back(q);
        if (auto* f=identity.slot; f && f->frame==identity.frame) {
            std::erase_if(f->waiting, [](const auto& entry) { return entry.expired(); });
            f->waiting.push_back(q);
        }
    }
};
} // namespace launcher_fit
