// (longshot) The Direct3D 12 back end's workers: threads that make what a draw needs while the replay goes on, the back half
// of a translation (each stage's SPIR-V, then Mesa's DXIL) and pipelines (docs/d3d12.md section 3.6). At a first visit to an
// area these held the game's thread for 80 to 120 s, one at a time: Mesa's DXIL was 93% of a translation's time and needs
// nothing of the game's state, and a pipeline only its program's DXIL.
//
// A job runs once: on a worker, oldest first (an urgent one ahead of the rest), or on the thread that waits for it while no
// worker has started it (taken out of the queue, as the Vulkan back end's jobs_wait does, gpu/vk/vk_jobs.cpp), so a wait never
// waits behind the jobs queued before it. One a worker has started is waited for. job_wait_for waits a while and never runs one
// here (the Vulkan back end's jobs_wait_for): what a dispatch that may be left out does. job_hurry moves a job no worker has
// started ahead of the rest, as an urgent one: a dispatch's pipeline started early, behind the translations queued.
//
// The idle lane (job_push_idle): work nothing waits for, which a worker takes only when no job is queued, kIdleMost of them at
// a time, at the lowest priority: the graphics pipelines made again from their shaders after the pipeline store's blob made
// them (docs/d3d12.md section 3.7), some of which the driver compiles for seconds.
//
// The quiet lane (jobs_quiet_here): the jobs of a thread that asked for it, the preparation's beside a game being played. A
// worker takes one only when no job is queued and the idle lane has none to start, quiet_most of them at a time, at the lowest
// priority. Among play's jobs they held every worker for a whole benchmark (compute pipelines of seconds each, 32 waiting):
// no pipeline of the store's was made again meanwhile, and play's own jobs waited behind them.
#include "d3d_internal.h"

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <deque>
#include <thread>

