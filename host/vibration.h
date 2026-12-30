/* (longshot) What plays each controller's vibration, and what the Controls page says about it. Pure: no SDL, no state;
   host/pad_sdl.c decides with it and host/tests/rumble/vibration_pick.c compiles it.

   The game sends a value per side: a low and a high band, an amplitude and a frequency each. Each pad plays it one way:
     VIB_MOTORS     SDL's rumble, the bands mapped onto two motors (host/nn_hid.c's rumble_map): every pad SDL opens
     VIB_HD         the Switch pads' own HD rumble packets (host/hd_rumble.h): the bands as they are
     VIB_RH_DS_USB  RenHDrum (host/rumble_renhdrum.c): a DualSense on a cable, its voice coils through its own sound card
     VIB_RH_DS_BT   RenHDrum: a DualSense over Bluetooth, its voice coils through HID report 0x36 (0x32 without HD Haptics)
     VIB_RH_XBOX    RenHDrum: an Xbox One or Series pad's four motors, its triggers' too
     VIB_RH_SWITCH  RenHDrum: a Switch pad's HD rumble packets, made by RenHDrum's engine instead of ours
     VIB_RH_STEAM   RenHDrum: a Steam Controller (2026)'s grips, HID report 0x88 (experimental in RenHDrum)
     VIB_RH_SWITCH2 RenHDrum: a Switch 2 Pro Controller on USB, its HD Rumble 2 report 0x02 at the game's own pitches
                    (experimental in RenHDrum: only with HOS_SWITCH2_HD=1; the builder writes it, build_core::switch2)
     VIB_DECK       the Steam Deck's built-in controls: the actuators behind its trackpads, each side a tone at its band's
                    frequency, played by the builder on the controls' own HID node (build_core::deck_haptics). Steam
                    Input's own rumble there is pulse trains from two motor strengths, and weak

   The menu's Vibration row: Auto plays the best a pad can do (vibration_pick below), Basic the motors on every pad, Off
   nothing. Auto takes RenHDrum for every pad it plays, and falls back as before where it can't (no sound card or HID
   device): a DualSense's motors, a Switch pad's own HD rumble, the others' motors. A Deck's controls take VIB_DECK in
   Auto wherever the builder found them, under Steam Input or not.
   HOS_RUMBLE_BACKEND=hd keeps RenHDrum out, =motors plays the motors everywhere. */
#pragma once
#include <stdlib.h>
#include <string.h>

enum { VIB_MODE_AUTO = 0, VIB_MODE_BASIC = 1, VIB_MODE_OFF = 2 };   /* the Vibration setting (system/controls' vibration) */
enum { VIB_FORCE_AUTO = 0, VIB_FORCE_MOTORS, VIB_FORCE_HD, VIB_FORCE_RENHDRUM };   /* HOS_RUMBLE_BACKEND */
enum { VIB_PAD_OTHER = 0, VIB_PAD_DUALSENSE, VIB_PAD_XBOX, VIB_PAD_SWITCH, VIB_PAD_STEAM, VIB_PAD_DECK };
enum { VIB_NONE = 0, VIB_MOTORS, VIB_HD, VIB_RH_DS_USB, VIB_RH_DS_BT, VIB_RH_XBOX, VIB_RH_SWITCH, VIB_RH_STEAM, VIB_RH_SWITCH2,
       VIB_DECK };
/* A Steam Controller (2026) by its USB ids (Valve's 0x28de): 0x1302 on a cable, 0x1303 Bluetooth, 0x1304 through its
   dongle (the Puck), 0x1305 through a Steam Machine's own receiver (Nereid: host/hid_imu.h reads its motion there too) */
enum { VIB_STEAM_VENDOR = 0x28de, VIB_STEAM_CABLE = 0x1302, VIB_STEAM_BLUETOOTH = 0x1303, VIB_STEAM_DONGLE = 0x1304,
       VIB_STEAM_MACHINE = 0x1305 };
static inline int vibration_steam_2026(unsigned vendor, unsigned product) {
    return vendor == VIB_STEAM_VENDOR && product >= VIB_STEAM_CABLE && product <= VIB_STEAM_MACHINE;
}

/* The Steam Deck's built-in controls (their own ids, or those Steam Input's stand-in pad for them gives) */
static inline int vibration_steam_deck(unsigned vendor, unsigned product) {
    return vendor == VIB_STEAM_VENDOR && product == 0x1205;
}

static inline int vibration_switch_pro(unsigned vendor, unsigned product, int virtual_pad, int steam) {
    return vendor == 0x057e && product == 0x2009 && !virtual_pad && !steam;
}

