/* nn::socket with no network: the layer starts, and every socket is refused, with the error the console gives when it is offline.
   (Answered 0, as by a stub, the first socket looked like it had opened and every read of it like the other side had hung up;
   left to the SDK's own code, the start asked a system service that is not here, and a game stopped on its failure.) An event
   descriptor (EventFd) needs no network and works: a game's network threads wake each other with one. Poll: nn_applet.c. The
   other online services: nn_offline.c. A line of its own for each: the build looks for HLE( at the start of a line. */
#include "hos.h"
#include "event_fds.h"
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#define NN_ENETDOWN 100   /* nn::socket::Errno */
#define NN_EAI_FAIL 4     /* nn::socket::AddrInfoErrno */

static volatile LONG started;
HLE(_ZN2nn6socket8internal10InitializeEi) { InterlockedExchange(&started, 1); RET(0); }
HLE(_ZN2nn6socket10InitializeERKNS0_6ConfigE) { InterlockedExchange(&started, 1); RET(0); }
HLE(_ZN2nn6socket13IsInitializedEv) { RET(started != 0); }
HLE(_ZN2nn6socket8FinalizeEv) { InterlockedExchange(&started, 0); RET(0); }
HLE(_ZN2nn6socket12SetAllocatorEPNS_14MemoryResourceE) { (void)c; }
HLE(_ZN2nn6socket6SocketENS0_6FamilyENS0_4TypeENS0_8ProtocolE) { RET(-1); }
HLE(_ZN2nn6socket6SocketEiii) { RET(-1); }
HLE(_ZN2nn6socket7ConnectEiPKNS0_8SockAddrEj) { RET(-1); }
HLE(_ZN2nn6socket7ConnectEiPK8sockaddrj) { RET(-1); }
HLE(_ZN2nn6socket4BindEiPKNS0_8SockAddrEj) { RET(-1); }
HLE(_ZN2nn6socket4BindEiPK8sockaddrj) { RET(-1); }
HLE(_ZN2nn6socket6ListenEii) { RET(-1); }
HLE(_ZN2nn6socket6AcceptEiPNS0_8SockAddrEPj) { RET(-1); }
HLE(_ZN2nn6socket6AcceptEiP8sockaddrPj) { RET(-1); }
HLE(_ZN2nn6socket4RecvEiPvmNS0_7MsgFlagE) { RET(-1); }
HLE(_ZN2nn6socket4RecvEiPvmi) { RET(-1); }
HLE(_ZN2nn6socket8RecvFromEiPvmNS0_7MsgFlagEPNS0_8SockAddrEPj) { RET(-1); }
HLE(_ZN2nn6socket8RecvFromEiPvmiP8sockaddrPj) { RET(-1); }
HLE(_ZN2nn6socket4SendEiPKvmNS0_7MsgFlagE) { RET(-1); }
HLE(_ZN2nn6socket4SendEiPKvmi) { RET(-1); }
HLE(_ZN2nn6socket6SendToEiPKvmNS0_7MsgFlagEPKNS0_8SockAddrEj) { RET(-1); }
HLE(_ZN2nn6socket6SendToEiPKvmiPK8sockaddrj) { RET(-1); }
HLE(_ZN2nn6socket4ReadEiPvm) { RET(-1); }
HLE(_ZN2nn6socket5WriteEiPKvm) { RET(-1); }
HLE(_ZN2nn6socket6SelectEiPNS0_5FdSetES2_S2_PNS0_7TimeValE) { RET(-1); }
HLE(_ZN2nn6socket10SetSockOptEiNS0_5LevelENS0_6OptionEPKvj) { RET(-1); }
HLE(_ZN2nn6socket10SetSockOptEiiiPKvj) { RET(-1); }
HLE(_ZN2nn6socket10GetSockOptEiiiPvPj) { RET(-1); }
HLE(_ZN2nn6socket11GetPeerNameEiPNS0_8SockAddrEPj) { RET(-1); }
HLE(_ZN2nn6socket11GetPeerNameEiP8sockaddrPj) { RET(-1); }
HLE(_ZN2nn6socket11GetSockNameEiPNS0_8SockAddrEPj) { RET(-1); }
HLE(_ZN2nn6socket11GetSockNameEiP8sockaddrPj) { RET(-1); }
HLE(_ZN2nn6socket8ShutdownEiNS0_14ShutdownMethodE) { RET(-1); }
HLE(_ZN2nn6socket8ShutdownEii) { RET(-1); }

