// A variant's texture answers (vk_shader.cpp, cut, over the real Program and Eden descriptors): a UINT image or a float depth
// sampler accepts what its module reads the same, an instruction-typed slot any dimension; others stay exact. ANSWERS_STRICT
// (RX_VK_CAPTURE=0) keeps every answer raw. One process each: canonical_answer reads the switch once.
#include "check.h"
#include <memory>
#include "vk_shader.h"
namespace lsvk {
static uint32_t handles[3]{};
static uint8_t answers[4]{0, 2, 2, 2};
uint32_t driver_bank_word(const NvnState&, int, int, uint32_t offset) { return handles[offset / 8]; }
uint32_t stage_cbuf_word(const NvnState&, const Stage&, uint32_t, uint32_t offset) { return handles[offset / 8]; }
uint32_t stage_handle(const NvnState&, const Stage&, uint32_t, uint32_t) { std::abort(); }
uint8_t texture_answer(uint32_t h) { return h ? answers[h] : 0xff; }
uint8_t texel_answer(uint32_t h, bool, bool) { return h ? 0 : 0xff; }   // (no texel buffers here)
uint32_t texture_slot_version(int id) { return 10 + id; }
#include "cut/program_answers.inc"
}   // namespace lsvk
using namespace lsvk;
using Shader::ImageFormat;

static void unbind() { handles[0] = handles[1] = handles[2] = 0, answers[1] = answers[2] = answers[3] = 2; }
static void bind() { handles[0] = 1, handles[1] = 2, handles[2] = 3; }
static std::unique_ptr<Program> image(ImageFormat fmt, bool integer = true) {
    auto p = std::make_unique<Program>();
    auto& info = p->stages.emplace_back().info;
    for (unsigned i = 0; i < 2; i++) {
        Shader::TextureDescriptor d{};
        d.type = Shader::TextureType::Color2D, d.count = 1, d.cbuf_index = 2, d.cbuf_offset = 8 * i;
        info.texture_descriptors.push_back(d);
    }
    Shader::ImageDescriptor d{};
    d.type = Shader::TextureType::Color2D, d.count = 1, d.cbuf_index = 2, d.cbuf_offset = 16, d.format = fmt, d.is_integer = integer;
    info.image_descriptors.push_back(d);
    return p;
}
static std::unique_ptr<Program> sampled(bool depth, bool integer = false, bool fixed = false) {
    auto p = std::make_unique<Program>();
    Shader::TextureDescriptor d{};
    d.type = Shader::TextureType::ColorArray2D, d.count = 1, d.cbuf_index = 2, d.is_depth = depth, d.is_integer = integer, d.type_fixed = fixed;
    p->stages.emplace_back().info.texture_descriptors.push_back(d);
    return p;
}
static NvnState s{};
static void record(Program& p) { record_answers(p, s, true, {}); }   // (textures; no texel buffer answers)