/* A Switch 2 Pro Controller (the builder's virtual pad keeps its USB ids) */
static inline int vibration_switch2_pro(unsigned vendor, unsigned product) {
    return vendor == 0x057e && product == 0x2069;
}

/* HOS_RUMBLE_BACKEND: unset or auto, motors, hd, renhdrum (anything else: auto) */
static inline int vibration_force(const char *env) {
    if (!env || !*env) return VIB_FORCE_AUTO;
    if (!strcmp(env, "motors")) return VIB_FORCE_MOTORS;
    if (!strcmp(env, "hd")) return VIB_FORCE_HD;
    if (!strcmp(env, "renhdrum")) return VIB_FORCE_RENHDRUM;
    return VIB_FORCE_AUTO;
}

/* A pad, from SDL's type for it (sdl: 2 or 3, whose numbers differ), its name and its USB ids: a DualSense or DualSense
   Edge, an Xbox One or Series pad (an Xbox 360 pad has no trigger motors: it is any other pad here), a Switch Pro
   Controller or Joy-Con, a Steam Controller (2026) (by its ids: Steam's stand-in pad for it has them too, when Steam
   gives SDL the controller's ids, and vibration_steam_input then decides), the Steam Deck's built-in controls (by their
   ids, which Steam's stand-in for them gives too). A DualShock 4 is Sony's too, but its sound card is two channels and
   it has no voice coils: another pad. */
static inline int vibration_pad_kind(int sdl, int type, const char *name, unsigned vendor, unsigned product) {
    if (vibration_steam_2026(vendor, product)) return VIB_PAD_STEAM;
    if (vibration_steam_deck(vendor, product)) return VIB_PAD_DECK;
    if (sdl == 3) {   /* SDL_GamepadType: 3 XBOXONE, 6 PS5, 7 to 10 Switch Pro and Joy-Cons */
        if (type == 6) return VIB_PAD_DUALSENSE;
        if (type == 3) return VIB_PAD_XBOX;
        if (type >= 7 && type <= 10) return VIB_PAD_SWITCH;
    } else if (sdl == 2) {   /* SDL_GameControllerType: 2 XBOXONE, 7 PS5, 5 Switch Pro, 11 to 13 Joy-Cons */
        if (type == 7) return VIB_PAD_DUALSENSE;
        if (type == 2) return VIB_PAD_XBOX;
        if (type == 5 || (type >= 11 && type <= 13)) return VIB_PAD_SWITCH;
    }
    if (name && strstr(name, "DualSense")) return VIB_PAD_DUALSENSE;   /* (an SDL without the type) */
    return VIB_PAD_OTHER;
}

/* What plays a pad. mode: the Vibration row; force: HOS_RUMBLE_BACKEND; kind: vibration_pad_kind; wireless: 1 Bluetooth,
   0 a cable, -1 SDL cannot say; hd: the pad takes our HD rumble (a Switch pad, an SDL with the effect call); rh: RenHDrum
   is loaded (never with HOS_RUMBLE_BACKEND=hd or motors); ds_usb: a DualSense's four-channel sound card is there; hid:
   the pad's HID device can be written (a DualSense's over Bluetooth, a Steam Controller's; for a Deck's controls, the
   builder found them for their haptics). */
static inline int vibration_pick(int mode, int force, int kind, int wireless, int hd, int rh, int ds_usb, int hid) {
    if (mode == VIB_MODE_OFF) return VIB_NONE;
    if (mode == VIB_MODE_BASIC || force == VIB_FORCE_MOTORS) return VIB_MOTORS;
    switch (kind) {
    case VIB_PAD_DUALSENSE:
        if (rh && wireless != 1 && ds_usb) return VIB_RH_DS_USB;   /* (its sound card is there: it is on a cable) */
        /* (Bluetooth: its HID device. =renhdrum takes it where SDL can't say how it is connected, too) */
        if (rh && hid && (wireless == 1 || (wireless < 0 && force == VIB_FORCE_RENHDRUM))) return VIB_RH_DS_BT;
        return VIB_MOTORS;
    case VIB_PAD_XBOX: return rh ? VIB_RH_XBOX : VIB_MOTORS;
    case VIB_PAD_SWITCH:
        if (rh) return VIB_RH_SWITCH;
        return hd ? VIB_HD : VIB_MOTORS;
    case VIB_PAD_STEAM: return rh && hid ? VIB_RH_STEAM : VIB_MOTORS;
    case VIB_PAD_DECK: return hid ? VIB_DECK : VIB_MOTORS;   /* (not RenHDrum's: =hd keeps it) */
    default: return VIB_MOTORS;
    }
}