/* ---- event descriptors ---- */
static SRWLOCK event_lock = SRWLOCK_INIT;
static CONDITION_VARIABLE event_added = CONDITION_VARIABLE_INIT;
static EventFd event_fds[EVENT_FDS];

HLE(_ZN2nn6socket7EventFdEmNS0_12EventFdFlagsE) {
    AcquireSRWLockExclusive(&event_lock);
    const int fd = event_fd_open(event_fds, ARG(0), (int)ARG(1));
    ReleaseSRWLockExclusive(&event_lock);
    RET(fd);
}
HLE(_ZN2nn6socket12EventFdWriteEim) {
    AcquireSRWLockExclusive(&event_lock);
    EventFd *e = event_fd_of(event_fds, (int)ARG(0));
    const int added = e && event_fd_add(e, ARG(1));
    ReleaseSRWLockExclusive(&event_lock);
    if (added) WakeAllConditionVariable(&event_added);
    RET(added ? 0 : -1);
}
/* EventFdRead(int, u64 *). It never waits. With nothing in it, it reads 0: the console's -1 comes with an errno (try again), which
   is kept by the game's own C library, out of the host's reach */
HLE(_ZN2nn6socket11EventFdReadEiPm) {
    AcquireSRWLockExclusive(&event_lock);
    EventFd *e = event_fd_of(event_fds, (int)ARG(0));
    const uint64_t taken = e ? event_fd_take(e) : 0;
    ReleaseSRWLockExclusive(&event_lock);
    if (e && ARG(1)) G64(ARG(1)) = taken;
    RET(e ? 0 : -1);
}
HLE(_ZN2nn6socket5CloseEi) {
    AcquireSRWLockExclusive(&event_lock);
    EventFd *e = event_fd_of(event_fds, (int)ARG(0));
    if (e) e->open = 0;
    ReleaseSRWLockExclusive(&event_lock);
    RET(0);
}
/* Fcntl(int, command, ...): an event descriptor's flags stay as they are */
static void socket_fcntl(Ctx *c) {
    AcquireSRWLockShared(&event_lock);
    const int there = event_fd_of(event_fds, (int)ARG(0)) != NULL;
    ReleaseSRWLockShared(&event_lock);
    RET(there ? 0 : -1);
}
HLE(_ZN2nn6socket5FcntlEiNS0_12FcntlCommandEz) { socket_fcntl(c); }
HLE(_ZN2nn6socket5FcntlEiiz) { socket_fcntl(c); }

/* The `n` descriptors at `fds` {int fd; u16 events, revents} polled, for at most `wait_ms`: how many are ready */
int hos_event_fds_poll(uint64_t fds, uint64_t n, int wait_ms) {
    const int64_t until = hos_now_ns() + (int64_t)wait_ms * 1000000;
    int ready = 0;
    AcquireSRWLockExclusive(&event_lock);
    for (;;) {
        for (uint64_t i = 0; i < n; i++) {
            const uint64_t at = fds + 8 * i;
            const uint16_t found = event_fd_ready(event_fds, (int)G32(at), *(uint16_t *)GP(at + 4));
            *(uint16_t *)GP(at + 6) = found;
            ready += found != 0;
        }
        const int64_t left = until - hos_now_ns();
        if (ready || left <= 0) break;
        SleepConditionVariableSRW(&event_added, &event_lock, (DWORD)((left + 999999) / 1000000), 0);
    }
    ReleaseSRWLockExclusive(&event_lock);
    return ready;
}

HLE(_ZN2nn6socket12GetLastErrorEv) { RET(NN_ENETDOWN); }
HLE(_ZN2nn6socket12GetLastErrnoEv) { RET(NN_ENETDOWN); }

/* GetAddrInfo(name, service, hints, addrinfo **): no name is found; GetHostEntByName: NULL */
HLE(_ZN2nn6socket11GetAddrInfoEPKcS2_PK8addrinfoPPS3_) {
    if (ARG(3)) G64(ARG(3)) = 0;
    RET(NN_EAI_FAIL);
}
HLE(_ZN2nn6socket12FreeAddrInfoEP8addrinfo) { (void)c; }
HLE(_ZN2nn6socket16GetHostEntByNameEPKc) { RET(0); }

HLE(_ZN2nn6socket9InetHtonsEt) { RET(__builtin_bswap16((uint16_t)ARG(0))); }
HLE(_ZN2nn6socket9InetNtohsEt) { RET(__builtin_bswap16((uint16_t)ARG(0))); }

