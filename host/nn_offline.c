/* The console's online services with no network (the sockets: nn_socket.c). Each starts, as on a console that is offline, and what
   needs the network fails at once with the result that service has for it, so a game goes on without it and never waits. Nothing
   here reaches the PC's own network. A line of its own for each: the build looks for HLE( at the start of a line. */
#include "hos.h"
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

void hos_system_event_init(uint64_t key, int autoclear);   /* nn_os_sync.c */

#define NN_RESULT(module, description) ((module) | (description) << 9)
#define NIFM_NO_NETWORK NN_RESULT(110, 300)
#define TIME_NO_NETWORK NN_RESULT(116, 1000)      /* nn::time::ResultNetworkRequestNotAccepted */
#define FRIENDS_NO_NETWORK NN_RESULT(121, 6)      /* (this and the next: the SDK's own answer with no network request accepted) */
#define BCAT_NO_NETWORK NN_RESULT(122, 8)
#define ACCOUNT_NOT_SIGNED_IN NN_RESULT(124, 280) /* (EnsureNetworkServiceAccountIdTokenCacheAsync's: nn_applet.c) */
#define LDN_WIRELESS_OFF NN_RESULT(203, 22)
#define LDN_INVALID_STATE NN_RESULT(203, 32)

/* ---- nn::nifm: asked to go online (the console's "connect" screen), nothing happens and there is no network after it ---- */
HLE(_ZN2nn4nifm10InitializeEv) { RET(0); }
HLE(_ZN2nn4nifm20SubmitNetworkRequestEv) { (void)c; }
HLE(_ZN2nn4nifm27SubmitNetworkRequestAndWaitEv) { (void)c; }
HLE(_ZN2nn4nifm20CancelNetworkRequestEv) { (void)c; }
HLE(_ZN2nn4nifm22IsNetworkRequestOnHoldEv) { RET(0); }
HLE(_ZN2nn4nifm31HandleNetworkRequestErrorResultEv) { (void)c; }
HLE(_ZN2nn4nifm18IsNetworkAvailableEv) { RET(0); }
HLE(_ZN2nn4nifm22GetCurrentProxySettingEPNS0_12ProxySettingE) { RET(NIFM_NO_NETWORK); }
HLE(_ZN2nn4nifm26GetCurrentPrimaryIpAddressEPNS_6socket6InAddrE) { RET(NIFM_NO_NETWORK); }

/* ---- nn::ssl: the SDK's own Context refuses to be made, as it finds no session of the service ---- */
HLE(_ZN2nn3ssl10InitializeEv) { RET(0); }
HLE(_ZN2nn3ssl8FinalizeEv) { RET(0); }

/* ---- nn::bcat, files a game's maker sends out: none came. (A mount must not answer 122-0003, which a game may try again for
   ever) ---- */
HLE(_ZN2nn4bcat10InitializeEv) { (void)c; }
HLE(_ZN2nn4bcat24RequestSyncDeliveryCacheEPNS0_21DeliveryCacheProgressE) { RET(BCAT_NO_NETWORK); }
HLE(_ZN2nn4bcat25MountDeliveryCacheStorageEv) { RET(BCAT_NO_NETWORK); }
HLE(_ZN2nn4bcat27UnmountDeliveryCacheStorageEv) { (void)c; }

/* ---- nn::friends. No invitation ever comes: an event that is never signalled, and nothing to take ---- */
HLE(_ZN2nn7friends36GetFriendInvitationNotificationEventEv) {
    static SRWLOCK lock = SRWLOCK_INIT;
    static uint64_t event;
    AcquireSRWLockExclusive(&lock);
    if (!event) {
        event = hos_sys_xalloc(0x40, 16);
        hos_system_event_init(event, 1);
    }
    const uint64_t it = event;
    ReleaseSRWLockExclusive(&lock);
    RET(it);
}
HLE(_ZN2nn7friends38TryPopFriendInvitationNotificationInfoEPNS_7account3UidEPmPvm) { RET(0); }
HLE(_ZN2nn7friends14GetProfileListEPNS0_12AsyncContextEPNS0_7ProfileERKNS_7account3UidEPKNS5_23NetworkServiceAccountIdEi) { RET(FRIENDS_NO_NETWORK); }
HLE(_ZN2nn7friends14GetProfileListEPNS0_12AsyncContextEPNS0_7ProfileEPKNS_7account23NetworkServiceAccountIdEi) { RET(FRIENDS_NO_NETWORK); }
HLE(_ZN2nn7friends21StartFriendInvitationERKNS_7account3UidEiRKNS0_35FriendInvitationGameModeDescriptionEPKvm) { RET(FRIENDS_NO_NETWORK); }
HLE(_ZN2nn7friends28StartSendingFriendInvitationERKNS_7account3UidEPKNS1_23NetworkServiceAccountIdEiRKNS0_35FriendInvitationGameModeDescriptionEPKvm) { RET(FRIENDS_NO_NETWORK); }