/* (longshot) A Steam Controller (2026) under Steam Input (host/steam_pads.h): SDL opens Steam's stand-in pad, which can
   carry the controller's ids but whose HID device is not the controller's (its grip reports fail there), and the real
   controller beside it, which gives its motion only. With HOS_STEAM_CONTROLLER_HAPTICS=1 (experimental, off: the grips
   would bypass Steam's own Game rumble switch and intensity, which no file of Steam's holds) its grips are written to
   the real controller's own HID device, and its stand-in gets no rumble once they are known to play, so the controller
   does not get the same vibration twice. Only when that stand-in is known for certain (vibration_steam_pair): one real
   Steam Controller, and one stand-in with a Steam Controller's ids. A stand-in without them (28de:11ff, or another
   pad's ids) can be another controller's, so with it alone there are no grips. Otherwise, and without the switch, Steam
   plays it through its stand-in, as before; a stand-in with a Steam Controller's ids never tries the grips itself.
   Which pad is the real Steam Controller and which its stand-in (indexes into the pads, -1: none): kind from
   vibration_pad_kind, stand_in from steam_pads_stand_in, real from steam_pads_motion_only. Two real Steam Controllers,
   two stand-ins with Steam Controller ids, or none: no pair. */
static inline int vibration_steam_pair(int n, const int *kind, const int *stand_in, const int *real, int *real_out) {
    int reals = 0, real_at = -1, steam_ins = 0, steam_at = -1;
    for (int i = 0; i < n; i++) {
        if (real[i] && kind[i] == VIB_PAD_STEAM) reals++, real_at = i;
        if (stand_in[i] && kind[i] == VIB_PAD_STEAM) steam_ins++, steam_at = i;
    }
    if (reals != 1 || steam_ins != 1) return *real_out = -1, -1;
    return *real_out = real_at, steam_at;
}
/* What a pad does, from its kind, whether it is a stand-in or a motion-only pad, the switch, whether it is half of the
   pair vibration_steam_pair found, and whether the real controller's grips are known to play (the poll before's): */
enum {
    VIB_STEAM_AS_ALWAYS = 0,   /* any other pad: vibration_pick alone */
    VIB_STEAM_GRIPS_ONLY,      /* the real Steam Controller of the pair: its grips, or nothing (Steam's motors) */
    VIB_STEAM_NOT_HERE,        /* another motion-only pad: nothing here, Steam plays it */
    VIB_STEAM_NO_GRIPS,        /* a stand-in with a Steam Controller's ids: its motors through Steam, never grips */
    VIB_STEAM_QUIET,           /* the pair's stand-in while the real controller's grips play: nothing */
};
static inline int vibration_steam_input(int kind, int stand_in, int motion_only, int haptics, int paired, int grips_play) {
    if (motion_only) return kind == VIB_PAD_STEAM && haptics && paired ? VIB_STEAM_GRIPS_ONLY : VIB_STEAM_NOT_HERE;
    if (stand_in && kind == VIB_PAD_STEAM) return haptics && paired && grips_play ? VIB_STEAM_QUIET : VIB_STEAM_NO_GRIPS;
    return VIB_STEAM_AS_ALWAYS;
}
/* Every pad's part at once (role[i], what pads_poll hands vib_choose): the pair from vibration_steam_pair, and only its
   two pads paired. Returns the pair's real controller (-1: none); grips_play is asked of it (its grips' writer), given
   that index, through grips_of (NULL: none play). */
static inline int vibration_steam_roles(int n, const int *kind, const int *stand_in, const int *real, int haptics,
                                        int (*grips_of)(int real_at, void *ctx), void *ctx, int *role) {
    int real_at = -1;
    const int in_at = vibration_steam_pair(n, kind, stand_in, real, &real_at);
    const int grips_play = real_at >= 0 && grips_of && grips_of(real_at, ctx);
    for (int i = 0; i < n; i++)
        role[i] = vibration_steam_input(kind[i], stand_in[i], real[i], haptics, i == in_at || i == real_at, grips_play);
    return real_at;
}
/* vibration_pick's answer for such a pad */
static inline int vibration_steam_pick(int steam, int want) {
    if (steam == VIB_STEAM_NOT_HERE || steam == VIB_STEAM_QUIET) return VIB_NONE;
    if (steam == VIB_STEAM_GRIPS_ONLY && want != VIB_RH_STEAM) return VIB_NONE;
    if (steam == VIB_STEAM_NO_GRIPS && want == VIB_RH_STEAM) return VIB_MOTORS;
    return want;
}
/* A Steam Controller's grips' writer (host/rumble_renhdrum.c), what it knows went through: a write is known to have
   reached the controller once the write after it succeeds too (the builder hears of a failure one write late; SDL's
   own write says at once, so one later is right there too). held: the grip channels (left 2, right 5) whose PCM mode
   Longshot turned on and has not turned off, so the end turns off only those; grips: a grip report (0x88) went
   through. Fed each write's bytes and whether it returned >= 0. */
