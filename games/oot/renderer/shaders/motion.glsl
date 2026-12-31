// The grass's motion (../src/motion.rs): what its three stages share. The game's mesh programs draw the grass from a pool of
// records, one a blade, which a compute program of the game's writes anew each frame, in an order that is not the frame
// before's. Of a record's 12 words this reads seven: the blade's root (words 4-6), its length (7) and the direction it leans
// in (8-10). The root stays where it is; the direction (the wind and what pushes the blade are in it) and its length (population.comp shortens
// the blades that have just come) are what change. So a
// blade is found again by its root: motion_keys.comp keeps each frame's directions and lengths in a table by the root, and motion.vert
// makes a blade's corners twice, with this frame's direction and length and with the frame before's.

// The push constants of all three stages (motion.rs push)
layout(push_constant) uniform P {
    vec3 eye_now;       // (the camera's place as the game's turf stage has it, this frame)
    uint records_at;    // (the first record's byte in the records' binding)
    vec3 eye_then;      // (the frame before's)
    uint count_at;      // (the word of the header's binding that counts the pool's records)
    vec3 origin_now;    // (the turf block's origin: the blades' width and fade go by the distance from it)
    uint capacity;      // (the records the pool has room for)
    vec3 origin_then;
    uint type;          // (0: a blade of three corners; 1: a ribbon of six, four triangles)
    vec3 shape_now;     // (the turf block's width a unit of distance, and the fade's two terms)
    uint flat_now;      // (the turf block's flag that turns the fade off)
    vec3 shape_then;
    uint flat_then;
    float cut;          // (the game's alpha cut on the blade's outline; 0: none)
    uint tolerance;     // (the steps a blade may be off the scene's depth and still be drawn)
    float reach;        // (blades farther than this from the camera keep the motion under them; 0: every blade)
    uint mode;          // (bit 0: every pixel drawn gets one fixed motion, to see what is drawn; bit 1: the frame before's
                        // table is that frame's; bit 2: gather stats into work.w[0..6]; bits 8-15: the pool's number in
                        // the frame; bits 16-20: the table's slots, as a power of two; bits 24-31: generation 1..255, or
                        // 0 for legacy full-clear 31-bit tags)
} pc;

// The table: slots of five words, a blade's tag (0: free), its direction's three and its length; turf_slots() of them, a
// power of two that is twice the blades in reach or more (motion.rs slots_for), kProbes tried for a blade
const uint kProbes = 16u, kSlotWords = 5u;
const uint kWantStats = 4u;
const uint kGenShift = 23u, kGenMask = 0x7f800000u, kGenTagBits = 0x007fffffu;
uint turf_slots() { return 1u << ((pc.mode >> 16) & 31u); }
uint turf_gen_now() { return pc.mode >> 24; }
uint turf_gen_then(uint gen) { return gen == 0u ? 0u : (gen == 1u ? 255u : gen - 1u); }
// The grid a root is rounded to for its key: finer than two blades are apart, coarser than a float's last bits
const float kGrid = 4096.0;

uint turf_mix(uint h) {
    h ^= h >> 16;
    h *= 0x85ebca6bu;
    h ^= h >> 13;
    h *= 0xc2b2ae35u;
    h ^= h >> 16;
    return h;
}

// A slot's first word: its blade's tag (kTagBits), or 0 when empty. kShared: a second blade had the same tag (two roots
// in one place of the grid, or two hashes alike); the slot's direction is the first one's alone, and no blade is paired
// with it in the next frame (motion_keys.comp, motion.vert)
const uint kTagBits = 0x7fffffffu, kShared = 0x80000000u;

// A root's first slot and its tag (never 0, its top bit clear), by its kind too (pc.type): the frame's pools share one
// table, and a blade and a ribbon on one root are two entries, not one shared slot
void turf_key(vec3 root, uint kind, out uint slot, out uint tag) {
    const ivec3 q = ivec3(floor(clamp(root * kGrid, vec3(-2.0e9), vec3(2.0e9))));
    const uint h = turf_mix(uint(q.x) ^ turf_mix(uint(q.y) ^ turf_mix(uint(q.z) ^ (0x9e3779b9u + kind))));
    slot = h & (turf_slots() - 1u);
    tag = (turf_mix(h ^ 0x7f4a7c15u) & kTagBits) | 1u;
}