#ifdef ANSWERS_STRICT   // (not STRICT: Windows' headers define that one)
TEST_CASE("RX_VK_CAPTURE=0: every answer compared and recorded raw") {
    unbind();
    auto p = image(ImageFormat::R32_UINT);
    record(*p);
    auto hash = p->variant;
    CHECK(p->answers[2].type == 128);
    bind();
    CHECK_FALSE(still_valid(s, *p));
    record(*p);
    CHECK((p->answers[2].type == 0 && p->variant != hash));
    answers[3] = 130;
    CHECK_FALSE(still_valid(s, *p));
    unbind();
    auto d = sampled(true);
    record(*d);
    hash = d->variant;
    CHECK(d->answers[0].type == 3);
    bind(), answers[1] = 131;
    CHECK_FALSE(still_valid(s, *d));
    record(*d);
    CHECK((d->answers[0].type == 131 && d->variant != hash));
    answers[1] = 3;
    CHECK_FALSE(still_valid(s, *d));
    unbind();
    auto f = sampled(false, false, true);
    record(*f);
    bind(), answers[1] = 2;
    CHECK_FALSE(still_valid(s, *f));
}
#else
TEST_CASE("UINT images and float depth samplers take answers their module reads the same") {
    for (auto fmt : {ImageFormat::R8_UINT, ImageFormat::R16_UINT, ImageFormat::R32_UINT, ImageFormat::R32G32_UINT, ImageFormat::R32G32B32A32_UINT}) {
        CAPTURE((int)fmt);
        unbind();
        auto p = image(fmt);
        record(*p);
        const auto hash = p->variant;
        CHECK((p->answers.size() == 3 && p->answers[2].type == 128));
        bind();
        std::vector<uint32_t> before, after;
        answer_handles(s, *p, before);
        const auto mask = answer_stage_mask(*p);
        CHECK(still_valid(s, *p));   // float-base integer bit
        record(*p);
        CHECK((p->answers[2].type == 128 && p->variant == hash));
        answers[3] = 130;
        CHECK(still_valid(s, *p));   // integer-base bit
        record(*p);
        CHECK(p->variant == hash);
        answer_handles(s, *p, after);
        CHECK((before == after && before == std::vector<uint32_t>{1, 11, 2, 12, 3, 13}));
        CHECK((answer_stage_mask(*p) == mask && mask == 1));
        answers[1] = 130;
        CHECK_FALSE(still_valid(s, *p));   // the sampled integer dependency beside it
    }
    unbind();
    auto depth = sampled(true);
    record(*depth);
    const auto hash = depth->variant;
    CHECK(depth->answers[0].type == 3);
    bind(), answers[1] = 131;
    CHECK(still_valid(s, *depth));
    record(*depth);
    CHECK((depth->answers[0].type == 3 && depth->variant == hash));
    answers[1] = 130;
    CHECK_FALSE(still_valid(s, *depth));   // the dimension still counts
    unbind();
    auto wrong_depth = sampled(true, true);
    record(*wrong_depth);
    bind(), answers[1] = 3;
    CHECK_FALSE(still_valid(s, *wrong_depth));
    unbind();
    auto wrong_uint = image(ImageFormat::R32_UINT, false);
    record(*wrong_uint);
    bind(), answers[3] = 130;
    CHECK_FALSE(still_valid(s, *wrong_uint));
}

TEST_CASE("a texture of letters is an answer to the program that draws letters, and to no other") {
    const auto drawing = [](uint64_t key, bool depth = false) {
        auto p = std::make_unique<Program>();
        p->key = key;
        Shader::TextureDescriptor d{};
        d.type = Shader::TextureType::Color2D, d.count = 1, d.cbuf_index = 2, d.is_depth = depth;
        p->stages.emplace_back().info.texture_descriptors.push_back(d);
        return p;
    };
    const uint8_t picture = (uint8_t)Shader::TextureType::Color2D, letters = picture | kLettersAnswer;
    unbind(), bind(), answers[1] = picture;
    auto p = drawing(0xaa);
    record(*p);
    const auto pictures = p->variant;
    CHECK(letters_of(s, *p, p->stages[0], 0) == 0);
    answers[1] = letters;
    CHECK_FALSE(still_valid(s, *p));
    record(*p);
    CHECK((p->answers[0].type == letters && p->variant != pictures));
    CHECK(letters_of(s, *p, p->stages[0], 0) == 1);
    answers[1] = picture;
    CHECK_FALSE(still_valid(s, *p));
    // (marked while it was translated: the answer is what the translation was told)
    record(*p);
    record_letters(*p, 0, 1);
    CHECK((p->answers[0].type == letters && p->variant != pictures));
    record_letters(*p, 0, 0);
    CHECK((p->answers[0].type == picture && p->variant == pictures));
    record_letters(*p, 0, 1);
    // (made before the game, with nothing bound: by the answers it had in play)
    unbind();
    const std::vector<Program::Answer> kept = p->answers;
    answers_in = &kept;
    CHECK(letters_of(s, *p, p->stages[0], 0) == 1);
    answers_in = nullptr;
    CHECK(letters_of(s, *p, p->stages[0], 0) == 0);

    for (auto& other : {drawing(0xbb), drawing(0xaa, true)}) {   // (another program; a depth sampler)
        bind(), answers[1] = picture;
        record(*other);
        const auto variant = other->variant;
        answers[1] = letters;
        CHECK(still_valid(s, *other));
        record(*other);
        CHECK(other->variant == variant);
        CHECK(letters_of(s, *other, other->stages[0], 0) == 0);
    }
}