typedef struct {
    int held[2], grips;
    int pending;   /* (the last write, not yet known: -1 none or failed, 0x88, or a mode report's op << 8 | channel) */
} VibGrips;
static inline void vibration_grips_init(VibGrips *g) { g->held[0] = g->held[1] = 0, g->grips = 0, g->pending = -1; }
static inline void vibration_grips_wrote(VibGrips *g, const unsigned char *report, int size, int ok) {
    if (ok && g->pending == 0x88) g->grips = 1;
    if (ok && g->pending > 0xff) {
        const int ch = g->pending & 0xff, op = g->pending >> 8;
        if ((ch == 2 || ch == 5) && (op == 1 || op == 2)) g->held[ch == 5] = op == 2;   /* (op 2 on, 1 off) */
    }
    g->pending = !ok || !report || size < 1 ? -1
               : report[0] == 0x88 ? 0x88
               : report[0] == 0x86 && size >= 3 ? report[1] << 8 | report[2]
                                                : -1;
}

/* What the Controls page says, as one number (hos_vibration_status): the pad's kind times 16, plus one of these. */
enum {
    VIB_SAY_NO_PAD = 0,    /* no controller */
    VIB_SAY_OFF,           /* the Vibration row's Off */
    VIB_SAY_MOTORS,        /* its motors */
    VIB_SAY_HD,            /* its own HD rumble */
    VIB_SAY_FINE_USB,      /* fine haptics, on its cable (RenHDrum) */
    VIB_SAY_FINE_BT,       /* fine haptics over Bluetooth (RenHDrum) */
    VIB_SAY_FOUR,          /* four motors, the triggers' too (RenHDrum) */
    VIB_SAY_HD_RH,         /* HD rumble, RenHDrum's */
    VIB_SAY_WAITING,       /* a DualSense on a cable whose sound card is not there (yet): its motors meanwhile */
    VIB_SAY_BLUETOOTH,     /* a DualSense over Bluetooth whose HID device can't be written: its motors */
    VIB_SAY_GRIPS,         /* a Steam Controller (2026)'s grips (RenHDrum, experimental) */
    VIB_SAY_DECK,          /* the Steam Deck's trackpad haptics, each side at its own pitch */
};
static inline int vibration_status(int kind, int say) { return kind * 16 + say; }
static inline int vibration_status_kind(int status) { return status < 0 ? 0 : status / 16; }
static inline int vibration_status_say(int status) { return status < 0 ? 0 : status % 16; }

/* What to say for a pad, from what plays it and why */
static inline int vibration_say(int backend, int kind, int wireless, int rh, int mode) {
    switch (backend) {
    case VIB_NONE: return mode == VIB_MODE_OFF ? VIB_SAY_OFF : VIB_SAY_MOTORS;
    case VIB_HD: return VIB_SAY_HD;
    case VIB_RH_DS_USB: return VIB_SAY_FINE_USB;
    case VIB_RH_DS_BT: return VIB_SAY_FINE_BT;
    case VIB_RH_XBOX: return VIB_SAY_FOUR;
    case VIB_RH_SWITCH: return VIB_SAY_HD_RH;
    case VIB_RH_SWITCH2: return VIB_SAY_HD_RH;
    case VIB_RH_STEAM: return VIB_SAY_GRIPS;
    case VIB_DECK: return VIB_SAY_DECK;
    default:
        if (mode == VIB_MODE_AUTO && kind == VIB_PAD_DUALSENSE) {
            if (!rh) return VIB_SAY_MOTORS;
            return wireless == 1 ? VIB_SAY_BLUETOOTH : VIB_SAY_WAITING;
        }
        return VIB_SAY_MOTORS;
    }
}

/* The Vibration strength (percent, 100 the game's own) as a gain on samples or motor speeds: 0 to 2 */
static inline float vibration_gain(int percent) {
    if (percent <= 0) return 0.0f;
    return percent >= 200 ? 2.0f : (float)percent / 100.0f;
}
