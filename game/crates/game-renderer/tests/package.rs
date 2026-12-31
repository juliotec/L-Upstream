//! A made-up package, called through its C table as the renderer calls it.
#![cfg(feature = "fake")]

use game_renderer::fake::{self, Asked};
use game_renderer::lists::{List, Lists, Records, Variant};
use game_renderer::{Buffer, By, GameRenderer, Motion, Own, Package, Program, Read, Shader, Spirv, State, Work};
use std::sync::Mutex;

static CODE: &Spirv = &Spirv(*b"no code.");
static BLUR: Shader = Shader::compute(c"blur", CODE, 2, 1);
static LEAVES: Shader = Shader::motion(c"leaves", CODE, CODE, 1, 0);
static MADE_UP: Package = Package::new(&["blur", "count", "leaf"], &[&BLUR, &LEAVES], &Code);

#[derive(Default)]
struct Kept {
    strength: i32,
    leaves: Option<Own>,
    count: Option<Read>,
    counted: u32,
    drawn: Vec<u64>,
}
static KEPT: Mutex<Kept> = Mutex::new(Kept { strength: 0, leaves: None, count: None, counted: 0, drawn: Vec::new() });
struct Code;

impl GameRenderer for Code {
    fn settings(&self) {
        KEPT.lock().unwrap().strength = game_renderer::setting(c"blur_strength").unwrap_or(1);
    }
    fn submitted(&self) -> State {
        State { words: [u64::from(game_renderer::player().is_some()), 0] }
    }
    fn found(&self, _: &mut Work<'_>, program: &Program<'_>) -> bool {
        program.tag != "count" || program.state.words[0] != 0
    }
    /// The game's blur by the package's own shader, in its place.
    fn before(&self, work: &mut Work<'_>, program: &Program<'_>) -> bool {
        if program.tag != "blur" {
            return true;
        }
        let picture = work.address(0, 0x40);
        let Some(picture) = Buffer::game(picture, 1024, true) else { return true };
        let strength = KEPT.lock().unwrap().strength as u32;
        work.compute(&BLUR, &[picture, Buffer::NONE], &[strength], [program.values[0] as u32, 1, 1]);
        work.barrier(By::Compute, By::Any);
        false
    }
    fn after(&self, work: &mut Work<'_>, program: &Program<'_>) {
        let mut kept = KEPT.lock().unwrap();
        kept.count = work.read_back(&[Buffer::game(program.indirect, 4, false).unwrap()]);
    }
    fn drawn(&self, _: &Work<'_>, program: &Program<'_>) {
        KEPT.lock().unwrap().drawn.push(program.depth);
    }
    fn motion(&self, work: &mut Work<'_>, frame: &Motion) {
        let mut kept = KEPT.lock().unwrap();
        match kept.count.take().map(Read::done) {
            Some(Ok(words)) => kept.counted = words[0],
            Some(Err(later)) => kept.count = Some(later),
            None => {}
        }
        if !core::mem::take(&mut kept.drawn).contains(&frame.depth) {
            return;
        }
        if kept.leaves.is_none() {
            kept.leaves = Own::new(256);
        }
        let Some(leaves) = &kept.leaves else { return };
        work.fill(**leaves, 0);
        work.barrier(By::Copy, By::Draw);
        work.draw_motion(&LEAVES, &[**leaves], &[], leaves.part(16, 16));
    }
}

#[test]
fn a_package_is_called_at_its_moments_and_asks_for_work() {
    fake::with(|f| {
        f.settings.insert("blur_strength".into(), 3);
        f.constants.extend([((false, 0, 0x40), 0x1050), ((false, 0, 0x44), 2)]);
    });
    assert!(fake::start(&MADE_UP));

    assert!(!fake::dispatch("blur", &[8.0], 0), "the package's stands in for the game's");
    let picture = Buffer::game(0x2_0000_1050, 1024, true).unwrap();
    assert_eq!((picture.skip(), picture.size()), (0x10, 1024 + 0x10));
    let blur = Asked::Compute {
        shader: "blur".into(),
        buffers: vec![picture, Buffer::NONE],
        push: vec![3],
        groups: [8, 1, 1],
    };
    assert_eq!(fake::asked(), [blur, Asked::Barrier(By::Compute, By::Any)]);

    assert!(!fake::dispatch("count", &[], 0x100), "left out while there is no player");
    assert_eq!(fake::asked(), []);
    fake::with(|f| f.player = Some([1.0, 2.0, 3.0]));
    assert!(fake::dispatch("count", &[], 0x100));
    assert_eq!(fake::asked(), [Asked::ReadBack(vec![Buffer::game(0x100, 4, false).unwrap()])]);

    fake::drawn("leaf", &[], 7);
    fake::with(|f| (f.reads, f.gpu_done) = (vec![[5; 16]], false));
    fake::motion(Motion { depth: 7, frame: 2, last: 1, tolerance: 64 });
    let asked = fake::asked();
    assert!(
        matches!(&asked[..], [Asked::Fill(all, 0), Asked::Barrier(By::Copy, By::Draw), Asked::DrawMotion { vertices, .. }]
        if vertices.size() == 16 && *vertices == all.part(16, 16))
    );
    assert_eq!(KEPT.lock().unwrap().counted, 0, "the GPU is not there yet");
    fake::with(|f| f.gpu_done = true);
    fake::motion(Motion { depth: 7, frame: 3, last: 2, tolerance: 64 });
    assert_eq!(KEPT.lock().unwrap().counted, 5);
    assert_eq!(fake::asked(), [], "no leaf was drawn");

    KEPT.lock().unwrap().leaves = None;
    assert!(fake::with(|f| f.buffers.is_empty()), "a buffer dropped is given back");
}

/// A descriptor of the renderer's says which list it is in eight bits.
#[test]
fn a_package_has_256_lists_at_most() {
    let package = |n: usize| -> &'static Package {
        let records = |_| Records {
            list: Box::leak(Box::new(List { name: "one", header: 16, stride: 8, records: 100 })),
            at: Some(0x60),
            less: 0,
            stores: 1,
        };
        let records: Vec<Records> = (0..n).map(records).collect();
        let variants = vec![Variant { tag: Some("blur"), records: records.leak(), point: None }];
        let lists = Box::leak(Box::new(Lists { name: "many", variants: variants.leak() }));
        Box::leak(Box::new(Package::new(&["blur"], &[], &Code).with_lists(lists)))
    };
    assert!(!game_renderer::table(package(256)).lists.is_null());
    assert!(std::panic::catch_unwind(|| game_renderer::table(package(257))).is_err());
}
