//! The game's event flows told to mods (`longshot/game`'s `eventStarted`, `eventEnded` and `flowStep`): the event
//! playing compared with the last frame's, and the steps the game took since. Watched only while a mod listens.

use game_api::flows::{Kind, Param, Playing, Step};
use game_sites::MainThread;

use crate::bindings::{EventId, EventPlaying, FlowStep, FlowStepKind, Permission};
use crate::script::ScriptHost;
use crate::value::{Json, ToValue};

use super::Services;

/// Frames a new event's `eventStarted` waits for its name, at most (a second): some events' flowchart contexts are not
/// filled when they start, and their first step names them (a minigame's results scene: more than 10 frames in).
const NAME_WAIT: u32 = 60;
/// The frames a flow's context is remembered after its last step, and the contexts remembered at most: the save's
/// load takes its steps some frames before its event can be seen to hold their context.
const RECENT_FRAMES: u32 = 120;
const RECENT_MAX: usize = 16;

/// A context that took a step of late.
#[derive(Debug)]
struct Recent {
    context: u64,
    /// The flowchart of its last step.
    flow: String,
    /// Frames since that step.
    age: u32,
    /// The event playing at its last step.
    during: Option<u64>,
}

/// The event as the listeners know it.
#[derive(Debug)]
struct Seen {
    event: Playing,
    /// Its start was told (or it played before anyone listened, and none is told).
    told: bool,
    /// The frames its start has waited for its name.
    waited: u32,
}

/// An event's start or end to tell.
#[derive(Debug, PartialEq, Eq)]
enum Told {
    Started(Playing),
    Ended(Playing),
}

/// The event playing as the frames saw it.
#[derive(Debug, Default)]
pub(crate) struct EventWatch {
    /// The last frame's: `None` with no baseline (nothing listened).
    seen: Option<Option<Seen>>,
    /// The contexts of the last steps, the latest first.
    recent: Vec<Recent>,
}

/// Whether a step's context is the event's own, and the names it runs ([`game_api::FlowsGame::context_names`]).
type Owns<'a> = &'a dyn Fn(&Playing, u64) -> Option<(String, String)>;

/// An unnamed event takes its names from a context of its own that took a step of late, never from another flow's (an
/// actor's own, or the event before it): the context's names, else its last step's flowchart. Once its start is told,
/// only a step of this frame is asked (`all` false): asking reads the event through.
fn name_from(event: &mut Playing, recent: &[Recent], all: bool, owns: Owns<'_>) {
    for r in recent.iter().filter(|r| all || r.age == 0) {
        if !event.flow.is_empty() {
            return;
        }
        let Some((flow, entry)) = owns(event, r.context) else { continue };
        event.flow = if flow.is_empty() { r.flow.clone() } else { flow };
        if event.entry.is_empty() {
            event.entry = entry;
        }
    }
}

impl EventWatch {
    /// Nothing listens: the next listener's first frame is a baseline, an event already playing not told as started.
    fn reset(&mut self) {
        self.seen = None;
        self.recent.clear();
    }

    /// The frame's steps remembered by their context.
    fn remember(&mut self, steps: &[Step]) {
        for r in &mut self.recent {
            r.age += 1;
        }
        self.recent.retain(|r| r.age <= RECENT_FRAMES);
        let mut last = None;
        for s in steps {
            // (a run of steps of one context and flowchart: once)
            if last == Some((s.context, &s.flow)) {
                continue;
            }
            last = Some((s.context, &s.flow));
            self.recent.retain(|r| r.context != s.context);
            self.recent.insert(0, Recent { context: s.context, flow: s.flow.clone(), age: 0, during: None });
        }
        self.recent.truncate(RECENT_MAX);
    }

    /// The frame's event and steps: what to tell, in order.
    fn step(&mut self, now: Option<Playing>, steps: &[Step], owns: Owns<'_>) -> Vec<Told> {
        self.remember(steps);
        let recent = &mut self.recent;
        let Some(seen) = &mut self.seen else {
            self.seen = Some(now.map(|mut event| {
                name_from(&mut event, recent, true, owns);
                for r in recent.iter_mut() {
                    r.during = Some(event.id);
                }
                Seen { event, told: true, waited: 0 }
            }));
            return Vec::new();
        };
        let mut told = Vec::new();
        if seen.as_ref().map(|s| s.event.id) != now.as_ref().map(|p| p.id) {
            // (an event gone before its start was told: both, with the names its last steps give it)
            if let Some(mut s) = seen.take() {
                name_from(&mut s.event, recent, !s.told, owns);
                if !s.told {
                    told.push(Told::Started(s.event.clone()));
                }
                // (the steps taken while it played, and its own contexts', are not the next event's: those of this
                // frame too, unless the one in its place holds the context now)
                recent.retain(|r| {
                    if r.age == 0 {
                        now.as_ref().is_some_and(|n| owns(n, r.context).is_some())
                    } else {
                        r.during != Some(s.event.id) && owns(&s.event, r.context).is_none()
                    }
                });
                told.push(Told::Ended(s.event));
            }
            *seen = now.clone().map(|event| Seen { event, told: false, waited: 0 });
        }
        // (noted now: one that has ended no longer points to its context)
        for r in recent.iter_mut().filter(|r| r.age == 0) {
            r.during = now.as_ref().map(|event| event.id);
        }
        if let (Some(s), Some(now)) = (seen, now) {
            // (its context's names, once they can be read, before a step's; what was told is not changed)
            for (kept, read) in [(&mut s.event.flow, now.flow), (&mut s.event.entry, now.entry)] {
                if !read.is_empty() && (!s.told || kept.is_empty()) {
                    *kept = read;
                }
            }
            name_from(&mut s.event, recent, true, owns);
            if !s.told {
                if !s.event.flow.is_empty() || s.waited >= NAME_WAIT {
                    s.told = true;
                    told.push(Told::Started(s.event.clone()));
                } else {
                    s.waited += 1;
                }
            }
        }
        told
    }
}