namespace d3d {

struct Job {
    std::function<void()> run;
    std::atomic<int> state{0};   // 0 queued, 1 running, 2 done (release: what it made is there)
};

namespace {

std::mutex jobs_mu;
std::condition_variable queued_cv;   // (jobs_mu) a job queued
std::condition_variable done_cv;     // (jobs_mu) a job done
std::deque<JobRef> queue;            // (jobs_mu) the jobs no thread has started, oldest first
int left = 0;                        // (jobs_mu) pushed to a worker's queue or lane and not done yet, what runs included
int workers = -1;                    // (jobs_mu) started at the first push
std::deque<std::function<void()>> idle;   // (jobs_mu) the idle lane's work not started, oldest first
int idle_running = 0;                     // (jobs_mu)
constexpr int kIdleMost = 2;              // (the idle lane's work running at once: the other workers stay free for jobs)
std::deque<JobRef> quiet;                 // (jobs_mu) the quiet lane's jobs no thread has started, oldest first
int quiet_running = 0;                    // (jobs_mu)
constexpr int kQuietMost = 2;
thread_local bool quiet_here = false;     // (this thread's jobs go to the quiet lane)
int quiet_most() { return workers > kQuietMost ? kQuietMost : 1; }   // (jobs_mu held) a worker left for play, where there are two

void run_here(Job& j) {
    j.run();
    j.run = nullptr;   // (what it holds let go here, not when the last reference goes)
    {
        std::lock_guard<std::mutex> g(jobs_mu);
        j.state.store(2, std::memory_order_release);
        left--;
    }
    done_cv.notify_all();
}

void worker() {
    thread_named(L"worker");
    // (below the game's threads: a wait for a job a worker runs is the rare case, the game's frames are not)
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    for (;;) {
        JobRef j;
        std::function<void()> low;
        bool hushed = false;   // (j is the quiet lane's)
        {
            std::unique_lock<std::mutex> lk(jobs_mu);
            const auto idle_due = [] { return !idle.empty() && idle_running < kIdleMost; };
            queued_cv.wait(lk, [&] {
                return !queue.empty() || idle_due() || (idle.empty() && !quiet.empty() && idle_running + quiet_running < quiet_most());
            });
            if (!queue.empty()) {
                j = std::move(queue.front());
                queue.pop_front();
                j->state.store(1, std::memory_order_relaxed);
            } else if (idle_due()) {
                low = std::move(idle.front());
                idle.pop_front();
                idle_running++;
            } else {
                j = std::move(quiet.front());
                quiet.pop_front();
                j->state.store(1, std::memory_order_relaxed);
                quiet_running++, hushed = true;
            }
        }
        if (j && !hushed) {
            run_here(*j);
            continue;
        }
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
        if (hushed) run_here(*j);
        else low();
        low = nullptr;
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        {
            std::lock_guard<std::mutex> g(jobs_mu);
            if (hushed) quiet_running--;   // (run_here counted it done)
            else idle_running--, left--;
        }
        queued_cv.notify_all();   // (the next of the idle lane's or the quiet one's, when no job is queued)
    }
}

/// RX_D3D12_WORKERS, else half the CPU's threads, 8 at most (the game's own threads take the rest)
int workers_wanted() {
    const int set = env_int("RX_D3D12_WORKERS", -1);
    if (set >= 0) return std::min(set, 64);
    return (int)std::clamp(std::thread::hardware_concurrency() / 2, 1u, 8u);
}

/// (jobs_mu held) The workers, started at the first push
void workers_start() {
    if (workers >= 0) return;
    workers = workers_wanted();
    for (int i = 0; i < workers; i++) std::thread(worker).detach();
    logf("d3d12: %d workers make programs' DXIL and pipelines while the replay goes on (RX_D3D12_WORKERS)", workers);
}

}  // namespace

JobRef job_push(std::function<void()> run, bool urgent) {
    auto j = std::make_shared<Job>();
    j->run = std::move(run);
    {
        std::lock_guard<std::mutex> g(jobs_mu);
        workers_start();
        left++;
        if (workers > 0) {
            if (quiet_here) quiet.push_back(j);
            else if (urgent) queue.push_front(j);   // (the next free worker's, ahead of the jobs queued before it)
            else queue.push_back(j);
            queued_cv.notify_one();
            return j;
        }
        j->state.store(1, std::memory_order_relaxed);
    }
    run_here(*j);   // (no workers: made here, now, as before them)
    return j;
}

void job_push_idle(std::function<void()> run) {
    {
        std::lock_guard<std::mutex> g(jobs_mu);
        workers_start();
        if (workers > 0) {
            idle.push_back(std::move(run));
            left++;
            queued_cv.notify_one();
            return;
        }
    }
    run();   // (no workers: here, now)
}

void jobs_quiet_here() { quiet_here = true; }

bool job_done(const JobRef& j) {
    return !j || j->state.load(std::memory_order_acquire) == 2;
}

static thread_local int ran_in_wait = 0;   // (job_wait running the job it waits for on this thread)

void job_wait(const JobRef& j) {
    if (job_done(j)) return;
    std::unique_lock<std::mutex> lk(jobs_mu);
    if (j->state.load(std::memory_order_relaxed) == 0) {   // (no worker has it: taken out of the queue and run here)
        const auto at = std::find(queue.begin(), queue.end(), j);
        if (at != queue.end()) queue.erase(at);
        else if (const auto q = std::find(quiet.begin(), quiet.end(), j); q != quiet.end()) quiet.erase(q);
        j->state.store(1, std::memory_order_relaxed);
        lk.unlock();
        ran_in_wait++;
        run_here(*j);
        ran_in_wait--;
        return;
    }
    done_cv.wait(lk, [&] { return j->state.load(std::memory_order_relaxed) == 2; });
}

bool job_run_in_wait() { return ran_in_wait > 0; }

bool job_wait_for(const JobRef& j, int ms) {
    if (job_done(j)) return true;
    std::unique_lock<std::mutex> lk(jobs_mu);
    return done_cv.wait_for(lk, std::chrono::milliseconds(ms), [&] { return j->state.load(std::memory_order_relaxed) == 2; });
}

void job_hurry(const JobRef& j) {
    if (job_done(j)) return;
    std::lock_guard<std::mutex> g(jobs_mu);
    if (j->state.load(std::memory_order_relaxed) != 0) return;   // (a worker or a wait has it)
    const auto at = std::find(queue.begin(), queue.end(), j);
    if (at == queue.end() || at == queue.begin()) return;
    queue.erase(at);
    queue.push_front(j);   // (the next free worker's, as an urgent push)
}

int jobs_pending() {
    std::lock_guard<std::mutex> g(jobs_mu);
    return left;
}

int job_workers() {
    std::lock_guard<std::mutex> g(jobs_mu);
    return workers;
}

}  // namespace d3d
