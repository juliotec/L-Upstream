//! Drag to scroll, for a pointer that touches ([`flag::TOUCH`]: the headset's laser, never the mouse). A press over a page,
//! whether it has anything to scroll or fits whole, is held back until it is known what it is: let go where it went down, it
//! is a click there; pulled up or down, it scrolls what there is to scroll, the page following the pointer, and presses
//! nothing; pulled sideways from a slider, it is the slider's. What takes a press at once keeps it: a scrollbar, a
//! reorderable item's handle, a Compare, a Canvas that hears the pointer, a window's frame, whatever is outside the page.

use super::{Core, inside};
use crate::input::{Input, button, flag};
use crate::ops::{Kind, want};
use crate::paint;
use crate::scroll::{FRICTION, PRECISE_GLIDE, REST_GLIDE, ScrollMotion};
use crate::widgets::{Key, POPUP_ROW};

/// How far a press may stray and still be a click, target px: more than a hand's jerk as it pulls the trigger (as the
/// laser's own wake, `headset_panel.h` `kWake`).
const STRAY: f32 = 24.0;

/// What a pull scrolls.
#[derive(Debug, Clone, Copy, PartialEq)]
enum View {
    /// A Scroll or a List.
    Page(Key),
    /// The open dropdown's list, by its Choice.
    Dropdown(Key),
}

/// What a held press does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    /// Nothing yet: it has not strayed.
    Waits,
    /// It scrolls: where the pointer last was, and the speed it leaves the page with (virtual px a second).
    Scrolls { y: f32, vel: f32 },
    /// It strayed and scrolls nothing: no click.
    Nothing,
}

/// A press held back since it went down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Touch {
    view: View,
    from: [f32; 2],
    /// The control it went down on.
    over: Option<Key>,
    /// It stopped the page's glide: it scrolls, or does nothing.
    stops: bool,
    does: Does,
}

impl Core {
    /// The input as the page is to have it, none for `inp` as it is: a touching pointer's press held back, given or left out.
    pub(super) fn touch_input(&mut self, inp: &Input) -> Option<Input> {
        let mut held = self.touch.take();
        if !inp.has(flag::TOUCH) {
            return None;
        }
        let [presses, ends, down] = [inp.pressed, inp.released, inp.buttons].map(|b| b & button::LEFT != 0);
        if !inp.has(flag::POINTER_IN) {
            // (the controller gone in the press: let go, and no click, though it was pulled since the last present)
            if ends {
                self.press = None;
            }
            return (presses || down).then(|| Input {
                pressed: inp.pressed & !button::LEFT,
                buttons: inp.buttons & !button::LEFT,
                ..inp.clone()
            });
        }
        let p = inp.pointer;
        let mut out = Input { wheel: [0.0; 2], ..inp.clone() };
        out.pressed &= !button::LEFT;
        out.buttons &= !button::LEFT;
        if presses {
            self.set_ring(false);
            let (view, over) = self.touched(p)?;
            let stops = self.touch_glides(view);
            self.touch_glide(view, 0.0);
            // (a tap between two presents is a click where it is)
            if ends && !down {
                out.released &= !button::LEFT;
                return stops.then_some(out);
            }
            self.touch = Some(Touch { view, from: p, over, stops, does: Does::Waits });
            return Some(out);
        }
        let mut t = held.take().filter(|_| down || ends)?;
        out.released &= !button::LEFT;
        let by = [p[0] - t.from[0], p[1] - t.from[1]];
        let strayed = by[0].hypot(by[1]);
        if t.does == Does::Waits && strayed > STRAY {
            if by[1].abs() > by[0].abs() {
                // (from where it strayed: the page does not jump by the way there)
                t.does = Does::Scrolls { y: t.from[1] + by[1] * STRAY / strayed, vel: 0.0 };
            } else if let Some(slider) = t
                .over
                .filter(|_| !t.stops && self.touch_still_over(&t))
                .and_then(|k| self.hit(k))
                .filter(|h| h.kind == Kind::Slider)
            {
                let ends_at = [slider.visible[0], slider.visible[2] - 1.0];
                out.pressed |= button::LEFT;
                out.pointer = t.from;
                if ends {
                    out.released |= button::LEFT;
                    // (its press and its release in one: on it still, at its end)
                    out.pointer[0] = p[0].min(ends_at[1]).max(ends_at[0]);
                } else {
                    out.buttons |= button::LEFT;
                }
                return Some(out);
            } else {
                t.does = Does::Nothing;
            }
        }
        match &mut t.does {
            Does::Waits => {
                out.pointer = t.from;
                if ends && !t.stops && self.touch_still_over(&t) {
                    out.pressed |= button::LEFT;
                    out.released |= button::LEFT;
                }
            }
            Does::Scrolls { y, vel } => {
                let up = *y - p[1];
                *y = p[1];
                match self.touch_scroll(t.view, up) {
                    Some(speed) => *vel = 0.5 * *vel + 0.5 * PRECISE_GLIDE * speed,
                    None => t.does = Does::Nothing,
                }
            }
            Does::Nothing => {}
        }
        if !ends {
            self.touch = Some(t);
        } else if let Does::Scrolls { vel, .. } = t.does {
            self.touch_glide(t.view, vel);
        }
        Some(out)
    }

    /// The control a touch is held on, until it is no click any more: it looks pressed.
    pub(super) fn touch_pressed(&self) -> Option<Key> {
        self.touch.filter(|t| t.does == Does::Waits && !t.stops && matches!(t.view, View::Page(_))).and_then(|t| t.over)
    }

