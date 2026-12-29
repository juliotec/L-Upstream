/* The times at which a clock on the wall shows a date: one, two where the clocks go back over it, none where they go forward past
   it. Plain C over the C library's time zone, so the checks run it without a game. */
#ifndef HOS_POSIX_TIMES_H
#define HOS_POSIX_TIMES_H
#include <stdint.h>
#include <string.h>
#include <time.h>
#ifdef _WIN32
#define WIN_OR_POSIX(windows, posix) windows
#else
#define WIN_OR_POSIX(windows, posix) posix
#endif

typedef struct { int16_t year; uint8_t month, day, hour, minute, second, pad; } CalendarTime;   /* nn::time's */

static inline CalendarTime calendar_time(int64_t posix, int utc, int *dst) {
    const time_t t = (time_t)posix;
    struct tm at;
    memset(&at, 0, sizeof at);
    if (utc) WIN_OR_POSIX(gmtime_s(&at, &t), gmtime_r(&t, &at));
    else WIN_OR_POSIX(localtime_s(&at, &t), localtime_r(&t, &at));
    if (dst) *dst = at.tm_isdst > 0;
    return (CalendarTime){.year = (int16_t)(at.tm_year + 1900), .month = (uint8_t)(at.tm_mon + 1), .day = (uint8_t)at.tm_mday,
                          .hour = (uint8_t)at.tm_hour, .minute = (uint8_t)at.tm_min, .second = (uint8_t)at.tm_sec};
}
/* The earliest first; how many */
static inline int posix_times(int64_t out[2], const CalendarTime *when, int utc) {
    CalendarTime date = *when;
    date.pad = 0;
    int n = 0;
    for (int dst = 1; dst >= (utc ? 1 : -1); dst--) {   /* (summer time's comes first; -1: the C library's own word, for a zone that has neither) */
        struct tm at;
        memset(&at, 0, sizeof at);
        at.tm_year = date.year - 1900, at.tm_mon = date.month - 1, at.tm_mday = date.day;
        at.tm_hour = date.hour, at.tm_min = date.minute, at.tm_sec = date.second, at.tm_isdst = utc ? 0 : dst;
        const int64_t t = utc ? (int64_t)WIN_OR_POSIX(_mkgmtime(&at), timegm(&at)) : (int64_t)mktime(&at);
        const CalendarTime shown = calendar_time(t, utc, NULL);
        if (memcmp(&shown, &date, sizeof date) || (n && out[0] == t) || n == 2) continue;
        out[n++] = t;
    }
    if (n == 2 && out[0] > out[1]) { const int64_t t = out[0]; out[0] = out[1], out[1] = t; }
    return n;
}

/* nn::time's CalendarAdditionalInfo */
typedef struct { int32_t weekday, year_day; char zone[8]; int32_t dst, offset; } CalendarInfo;   /* offset: seconds from UTC */
/* What belongs to the date `when` that posix is, by the same zone. The PC's own zone has no name here: the C libraries name it
   differently, and longer than fits */
static inline CalendarInfo calendar_info(int64_t posix, const CalendarTime *when, int utc, int dst) {
    int64_t shown[2] = {posix}, first[2] = {posix};   /* (what the wall shows and the year's first day, both read as UTC) */
    const CalendarTime new_year = {.year = when->year, .month = 1, .day = 1};
    posix_times(shown, when, 1), posix_times(first, &new_year, 1);
    const int64_t day = (shown[0] - (shown[0] % 86400 + 86400) % 86400) / 86400;
    CalendarInfo info = {.weekday = (int32_t)((day % 7 + 11) % 7), .year_day = (int32_t)(day - first[0] / 86400),
                         .dst = dst, .offset = (int32_t)(shown[0] - posix)};   /* (1970-01-01 was a Thursday) */
    if (utc) memcpy(info.zone, "UTC", 4);
    return info;
}
#endif
