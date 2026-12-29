/* nn::time's time zones: a date to the times it is (ToPosixTime), and both ways by a rule the game loaded (nn_applet.c has the clocks
   and the dates of the player's own zone). A rule is the PC's own zone or UTC: the console's table of the world's zones is in its system
   data, which no dump of a game has, and what a game loads is the zone GetDeviceLocationName gives it. */
#include "hos.h"
#include "posix_times.h"

#define RULE_UTC 0x4355544C55525A54ull      /* the first word of a TimeZoneRule loaded for UTC; any other is the PC's zone */
#define NOT_FOUND (116 | 200 << 9)          /* nn::time's result for a date that is no time */
static const char DEVICE_ZONE[] = "Longshot/Device";

HLE(_ZN2nn4time21GetDeviceLocationNameEPNS0_12LocationNameE) {   /* (LocationName: char[36]) */
    hos_guest_fill(ARG(0), 0, 36);
    hos_guest_copy(ARG(0), DEVICE_ZONE, sizeof DEVICE_ZONE);
    RET(0);
}
HLE(_ZN2nn4time16LoadTimeZoneRuleEPNS0_12TimeZoneRuleERKNS0_12LocationNameE) {
    const char *name = (const char *)hos_guest_range(ARG(1), 36);
    const int utc = name && (!strncmp(name, "UTC", 36) || !strncmp(name, "Etc/UTC", 36) || !strncmp(name, "GMT", 36) || !strncmp(name, "Etc/GMT", 36));
    if (name && !utc && strncmp(name, DEVICE_ZONE, 36)) {
        static int said;
        if (!said++) hos_log("time: the zone %.36s is taken as this PC's own", name);
    }
    G64(ARG(0)) = utc ? RULE_UTC : 0;
    RET(0);
}

/* (int *count, PosixTime *, int most, CalendarTime const &) */
static void to_posix(Ctx *c, int utc) {
    CalendarTime when;
    memcpy(&when, GP(ARG(3)), sizeof when);
    int64_t t[2];
    int n = posix_times(t, &when, utc);
    const int most = (int)ARG(2);
    if (n > most) n = most > 0 ? most : 0;
    for (int k = 0; k < n; k++) G64(ARG(1) + 8u * (uint32_t)k) = (uint64_t)t[k];
    G32(ARG(0)) = (uint32_t)n;
    RET(n ? 0 : NOT_FOUND);
}
HLE(_ZN2nn4time11ToPosixTimeEPiPNS0_9PosixTimeEiRKNS0_12CalendarTimeE) { to_posix(c, 0); }
HLE(_ZN2nn4time11ToPosixTimeEPiPNS0_9PosixTimeEiRKNS0_12CalendarTimeERKNS0_12TimeZoneRuleE) { to_posix(c, G64(ARG(4)) == RULE_UTC); }

/* (CalendarTime *, CalendarAdditionalInfo * or 0, PosixTime const &, TimeZoneRule const &).
   Its info: posix_times.h's CalendarInfo */
HLE(_ZN2nn4time14ToCalendarTimeEPNS0_12CalendarTimeEPNS0_22CalendarAdditionalInfoERKNS0_9PosixTimeERKNS0_12TimeZoneRuleE) {
    const int64_t t = (int64_t)G64(ARG(2));
    const int utc = G64(ARG(3)) == RULE_UTC;
    int dst = 0;
    const CalendarTime when = calendar_time(t, utc, &dst);
    hos_guest_copy(ARG(0), &when, sizeof when);
    if (ARG(1)) {
        const CalendarInfo info = calendar_info(t, &when, utc, dst);
        hos_guest_copy(ARG(1), &info, sizeof info);
    }
    RET(0);
}
