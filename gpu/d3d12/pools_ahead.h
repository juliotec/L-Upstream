// (longshot) The game's memory pools opened in place ahead of the replay (d3d_memory.cpp, docs/d3d12.md section 5): what the
// thread that opens them and the replay tell each other. A loading area makes hundreds of small pools, each opened in 0.2 to 3 ms,
// and the replay opened them all before its next draw: frames of up to 500 ms. The thread opens each as the game makes it, and the
// replay takes it. No pool is opened by both: the replay waits for the one the thread is opening, and the thread leaves the one the
// replay is. T: an opened pool, with its end in hi. Nothing here knows Direct3D (gpu/d3d12/tests/test_d3d12_pools_ahead.py runs it)
#pragma once

#include <condition_variable>
#include <cstdint>
#include <map>
#include <memory>
#include <mutex>
#include <utility>
#include <vector>

namespace d3d::pools_ahead {

template <class T>
class Ahead {
public:
    /// (the thread) The pool at lo is the thread's to open: false while the replay opens it, or when it was begun already.
    /// finish follows, always
    bool begin(uint64_t lo) {
        std::lock_guard lk(mu_);
        if (taking_ == lo + 1) return false;
        return pools_.try_emplace(lo).second;
    }
    /// (the thread) What begin(lo) came to: the pool opened, or null (it did not open, or the replay had it)
    void finish(uint64_t lo, std::unique_ptr<T> o) {
        {
            std::lock_guard lk(mu_);
            if (o) pools_[lo] = {std::move(o), true};
            else pools_.erase(lo);
        }
        cv_.notify_all();
    }
    /// (the replay) The pool at lo, reaching hi at least, when the thread opened it (waited for while it does), else null: the
    /// replay opens it then. taken follows, always, once the pool is where the thread looks before it opens one. *small: one
    /// opened there that ends before hi (the game made the pool again, larger), for the caller to release
    std::unique_ptr<T> take(uint64_t lo, uint64_t hi, std::unique_ptr<T>* small) {
        std::unique_lock lk(mu_);
        taking_ = lo + 1;
        auto it = pools_.find(lo);
        while (it != pools_.end() && !it->second.ready) {
            cv_.wait(lk);
            it = pools_.find(lo);
        }
        if (it == pools_.end()) return nullptr;
        std::unique_ptr<T> o = std::move(it->second.o);
        pools_.erase(it);
        if (o->hi >= hi) return o;
        *small = std::move(o);
        return nullptr;
    }
    void taken() {
        std::lock_guard lk(mu_);
        taking_ = 0;
    }
    /// (the thread) Those opened that wanted(lo, hi) says no to, for the caller to release: the game freed them before the replay
    /// took them
    template <class Wanted>
    void drop(std::vector<std::unique_ptr<T>>* out, Wanted&& wanted) {
        std::lock_guard lk(mu_);
        for (auto it = pools_.begin(); it != pools_.end();) {
            if (!it->second.ready || wanted(it->first, it->second.o->hi)) {
                ++it;
                continue;
            }
            out->push_back(std::move(it->second.o));
            it = pools_.erase(it);
        }
    }

private:
    struct Entry {
        std::unique_ptr<T> o;
        bool ready = false;   // (false: the thread opens it now)
    };
    std::mutex mu_;
    std::condition_variable cv_;
    std::map<uint64_t, Entry> pools_;   // by the pool's start
    uint64_t taking_ = 0;               // the start of the pool the replay takes or opens, plus 1 (0: none)
};

}  // namespace d3d::pools_ahead
