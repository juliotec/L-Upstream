/* A date to the times it is (host/posix_times.h), in made-up zones: one, two where the clocks go back, none where they go forward. */
#if !defined(_WIN32) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#include "host/posix_times.h"
#include <stdio.h>
#include <stdlib.h>
static int bad;
#define CHECK(x) do { if (!(x)) bad++, printf("line %d: %s\n", __LINE__, #x); } while (0)
static void zone(const char *tz) {
#ifdef _WIN32
    _putenv_s("TZ", tz), _tzset();
#else
    setenv("TZ", tz, 1), tzset();
#endif
}
static CalendarTime at(int year, int month, int day, int hour, int minute) {
    return (CalendarTime){.year = (int16_t)year, .month = (uint8_t)month, .day = (uint8_t)day, .hour = (uint8_t)hour, .minute = (uint8_t)minute};
}
int main(void) {
    int64_t t[2] = {0};
    CalendarTime d = at(2026, 1, 15, 12, 0);
    zone("EST5EDT");   /* (the rules of the United States, which both C libraries know by this name) */
    CHECK(posix_times(t, &d, 1) == 1 && t[0] == 1768478400);
    CHECK(posix_times(t, &d, 0) == 1 && t[0] == 1768478400 + 5 * 3600);
    d = at(2026, 7, 15, 12, 0);
    CHECK(posix_times(t, &d, 0) == 1 && t[0] == 1784116800 + 4 * 3600);
    d = at(2026, 11, 1, 1, 30);   /* 01:30 twice: summer time's, then an hour later */
    CHECK(posix_times(t, &d, 0) == 2 && t[0] == 1793496600 + 4 * 3600 && t[1] == t[0] + 3600);
    d = at(2026, 3, 8, 2, 30);    /* the clocks go from 02:00 to 03:00 */
    CHECK(posix_times(t, &d, 0) == 0);
    d = at(2026, 2, 30, 0, 0);    /* no such day, in UTC neither */
    CHECK(posix_times(t, &d, 0) == 0 && posix_times(t, &d, 1) == 0);
    int dst = 0;
    CHECK(calendar_time(1784116800, 0, &dst).hour == 8 && dst == 1 && calendar_time(1784116800, 1, &dst).hour == 12 && !dst);
    d = calendar_time(1784116800, 0, &dst);   /* 2026-07-15 08:00 there: a Wednesday, the year's 196th day, four hours behind */
    CalendarInfo info = calendar_info(1784116800, &d, 0, dst);
    CHECK(info.weekday == 3 && info.year_day == 195 && info.dst == 1 && info.offset == -4 * 3600 && !info.zone[0]);
    d = calendar_time(1784116800, 1, &dst);
    info = calendar_info(1784116800, &d, 1, dst);
    CHECK(info.weekday == 3 && info.year_day == 195 && !info.dst && !info.offset && !strcmp(info.zone, "UTC"));
    zone("JST-9");                /* a zone with no summer time */
    d = at(2026, 7, 15, 12, 0);
    CHECK(posix_times(t, &d, 0) == 1 && t[0] == 1784116800 - 9 * 3600);
    return bad != 0;
}
