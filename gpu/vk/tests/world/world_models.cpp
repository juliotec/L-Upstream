// world_models.h: the game side's models (GameWorldModel, GameModelMesh as its Rust lays them out) as the renderer's:
// meshes copied once by id and checked, kept while named, bad ones refused, the triangles capped.
#include "check.h"
#include "gpu/vk/world_models.h"

#include "std_all.h"
#include <cstddef>

#if UINTPTR_MAX == 0xFFFFFFFFFFFFFFFFu
static_assert(sizeof(GameModelPart) == 84 && sizeof(GameModelTexture) == 24 && sizeof(GameModelMesh) == 56 &&
                  offsetof(GameModelMesh, vertices) == 24 && sizeof(GameWorldModel) == 96 &&
                  offsetof(GameWorldModel, transform) == 16 && offsetof(GameWorldModel, color) == 64 &&
                  offsetof(GameWorldModel, occlude) == 80 && sizeof(GameWorldModelList) == 24,
              "the models as game/crates/longshot-game/src/world.rs lays them out");
#endif

#define check(ok, what) CHECK_MESSAGE((ok), what)

struct Fixture {
    std::vector<float> vertices = std::vector<float>(3 * world_models::kFloats, 0.5f);
    std::vector<uint32_t> indices{0, 1, 2};
    std::vector<uint8_t> pixels{255, 0, 0, 255};
    GameModelTexture tex{1, 1, nullptr, 0};
    GameModelPart part{0, 3, {1, 0.5f, 0, 1}, 0, GAME_MODEL_MASK, 0.25f, -1, -1, -1, -1, 1, 1, 1, 1, {0, 0, 0}, 0};
    GameModelMesh mesh{};
    Fixture(uint64_t id) {
        tex.rgba = pixels.data();
        mesh.id = id, mesh.vertex_count = 3, mesh.index_count = 3, mesh.part_count = 1, mesh.texture_count = 1;
        mesh.vertices = vertices.data(), mesh.indices = indices.data(), mesh.parts = &part, mesh.textures = &tex;
    }
};

static GameWorldModel model_of(const GameModelMesh* mesh, uint64_t id = 1) {
    GameWorldModel m{};
    m.id = id, m.mesh = mesh;
    m.transform[0] = m.transform[5] = m.transform[10] = 1, m.transform[3] = 10;
    m.color[0] = 1, m.color[1] = 0.5f, m.color[2] = 0, m.color[3] = 1;
    m.occlude = 1, m.max_distance = 60, m.fade = 12;
    return m;
}

