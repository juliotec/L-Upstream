/* hos.h for host/mouse_native.c (mouse_native.c) and host/joycon_mouse.c (joycon_mouse.c): a made-up heap. */
#pragma once
#include <stdint.h>
#include <stddef.h>
extern uint8_t *fake_heap;
#define HOS_HEAP_BASE 0x1000000000ULL
#define GP(a) ((void *)(fake_heap + ((uint64_t)(a) - HOS_HEAP_BASE)))
#define G64(a) (*(uint64_t *)GP(a))
#define G32(a) (*(uint32_t *)GP(a))
typedef struct { uint64_t x[32]; } Ctx;
#define ARG(n) (c->x[n])
#define RET(value) (c->x[0] = (uint64_t)(value))
#define HLE(sym) void imp_##sym(Ctx *c)
#define HOS_WRITTEN(at, n) ((void)(at), (void)(n))
void *hos_guest_range(uint64_t a, uint64_t n);
#define HOS_GUEST_SPACE (1ULL << 39)
extern uint64_t hos_heap_size;
void hos_log(const char *fmt, ...);
enum { HOS_LOG_DEBUG = 3 };
void hos_log_at(int level, const char *fmt, ...);
int64_t hos_now_ns(void);
int hos_gyro_aim_take_camera_turn(void);