/* nn::streamplay, a game's screen shared with other consoles (GameShare): it does not start (the game goes back to its menu). The
   memory it asks for first is never used. A game may ask for its guests' displays and controllers before it has asked for a
   session: there is no guest, and no window of one. */
#define NN_NO_NETWORK (110 | 300 << 9)   /* (a result of nifm's: no connection) */
HLE(_ZN2nn10streamplay21GetRequiredMemorySizeENS0_14StreamPlayTypeENS0_13StreamingModeEi) { RET(0x1000); }
HLE(_ZN2nn10streamplay10InitializeENS0_14StreamPlayTypeENS0_13StreamingModeEPvm) { RET(NN_NO_NETWORK); }
HLE(_ZN2nn10streamplay8FinalizeEv) { (void)c; }
HLE(_ZN2nn10streamplay12CloseSessionEv) { (void)c; }
HLE(_ZN2nn10streamplay24CreateIndividualDisplaysEi) { (void)c; }
HLE(_ZN2nn10streamplay25DestroyIndividualDisplaysEv) { (void)c; }
HLE(_ZN2nn10streamplay21GetNativeWindowHandleENS0_7GuestIdE) { RET(0); }
HLE(_ZN2nn10streamplay31OpenSessionWithMatchmakeSupportEPNS0_11SessionInfoERKNS0_15MatchmakeConfigE) { RET(NN_NO_NETWORK); }
HLE(_ZN2nn10streamplay14StartStreamingEv) { RET(NN_NO_NETWORK); }
/* (a word of flags, then a result: not connected, and nothing went wrong) */
HLE(_ZN2nn10streamplay18GetConnectionStateEPNS0_15ConnectionStateE) { if (ARG(0)) G64(ARG(0)) = 0; }
HLE(_ZN2nn10streamplay21WriteGuestAudioStreamENS0_7GuestIdEPKvi) { RET(0); }
HLE(_ZN2nn10streamplay23SetGuestNpadJoyHoldTypeENS_3hid15NpadJoyHoldTypeE) { (void)c; }
HLE(_ZN2nn10streamplay25SetSupportedHidFeatureSetENS_4util10BitFlagSetILi32ENS0_13HidFeatureTagEEE) { (void)c; }
HLE(_ZN2nn10streamplay29SetSupportedGuestNpadStyleSetENS_4util10BitFlagSetILi32ENS_3hid12NpadStyleTagEEE) { (void)c; }
HLE(_ZN2nn10streamplay25GetSupportedHidFeatureSetEv) { RET(0); }
HLE(_ZN2nn10streamplay19GetGuestPadStyleSetERKNS0_10GuestPadIdE) { RET(0); }
HLE(_ZN2nn10streamplay18GetGuestJcmsHandleERKNS0_10GuestPadIdERKNS_3hid8JcmsTypeE) { RET(0); }
HLE(_ZN2nn10streamplay18GetGuestJcmsStatesEPNS0_14GuestJcmsStateEiRKNS0_15GuestJcmsHandleE) { RET(0); }
HLE(_ZN2nn10streamplay28GetGuestSixAxisSensorHandlesEPNS0_24GuestSixAxisSensorHandleEiRKNS0_10GuestPadIdENS_4util10BitFlagSetILi32ENS_3hid12NpadStyleTagEEE) { RET(0); }
HLE(_ZN2nn10streamplay27GetGuestSixAxisSensorStatesEPNS0_23GuestSixAxisSensorStateEiRKNS0_24GuestSixAxisSensorHandleE) { RET(0); }
HLE(_ZN2nn10streamplay17GetGuestPadStatesEPNS0_13GuestPadStateINS_3hid16NpadFullKeyStateEEEiRKNS0_10GuestPadIdE) { RET(0); }
HLE(_ZN2nn10streamplay17GetGuestPadStatesEPNS0_13GuestPadStateINS_3hid17NpadHandheldStateEEEiRKNS0_10GuestPadIdE) { RET(0); }
HLE(_ZN2nn10streamplay17GetGuestPadStatesEPNS0_13GuestPadStateINS_3hid16NpadJoyDualStateEEEiRKNS0_10GuestPadIdE) { RET(0); }
HLE(_ZN2nn10streamplay17GetGuestPadStatesEPNS0_13GuestPadStateINS_3hid16NpadJoyLeftStateEEEiRKNS0_10GuestPadIdE) { RET(0); }
HLE(_ZN2nn10streamplay17GetGuestPadStatesEPNS0_13GuestPadStateINS_3hid17NpadJoyRightStateEEEiRKNS0_10GuestPadIdE) { RET(0); }