TEST_CASE("a list from before a program drew letters does not hide them") {
    const std::vector<Program::Answer> none;   // (what it recorded: a program that asks nothing of its textures)
    const uint8_t picture = (uint8_t)Shader::TextureType::Color2D;
    unbind();
    auto p = sampled(false), other = sampled(false);
    p->key = 0xaa, other->key = 0xbb;
    for (auto* q : {p.get(), other.get()}) q->stages[0].info.texture_descriptors[0].type = Shader::TextureType::Color2D;
    answers_in = &none;
    record(*p), record(*other);
    answers_in = nullptr;
    CHECK((p->answers.size() == 1 && other->answers.empty()));
    bind(), answers[1] = picture;
    CHECK(still_valid(s, *p));   // (a picture: the variant made)
    answers[1] = picture | kLettersAnswer;
    CHECK_FALSE(still_valid(s, *p));
    CHECK(still_valid(s, *other));
    unbind();
}

TEST_CASE("other answers stay exact") {
    for (auto fmt : {ImageFormat::Typeless, ImageFormat::R8_SINT, ImageFormat::R16_SINT})
        for (bool integer : {false, true}) {
            unbind();
            auto p = image(fmt, integer);
            record(*p);
            const auto old = p->variant;
            bind(), answers[3] = integer ? 2 : 130;
            CHECK_FALSE(still_valid(s, *p));
            record(*p);
            CHECK(p->variant != old);
        }
    unbind();
    auto ordinary = sampled(false);
    record(*ordinary);
    bind(), answers[1] = 131;
    CHECK_FALSE(still_valid(s, *ordinary));
    answers[1] = 2;
    CHECK_FALSE(still_valid(s, *ordinary));
    handles[0] = 0;
    CHECK(still_valid(s, *ordinary));   // unbound
    unbind();
    auto counted = image(ImageFormat::R32_UINT);
    for (auto& d : counted->stages[0].info.texture_descriptors) d.count = 2;
    counted->stages[0].info.image_descriptors[0].count = 2;
    record(*counted);
    CHECK((counted->answers.empty() && counted->variant == 0));
    Program hash_only;   // (the seed's and census's readers: no stage metadata)
    hash_only.answers = {{0, 0, 2, false}, {0, 1, 2, false}, {0, 0, 128, true}};
    CHECK(answers_hash(hash_only) != 0);
}

TEST_CASE("an instruction-typed slot (TextureDescriptor::type_fixed) takes any dimension") {
    unbind();
    auto fixed = sampled(false, false, true);
    record(*fixed);
    const auto hash = fixed->variant;
    bind(), answers[1] = 2;
    CHECK(still_valid(s, *fixed));
    record(*fixed);
    CHECK((fixed->answers[0].type == 3 && fixed->variant == hash));
    for (uint8_t other : {131, 130, 8, 7}) {   // the integer bit, a rectangle, a buffer: still another module
        answers[1] = other;
        CHECK_FALSE(still_valid(s, *fixed));
    }
    unbind();
    auto fixed_depth = sampled(true, false, true);
    record(*fixed_depth);
    bind(), answers[1] = 130;
    CHECK(still_valid(s, *fixed_depth));
    const std::string pass = read_repo_file("gpu/vk/eden/shader_recompiler/ir_opt/texture_pass.cpp");
    CHECK(pass.find(".type_fixed = !type_asked,") != std::string::npos);
    CHECK(pass.find("].type_fixed &= desc.type_fixed;") != std::string::npos);
}
#endif