impl Services {
    /// The event flows' frame: the watch set from the running mods' listeners, then `eventStarted`, `eventEnded` and
    /// `flowStep` fired.
    pub(crate) fn event_flows_step(&mut self, main: &MainThread, scripts: &mut dyn ScriptHost) {
        let listens = |ev| self.heard(scripts, ev, Permission::StateRead);
        let steps = listens(EventId::GameFlowStep) && self.feature_by_name("game.flowStep");
        let events = (listens(EventId::GameEventStarted) || listens(EventId::GameEventEnded))
            && self.feature_by_name("game.eventStarted");
        // (steps are watched for the events too: an event whose context cannot be read is named by its first step)
        let watch = steps || (events && self.feature_by_name("game.flowStep"));
        if watch != self.game.flows.watch_on() {
            self.game.flows.watch(watch);
        }
        let taken = if watch { self.game.flows.take() } else { Vec::new() };
        let frame = self.frame_no();
        if events {
            let now = self.game.flows.playing();
            let flows = &self.game.flows;
            let owns = |event: &Playing, context| flows.context_names(event, context);
            let told = self.game_events.borrow_mut().event_watch.step(now, &taken, &owns);
            for t in told {
                let (id, p) = match t {
                    Told::Started(p) => (EventId::GameEventStarted, p),
                    Told::Ended(p) => (EventId::GameEventEnded, p),
                };
                let e = EventPlaying { frame, flow: p.flow, entry: p.entry };
                scripts.fire(main, self, id as u16, &e.to_value(), None);
            }
        } else {
            self.game_events.borrow_mut().event_watch.reset();
        }
        if !steps {
            return;
        }
        for s in taken {
            let params: serde_json::Map<String, serde_json::Value> =
                s.params.into_iter().map(|(n, p)| (n, param(p))).collect();
            // (bounded by the game side: 64 parameters, 16 items an array, 255 bytes a text)
            let Ok(params) = Json::tree(serde_json::Value::Object(params)) else { continue };
            let p = FlowStep {
                frame,
                flow: s.flow,
                event: s.event,
                kind: match s.kind {
                    Kind::Action => FlowStepKind::Action,
                    Kind::Query => FlowStepKind::Query,
                },
                actor: s.actor,
                actor_sub: s.actor_sub,
                name: s.name,
                params,
                answer: s.answer.map(i64::from),
            };
            scripts.fire(main, self, EventId::GameFlowStep as u16, &p.to_value(), None);
        }
    }
}