/* ---- nn::account: not signed in to the network. The task never starts, so its AsyncContext, the SDK's own, stays empty ---- */
HLE(_ZN2nn7account37LoadNetworkServiceAccountIdTokenCacheEPmPcmRKNS0_10UserHandleE) { RET(ACCOUNT_NOT_SIGNED_IN); }
HLE(_ZN2nn7account34LoadNetworkServiceLicenseInfoAsyncEPNS0_37AsyncNetworkServiceLicenseInfoContextERKNS0_10UserHandleE) { RET(ACCOUNT_NOT_SIGNED_IN); }
HLE(_ZN2nn7account40ShowLicenseRequirementsForNetworkServiceERKNS0_10UserHandleE) { RET(ACCOUNT_NOT_SIGNED_IN); }

/* ---- nn::time, the network's clock set right: a task that does not start. Never made ready, the SDK's object has nothing to end ---- */
HLE(_ZN2nn4time39AsyncEnsureNetworkClockAvailabilityTask10InitializeENS_2os14EventClearModeE) { (void)c; }
HLE(_ZN2nn4time39AsyncEnsureNetworkClockAvailabilityTask9StartTaskEv) { RET(TIME_NO_NETWORK); }
HLE(_ZN2nn4time39AsyncEnsureNetworkClockAvailabilityTask9GetResultEv) { RET(TIME_NO_NETWORK); }
HLE(_ZN2nn4time39AsyncEnsureNetworkClockAvailabilityTask6CancelEv) { (void)c; }

/* ---- nn::ldn, consoles beside each other: a console with its wireless off ---- */
static volatile LONG ldn_started;   /* nn::ldn::State: 0 none, 1 initialized; never one of the rest */
HLE(_ZN2nn3ldn10InitializeEv) { InterlockedExchange(&ldn_started, 1); RET(0); }
HLE(_ZN2nn3ldn8FinalizeEv) { (void)c; InterlockedExchange(&ldn_started, 0); }
HLE(_ZN2nn3ldn8GetStateEv) { RET(ldn_started); }
HLE(_ZN2nn3ldn15OpenAccessPointEv) { RET(LDN_WIRELESS_OFF); }
HLE(_ZN2nn3ldn11OpenStationEv) { RET(LDN_WIRELESS_OFF); }
HLE(_ZN2nn3ldn16CloseAccessPointEv) { RET(0); }
HLE(_ZN2nn3ldn12CloseStationEv) { RET(0); }
HLE(_ZN2nn3ldn10DisconnectEv) { RET(0); }
HLE(_ZN2nn3ldn13CreateNetworkERKNS0_13NetworkConfigERKNS0_14SecurityConfigERKNS0_10UserConfigE) { RET(LDN_INVALID_STATE); }
HLE(_ZN2nn3ldn7ConnectERKNS0_11NetworkInfoERKNS0_14SecurityConfigERKNS0_10UserConfigEiNS0_13ConnectOptionE) { RET(LDN_INVALID_STATE); }
HLE(_ZN2nn3ldn14GetNetworkInfoEPNS0_11NetworkInfoE) { RET(LDN_INVALID_STATE); }
HLE(_ZN2nn3ldn14GetIpv4AddressEPNS0_11Ipv4AddressEPNS0_10SubnetMaskE) { RET(LDN_INVALID_STATE); }
HLE(_ZN2nn3ldn16SetAdvertiseDataEPKvm) { RET(LDN_INVALID_STATE); }
HLE(_ZN2nn3ldn6RejectENS0_11Ipv4AddressE) { RET(LDN_INVALID_STATE); }
HLE(_ZN2nn3ldn4ScanEPNS0_11NetworkInfoEPiiRKNS0_10ScanFilterEi) {
    if (ARG(1)) G32(ARG(1)) = 0;
    RET(LDN_INVALID_STATE);
}