TEST_CASE("world_models") {
    world_models::Store store;
    world_models::List out;

    // ---- nothing ----
    world_models::make(nullptr, store, out);
    check(out.items.empty() && out.models == 0 && store.meshes.empty(), "no list: nothing");

    // ---- one mesh, two models of it: copied once ----
    Fixture a(7);
    std::vector<GameWorldModel> v{model_of(&a.mesh, 1), model_of(&a.mesh, 2)};
    GameWorldModelList l{1, (uint32_t)v.size(), v.data()};
    world_models::make(&l, store, out);
    check(out.items.size() == 2 && out.models == 2 && out.dropped == 0, "two models listed");
    check(store.meshes.size() == 1 && store.meshes.count(7), "their mesh copied once, by its id");
    const world_models::Mesh& m = store.meshes[7];
    check(m.vertices.size() == 3 * world_models::kFloats && m.indices.size() == 3 && m.parts.size() == 1 &&
              m.textures.size() == 1 && m.textures[0].rgba.size() == 4,
          "the mesh's vertices, indices, part and texture copied");
    check(m.parts[0].alpha == GAME_MODEL_MASK && m.parts[0].texture == 0 && m.parts[0].cutoff == 0.25f, "a part's mode, texture, cutoff");
    check(out.triangles == 2, "the triangles counted for each model");
    check(out.items[0].color == 0xFF8000FFu && out.items[0].occlude == LSVK_WORLD_OCCLUDE_FADE && out.items[0].transform[3] == 10 &&
              out.items[0].far_m == 60 && out.items[0].fade_m == 12,
          "a model's tint, occlusion, transform and distances");

    // ---- copied once: the game side's copy changed under the same id is not read again ----
    a.vertices[0] = 99;
    world_models::make(&l, store, out);
    check(store.meshes[7].vertices[0] == 0.5f, "a mesh is copied the first time only");

    // ---- distances left out ----
    v[0].max_distance = 0, v[0].fade = -1;
    world_models::make(&l, store, out);
    check(out.items[0].far_m == (float)(4.0 * LSVK_WORLD_FAR_ORIGIN) && std::fabs(out.items[0].fade_m - out.items[0].far_m * 0.2f) < 1,
          "maxDistance 0 no limit, a fade left out a fifth of it");

    // ---- a transform that is not finite: that model left out ----
    v[1].transform[5] = NAN;
    world_models::make(&l, store, out);
    check(out.items.size() == 1 && out.dropped == 1, "a model with a transform that is not finite left out");
    v[1].transform[5] = 1;

    // ---- a part's maps and its textures read as data: copied; a map past the textures refuses the mesh ----
    {
        Fixture b(21);
        b.part.normal = 0, b.part.occlusion = 0, b.part.metallic = 0, b.part.roughness = 0.4f, b.part.shiny = 1;
        b.part.emissive_factor[0] = 2, b.part.normal_scale = NAN, b.tex.linear = 1;
        GameWorldModel w = model_of(&b.mesh, 9);
        GameWorldModelList one{2, 1, &w};
        world_models::Store st;
        world_models::List o;
        world_models::make(&one, st, o);
        const world_models::Part& p = st.meshes[21].parts[0];
        check(p.maps[0] == 0 && p.maps[1] == -1 && p.maps[3] == 0 && p.metallic == 0 && p.roughness == 0.4f && p.shiny &&
                  p.emissive[0] == 2 && p.normal_scale == 1,
              "a part's maps, factors and glow copied (a scale that is not finite: 1)");
        check(st.meshes[21].textures[0].linear, "a map's texture read as data");
        Fixture c(22);
        c.part.emissive = 3;
        GameWorldModel wc = model_of(&c.mesh, 10);
        GameWorldModelList two{3, 1, &wc};
        world_models::make(&two, st, o);
        check(st.meshes[22].bad && o.items.empty(), "a map past its textures: the mesh refused");
    }

    // ---- the largest mesh a mod may have, uploaded 32 MB a frame: whole after two frames, each byte once, in order ----
    {
        const uint64_t v = 600000ull * world_models::kFloats * 4, i = 600000ull * 4, all = v + i;
        uint64_t sent = 0;
        int frames = 0;
        bool in_order = true;
        while (sent < all && frames < 10) {
            frames++;
            for (uint64_t budget = 32ull << 20; budget;) {
                const world_models::Piece p = world_models::next_piece(v, i, sent, std::min<uint64_t>(budget, 4ull << 20));
                if (!p.bytes) break;
                in_order &= p.at == sent && p.indices == (sent >= v) && p.from == (p.indices ? sent - v : sent) &&
                            p.from + p.bytes <= (p.indices ? i : v) && p.bytes % 4 == 0;
                sent += p.bytes, budget -= p.bytes;
            }
        }
        check(all > (32ull << 20) && sent == all && frames == 2 && in_order, "a mesh over a frame's uploads goes up in pieces");
        check(!world_models::next_piece(v, i, all, 100).bytes && !world_models::next_piece(v, i, 0, 3).bytes, "none left, or no room: no piece");
    }

    // ---- the opaque parts' order: by mesh and textures, the same wherever they lie in memory ----
    {
        world_models::Part p[3];
        p[0].texture = 1, p[1].texture = 0, p[1].maps[2] = 4, p[2].texture = 0, p[2].maps[2] = 3;
        check(world_models::before(1, p[0], 2, p[1]) && !world_models::before(2, p[1], 1, p[0]), "before: the mesh first");
        check(world_models::before(1, p[1], 1, p[0]) && world_models::before(1, p[2], 1, p[1]) && !world_models::before(1, p[1], 1, p[1]),
              "before: then its textures, then its maps");
    }

    // ---- bad meshes refused, never checked again, never drawn ----
    Fixture b(8);
    b.indices[2] = 3;   // (past its 3 vertices)
    Fixture c(9);
    c.part.count = 6;   // (past its 3 indices)
    Fixture d(10);
    d.part.texture = 1;   // (past its 1 texture)
    Fixture e(11);
    e.vertices[4] = INFINITY;
    Fixture f(12);
    f.mesh.index_count = 2;   // (not a multiple of 3)
    std::vector<GameWorldModel> bad{model_of(&b.mesh), model_of(&c.mesh), model_of(&d.mesh), model_of(&e.mesh), model_of(&f.mesh)};
    check(world_models::bad_mesh(b.mesh) && world_models::bad_mesh(c.mesh) && world_models::bad_mesh(d.mesh) &&
              world_models::bad_mesh(e.mesh) && world_models::bad_mesh(f.mesh) && !world_models::bad_mesh(a.mesh),
          "bad_mesh: an index, a part, a texture, a vertex, a count");
    GameWorldModelList lb{2, (uint32_t)bad.size(), bad.data()};
    world_models::make(&lb, store, out);
    check(out.items.empty() && out.dropped == 5, "the bad meshes' models left out");
    check(store.meshes.count(8) && store.meshes[8].bad && store.meshes[8].vertices.empty(), "a bad mesh kept as bad, nothing copied");
    check(!store.meshes.count(7), "a mesh no list names any more let go");
    b.indices[2] = 1;   // (now good, under the same id: still refused, not checked again)
    world_models::make(&lb, store, out);
    check(store.meshes[8].bad && out.dropped == 5, "a bad mesh is not checked again");

    // ---- the triangles' cap ----
    std::vector<uint32_t> many(3 * 1500000u, 0);
    std::vector<float> verts(world_models::kFloats, 0.0f);
    GameModelPart all{0, (uint32_t)many.size(), {1, 1, 1, 1}, -1, GAME_MODEL_OPAQUE, 0.5f, -1, -1, -1, -1, 1, 1, 1, 1, {0, 0, 0}, 0};
    GameModelMesh big{};
    big.id = 20, big.vertex_count = 1, big.index_count = (uint32_t)many.size(), big.part_count = 1;
    big.vertices = verts.data(), big.indices = many.data(), big.parts = &all;
    check(world_models::bad_mesh(big) != nullptr, "a mesh past the renderer's indices refused");
    big.index_count = all.count = world_models::kIndices;
    std::vector<GameWorldModel> lots(10, model_of(&big));   // (400,000 triangles each: 4,000,000 together, the cap)
    GameWorldModelList ll{3, (uint32_t)lots.size(), lots.data()};
    world_models::make(&ll, store, out);
    check(out.items.size() == 10 && out.dropped == 0, "up to the triangles' cap: every model");
    check(out.triangles <= world_models::kTriangles, "the triangles within the cap");
    std::vector<GameWorldModel> more(11, model_of(&big));
    GameWorldModelList lm{4, (uint32_t)more.size(), more.data()};
    world_models::make(&lm, store, out);
    check(out.items.size() == 10 && out.dropped == 1, "past the triangles' cap: the rest left out");

}