/// A flow step's parameter as a mod sees it.
fn param(p: Param) -> serde_json::Value {
    use serde_json::Value as J;
    let num = |x: f32| serde_json::Number::from_f64(f64::from(x)).map_or(J::Null, J::Number);
    match p {
        Param::Int(v) => J::from(v),
        Param::Bool(v) => J::Bool(v),
        Param::Float(v) => num(v),
        Param::Text(v) => J::String(v),
        Param::Ints(v) => J::Array(v.into_iter().map(J::from).collect()),
        Param::Bools(v) => J::Array(v.into_iter().map(J::Bool).collect()),
        Param::Floats(v) => J::Array(v.into_iter().map(num).collect()),
        Param::Texts(v) => J::Array(v.into_iter().map(J::String).collect()),
        Param::Other(_) => J::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: u64, flow: &str) -> Playing {
        Playing { id, flow: flow.to_owned(), entry: String::new() }
    }

    fn step(context: u64, flow: &str) -> Step {
        Step {
            context,
            flow: flow.to_owned(),
            event: String::new(),
            kind: Kind::Action,
            actor: String::new(),
            actor_sub: String::new(),
            name: String::new(),
            params: Vec::new(),
            answer: None,
        }
    }

    /// Event `id` owns the contexts from `id * 100` to `id * 100 + 9`, which tell no names.
    fn owns(event: &Playing, context: u64) -> Option<(String, String)> {
        (context / 100 == event.id).then(Default::default)
    }

    /// A watch whose baseline saw no event.
    fn watch() -> EventWatch {
        let mut w = EventWatch::default();
        assert!(w.step(None, &[], &owns).is_empty());
        w
    }

    #[test]
    fn only_the_events_own_step_names_it() {
        let mut w = watch();
        // (an actor's own flow, then the event before this one's, in the conversation's first frame)
        assert!(w.step(Some(event(2, "")), &[step(5, "Npc_Idle"), step(105, "Gone")], &owns).is_empty());
        assert_eq!(w.step(Some(event(2, "")), &[step(205, "Npc_Talk")], &owns), [Told::Started(event(2, "Npc_Talk"))]);
        assert_eq!(w.step(None, &[], &owns), [Told::Ended(event(2, "Npc_Talk"))]);
    }

    #[test]
    fn an_unnamed_event_that_goes_before_its_name_is_told() {
        let mut w = watch();
        assert!(w.step(Some(event(1, "")), &[], &owns).is_empty());
        assert_eq!(w.step(None, &[], &owns), [Told::Started(event(1, "")), Told::Ended(event(1, ""))]);
        // (replaced while unnamed, its last step in the same frame; the next unnamed one waits its own second)
        for _ in 0..NAME_WAIT - 1 {
            assert!(w.step(Some(event(2, "")), &[], &owns).is_empty());
        }
        assert_eq!(
            w.step(Some(event(3, "")), &[step(201, "Last")], &owns),
            [Told::Started(event(2, "Last")), Told::Ended(event(2, "Last"))]
        );
        for _ in 0..NAME_WAIT - 1 {
            assert!(w.step(Some(event(3, "")), &[], &owns).is_empty());
        }
        assert_eq!(w.step(Some(event(3, "")), &[], &owns), [Told::Started(event(3, ""))]);
    }

    #[test]
    fn the_contexts_names_come_before_a_steps_and_what_was_told_stays() {
        let mut w = watch();
        assert!(w.step(Some(event(1, "")), &[], &owns).is_empty());
        let named = Playing { entry: "Start".to_owned(), ..event(1, "Root") };
        assert_eq!(w.step(Some(named.clone()), &[step(100, "Common")], &owns), [Told::Started(named.clone())]);
        assert!(w.step(Some(event(1, "Other")), &[], &owns).is_empty());
        assert_eq!(w.step(None, &[], &owns), [Told::Ended(named)]);
    }

    #[test]
    fn the_events_context_names_it_over_the_steps_subflow() {
        let mut w = watch();
        let context = |_: &Playing, _: u64| Some(("Root".to_owned(), "Start".to_owned()));
        let named = Playing { entry: "Start".to_owned(), ..event(1, "Root") };
        assert!(w.step(Some(event(1, "")), &[], &context).is_empty());
        assert_eq!(w.step(Some(event(1, "")), &[step(100, "Common")], &context), [Told::Started(named)]);
    }

    #[test]
    fn steps_taken_before_the_event_is_seen_name_it() {
        let mut w = watch();
        assert!(w.step(None, &[step(100, "Boot")], &owns).is_empty());
        assert!(w.step(None, &[], &owns).is_empty());
        assert_eq!(w.step(Some(event(1, "")), &[], &owns), [Told::Started(event(1, "Boot"))]);
        // (ended: its context's steps do not name an event after it)
        assert_eq!(w.step(None, &[], &owns), [Told::Ended(event(1, "Boot"))]);
        assert!(w.step(Some(event(1, "")), &[], &owns).is_empty());
    }

    #[test]
    fn an_ended_events_last_step_names_no_later_event() {
        let mut w = watch();
        assert_eq!(w.step(Some(event(1, "Boot")), &[], &owns), [Told::Started(event(1, "Boot"))]);
        assert_eq!(w.step(None, &[step(100, "Boot")], &owns), [Told::Ended(event(1, "Boot"))]);
        assert!(w.step(Some(event(1, "")), &[], &owns).is_empty());
        // (and one that no longer holds its context when it ends: it stepped while that event played)
        assert_eq!(w.step(None, &[], &owns), [Told::Started(event(1, "")), Told::Ended(event(1, ""))]);
        assert_eq!(w.step(Some(event(2, "Dm")), &[step(200, "Dm")], &owns), [Told::Started(event(2, "Dm"))]);
        let none = |_: &Playing, _: u64| None;
        assert_eq!(w.step(None, &[], &none), [Told::Ended(event(2, "Dm"))]);
        assert!(w.step(Some(event(2, "")), &[], &owns).is_empty());
    }

    #[test]
    fn an_event_playing_before_the_listener_has_no_start() {
        let mut w = EventWatch::default();
        assert!(w.step(Some(event(1, "Dm")), &[], &owns).is_empty());
        assert_eq!(
            w.step(Some(event(2, "Next")), &[], &owns),
            [Told::Ended(event(1, "Dm")), Told::Started(event(2, "Next"))]
        );
        w.reset();
        assert!(w.step(Some(event(3, "Dm")), &[], &owns).is_empty());
    }
}