    /// What a press at `p` would scroll, and the control under it; none when the press is to act at once.
    fn touched(&self, p: [f32; 2]) -> Option<(View, Option<Key>)> {
        if self.pause_body.is_some() || self.widgets.listening.is_some() {
            return None;
        }
        if let Some(pop) = self.widgets.popup {
            let (r, _) = self.popup_at()?;
            let hit = self.popup_hit_at().filter(|_| self.popup_exposed(pop.key, self.window_at(p), p))?;
            let s = self.scale_of(pop.key);
            let bar = self.dropdown_most() > 1.0 && inside(paint::scrollbar_track(r, s), p);
            return (inside(hit, p) && !bar).then_some((View::Dropdown(pop.key), Some(pop.key)));
        }
        let w = self.window_at(p)?;
        if self.hosted.is_none_or(|h| h.0 != w) {
            let f = self.window_frame(w)?;
            let g = super::GRIP * self.scale_of(w);
            if (self.has_title_bar(w) && inside(self.title_bar(w)?, p))
                || (self.has_grip(w) && inside([f[2] - g, f[3] - g, f[2], f[3]], p))
            {
                return None;
            }
        }
        if self.scrollbar_at(w, p).is_some() {
            return None;
        }
        let over = self.top_hit(w, p, &paint::Hit::pointer_target);
        if over.as_ref().is_some_and(|h| {
            self.reorder_handle(h)
                || h.kind == Kind::Compare
                || (h.kind == Kind::Canvas && h.props.want & want::POINTER != 0)
        }) {
            return None;
        }
        let k = self.wheel_view(self.scroll_at(w, p, |k, _| Some(k))?);
        self.scroll_extent(k)?;
        Some((View::Page(k), over.map(|h| (h.serial, h.id))))
    }

    /// Whether what a held press went down on is still there: a page changed meanwhile takes no click meant for the last.
    fn touch_still_over(&self, t: &Touch) -> bool {
        match t.view {
            View::Dropdown(k) => self.widgets.popup.is_some_and(|pop| pop.key == k),
            View::Page(k) => {
                let now = self.window_at(t.from).and_then(|w| self.top_hit(w, t.from, &paint::Hit::pointer_target));
                self.widgets.popup.is_none()
                    && self.scroll_extent(k).is_some()
                    && now.map(|h| (h.serial, h.id)) == t.over
            }
        }
    }

    /// The most the open dropdown's list scrolls, virtual px.
    fn dropdown_most(&self) -> f32 {
        let (Some(pop), Some((r, _))) = (self.widgets.popup, self.popup_at()) else { return 0.0 };
        #[allow(clippy::cast_precision_loss)]
        let all = self.hit(pop.key).map_or(0, |h| h.props.options.len()) as f32 * POPUP_ROW;
        (all - (r[3] - r[1]) / self.scale_of(pop.key)).max(0.0)
    }

    /// `view` scrolled `up` target px with the pointer, no further than its ends: its speed, virtual px a second; none
    /// when it is gone.
    fn touch_scroll(&mut self, view: View, up: f32) -> Option<f32> {
        let (View::Page(k) | View::Dropdown(k)) = view;
        let by = up / self.scale_of(k);
        let (was, now) = match view {
            View::Page(_) => {
                self.scroll_extent(k)?;
                let was = self.scroll_now(k);
                let now = (was + by).clamp(0.0, self.scroll_most(k));
                self.widgets.easing.remove(&k);
                self.widgets.scroll.entry(k).or_insert([0.0; 2])[1] = now;
                self.follow_note(k, now);
                (was, now)
            }
            View::Dropdown(_) => {
                let most = self.dropdown_most();
                let pop = self.widgets.popup.as_mut().filter(|pop| pop.key == k)?;
                let was = pop.scroll;
                pop.scroll = (was + by).clamp(0.0, most);
                pop.motion = ScrollMotion::default();
                (was, pop.scroll)
            }
        };
        self.repaint_root_of(k);
        Some((now - was) / self.last_dt.max(1.0 / 240.0))
    }

    /// Whether `view` glides, let go by a touch or by the stick: not a row's way into view.
    fn touch_glides(&self, view: View) -> bool {
        let m = match view {
            View::Page(k) => self.widgets.easing.get(&k).copied(),
            View::Dropdown(_) => self.widgets.popup.map(|pop| pop.motion),
        };
        m.is_some_and(|m| m.target.is_none() && m.vel.abs() / FRICTION >= REST_GLIDE)
    }

    /// `view` let go at `vel`: it glides on, or stops where it is.
    fn touch_glide(&mut self, view: View, vel: f32) {
        let m = ScrollMotion { vel, target: None, omega: 0.0 };
        let glides = vel.abs() / FRICTION >= REST_GLIDE;
        match view {
            View::Page(k) if glides => {
                self.widgets.easing.insert(k, m);
                self.repaint_root_of(k);
                let to = m.rest(self.scroll_now(k)).clamp(0.0, self.scroll_most(k));
                self.follow_note(k, to);
            }
            View::Page(k) => {
                self.widgets.easing.remove(&k);
            }
            View::Dropdown(k) => {
                let most = self.dropdown_most();
                if let Some(pop) = self.widgets.popup.as_mut().filter(|pop| pop.key == k) {
                    pop.most = most;
                    pop.motion = if glides { m } else { ScrollMotion::default() };
                }
                self.repaint_root_of(k);
            }
        }
    }
}
