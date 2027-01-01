//! `longshot/rules` (rules.c): data rules (spec 8.2). A rule is a value the mod gives once; the service keeps every
//! running mod's rules and, at the frame's rules point after `update`, makes each changed kind into one table game-core
//! publishes, which the game applies on its own threads. No script runs where a rule applies.
//!
//! Kinds: the damage taken and dealt and the actors' life (one table), what placements and events give
//! (`rules.rewards`, under the shared claim `items.rewards`), skipped events, what shops ask (`rules.prices`, under the
//! shared claim `items.prices`), the heal, fall and rupee scales, bottle contents, grapple bounces and reach, and field responses. A table is the
//! running mods' rules in load order, then the order each mod added them. While no rule of a kind was ever set nothing
//! of it is published (its sites cost one load); when its last rule goes its table is taken back.
//!
//! Rewards and prices: several mods may add them at once (a campaign's chests, its minigames' prizes, its shops), each
//! place one mod's. A reward or a price at a place another running mod's rule already has (the same placement, the
//! same event's give, the same offers) is refused with `ClaimError` naming both; a mod's own later rule for a place
//! wins as before. So no two mods' rules ever tie, and the table does not hang on the load order. A mod that declares
//! the claim in its manifest (a randomizer) holds it alone.
//!
//! Every rule is a live effect in the journal: a stopped mod's are removed and the tables made again.

use std::cell::RefCell;
use std::rc::Rc;

use game_sites::MainThread;

use api::bindings::{
    ActorLifeRule, BottleRule, DamageRule, DamageRulesApi, DamageRulesBinding, DamageSourceKind, GrappleBouncesRule,
    HandleType, Permission, PriceRule, RewardRule, RulesActorLifeApi, RulesApi, RulesBottlesApi, RulesFallsApi,
    RulesGrappleBouncesApi, RulesHealsApi, RulesPricesApi, RulesRewardsApi, RulesRupeesApi, RulesSkipsApi,
    RulesSongResponseApi, RupeeRule, ScaleRule, SkipRule, Song, SongResponseRule, SongResponseStart,
};
use api::call::{CallCx, ModId};
use api::error::{ApiError, ApiResult, ErrorClass};
use api::journal::LiveKey;
use api::value::Handle;

use game_core::flags::{location_id, placement_id};
use game_core::rewards::{Bottle, Gift, ItemName, MapName, Price, Reward};
use game_core::rules::{LifeRule, ScaleKind, Side, SourceKind};

use api::services::{GameService, Services, slots::Slots};

/// Life rules (damage taken, dealt, actor life), every mod's together.
pub const RULES_MAX: usize = 1024;
/// Life rules of one mod.
pub const RULES_PER_MOD: usize = 512;
/// The most a scale, an add, a min or a max of a life rule may be.
pub const RULE_LIMIT: i64 = 1000;
/// An actor type's name, at most this many bytes.
pub const TYPE_MAX: usize = 63;
/// Skipped events of one mod.
pub const SKIPS_PER_MOD: usize = 256;
/// Heal, fall and rupee rules, every mod's together.
pub const SCALES_MAX: usize = 256;
/// Of one mod.
pub const SCALES_PER_MOD: usize = 256;
/// Bottle rules of one mod.
pub const BOTTLES_PER_MOD: usize = 256;
/// Limit per grapple rule kind across all mods. Each mod can hold a separate handle per tool.
const GRAPPLES_MAX: usize = 256;
const RESPONSES_MAX: usize = 256;

const REWARD_CLAIM: &str = "items.rewards";
const PRICE_CLAIM: &str = "items.prices";

/// A rule's kind, which table it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Life,
    Reward,
    Skip,
    Price,
    Scale(ScaleKind),
    Bottle,
    Grapple,
    Reach,
    Response,
}

#[derive(Debug, Clone)]
enum Rule {
    Life(LifeRule),
    Reward(Reward),
    Gift(Gift),
    Skip(String),
    Price { price: Price, has_map: bool },
    Scale(ScaleKind, game_core::rules::ScaleRule),
    Bottle(Bottle),
    Grapple(game_core::grapple::Tools, Option<String>),
    Reach(game_core::grapple::reach::Reach),
    Response(Song),
}

impl Rule {
    fn kind(&self) -> Kind {
        match self {
            Rule::Life(_) => Kind::Life,
            Rule::Reward(_) | Rule::Gift(_) => Kind::Reward,
            Rule::Skip(_) => Kind::Skip,
            Rule::Price { .. } => Kind::Price,
            Rule::Scale(k, _) => Kind::Scale(*k),
            Rule::Bottle(_) => Kind::Bottle,
            Rule::Grapple(..) => Kind::Grapple,
            Rule::Reach(_) => Kind::Reach,
            Rule::Response(_) => Kind::Response,
        }
    }

    /// Whether `other` is a rule for the same place: the same placement, the same event's give (its item, map and
    /// giver), the same offers (their item, map and shopkeeper). Two mods' rules never share one.
    fn same_place(&self, other: &Rule) -> bool {
        match (self, other) {
            (Rule::Reward(a), Rule::Reward(b)) => a.id == b.id,
            (Rule::Gift(a), Rule::Gift(b)) => a.gives == b.gives && a.map == b.map && a.giver == b.giver,
            (Rule::Price { price: a, .. }, Rule::Price { price: b, .. }) => {
                a.item == b.item && a.map == b.map && a.giver == b.giver
            }
            _ => false,
        }
    }

    fn needs_map(&self) -> bool {
        match self {
            Rule::Life(l) => l.has_map,
            Rule::Price { has_map, .. } => *has_map,
            _ => false,
        }
    }
}

/// What an add asks of the rules there are ([`Kept::tally`]).
#[derive(Default)]
struct Tally {
    mine: usize,
    all: usize,
    gifts: usize,
    other: Option<ModId>,
}

struct Entry {
    rule: Rule,
    order: u64,
    live: LiveKey,
}

/// The service (a clone is the same one).
#[derive(Clone, Default)]
pub struct Rules(Rc<RefCell<Kept>>);

/// The rules of every running mod, and which kinds' tables to make again.
struct Kept {
    rules: Slots<Entry>,
    added: u64,
    dirty: Vec<Kind>,
    adventure_skips: &'static [&'static str],
    published: Vec<Kind>,
    gifts_published: bool,
    map_published: bool,
    /// The last map read out of a load: the one a load leaves.
    map_before: Option<String>,
    rewards_told: u32,
    /// The game's actors ([`game_core::songs::actor_names`]), read at the first placement reward: `Some(None)` when
    /// there was no table to read.
    actors: Option<Option<Rc<Vec<Vec<u8>>>>>,
}

impl Default for Kept {
    fn default() -> Self {
        let cap = RULES_MAX
            + game_core::layout::rewards::REWARDS_MAX
            + game_core::layout::skips::SKIPS_MAX
            + game_core::layout::rewards::PRICES_MAX
            + SCALES_MAX
            + GRAPPLES_MAX
            + RESPONSES_MAX
            + game_core::layout::rewards::BOTTLES_MAX;
        Self {
            rules: Slots::new(HandleType::Rule, cap),
            added: 0,
            dirty: Vec::new(),
            adventure_skips: &[],
            published: Vec::new(),
            gifts_published: false,
            map_published: false,
            map_before: None,
            rewards_told: 0,
            actors: None,
        }
    }
}

impl Kept {
    fn count(&self, owner: &ModId, kind: Kind) -> usize {
        self.rules.iter().filter(|(_, o, e)| *o == owner && e.rule.kind() == kind).count()
    }

    fn count_all(&self, kind: Kind) -> usize {
        self.rules.iter().filter(|(_, _, e)| e.rule.kind() == kind).count()
    }

    /// What an add of `owner`'s `rule` asks of the rules there are, in one pass: `owner`'s of its kind, every mod's of
    /// its kind, the event gives, and (`clash`) another mod with a rule for the same place.
    fn tally(&self, owner: &ModId, rule: &Rule, clash: bool) -> Tally {
        let kind = rule.kind();
        let mut t = Tally::default();
        for (_, o, e) in self.rules.iter() {
            if matches!(e.rule, Rule::Gift(_)) {
                t.gifts += 1;
            }
            if e.rule.kind() != kind {
                continue;
            }
            t.all += 1;
            if o == owner {
                t.mine += 1;
            } else if clash && t.other.is_none() && e.rule.same_place(rule) {
                t.other = Some(o.clone());
            }
        }
        t
    }

    fn mark(&mut self, kind: Kind) {
        if !self.dirty.contains(&kind) {
            self.dirty.push(kind);
        }
    }
}

/// An actor type's name: a word of letters, digits and _, as the game names its actors.
fn word_ok(s: &str, cap: usize) -> bool {
    !s.is_empty() && s.len() <= cap && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// Why a placement's reward of `item` is refused: the game's actor table has no such actor (`known`, the table's
/// keys in byte order; `None`: no table, nothing refused). A chest given an item the game cannot make has nothing in
/// it, and stays shut. A dungeon's item by Longshot's name (`Item_Dungeon_SmallKey_ForestTemple`) is the game's own
/// item of its kind to the chest (`Item_Dungeon_SmallKey`), counted for the dungeon it names when given.
fn reward_item_refused(known: Option<&[Vec<u8>]>, item: &str) -> Option<ApiError> {
    let actor = match game_core::items::dungeon_kind(item) {
        Some(kind) => kind.actor(),
        None => item,
    };
    if known?.binary_search_by(|k| k.as_slice().cmp(actor.as_bytes())).is_ok() {
        return None;
    }
    let why = if actor != item {
        format!(
            "{item:?} is a dungeon's item, which a chest makes as the game's own {actor}, and this game has no actor of \
             that name (its actor table, the mods' own items with it)"
        )
    } else if item.starts_with("Item_Dungeon_") {
        format!(
            "{item:?} is no item of the game's, nor a dungeon's item by Longshot's name \
             (Item_Dungeon_<Map|Compass|BossKey|SmallKey>_<dungeon>, as Item_Dungeon_SmallKey_ForestTemple)"
        )
    } else {
        format!(
            "{item:?} is not an actor of this game (its actor table) nor one a mod's content declared: a chest could not make it"
        )
    };
    Some(arg(why))
}

/// Why a reward of a dungeon's item by Longshot's name is refused: the player's game has no flag of that dungeon's
/// (`known`, [`game_core::items::dungeon_known`]; `None`: no such name, or no game data yet to ask, nothing refused).
fn dungeon_name_refused(item: &str, known: Option<bool>) -> Option<ApiError> {
    (known == Some(false)).then(|| {
        arg(format!(
            "{item:?} names a dungeon this game has no flags of (its DungeonInfo.<dungeon>): no dungeon could count it"
        ))
    })
}

fn item_ok(s: &str) -> bool {
    !s.is_empty() && s.len() < game_core::layout::rewards::ITEM_CAP && game_core::items::name_ok(s)
}

fn arg(m: impl Into<String>) -> ApiError {
    ApiError::argument(m)
}

/// The scale, add, min and max of a life rule checked into `g`; `lo`: the least min and max.
fn life_amounts(
    g: &mut LifeRule,
    scale: Option<f64>,
    add: Option<i64>,
    min: Option<i64>,
    max: Option<i64>,
    lo: i64,
) -> ApiResult<()> {
    if let Some(s) = scale {
        if !(0.0..=RULE_LIMIT as f64).contains(&s) {
            return Err(arg(format!("a rule's scale is 0 to {RULE_LIMIT}, not {s}")));
        }
        g.has_scale = true;
        g.scale = s;
    }
    if let Some(a) = add {
        if !(-RULE_LIMIT..=RULE_LIMIT).contains(&a) {
            return Err(arg(format!("a rule's add is -{RULE_LIMIT} to {RULE_LIMIT}, not {a}")));
        }
        g.has_add = true;
        g.add = a as i32;
    }
    if let Some(m) = min {
        if !(lo..=RULE_LIMIT).contains(&m) {
            return Err(arg(format!("a rule's min is {lo} to {RULE_LIMIT}, not {m}")));
        }
        g.has_min = true;
        g.min = m as i32;
    }
    if let Some(m) = max {
        if !(lo..=RULE_LIMIT).contains(&m) {
            return Err(arg(format!("a rule's max is {lo} to {RULE_LIMIT}, not {m}")));
        }
        g.has_max = true;
        g.max = m as i32;
    }
    Ok(())
}

fn hash(s: &str) -> u32 {
    game_core::flags::hash(s.as_bytes())
}

impl Rules {
    /// A rule kept for the calling mod: its handle. `per_mod`: the most of this kind a mod holds (`None`: no limit
    /// of its own), `all`: the most of every mod's. `claim`: the shared claim of its kind, and its place in words for
    /// a refusal; another running mod's rule at that place refuses it.
    fn rule_add(
        &self,
        services: &Services,
        cx: &CallCx<'_>,
        rule: Rule,
        per_mod: Option<(usize, &str)>,
        all: (usize, &str),
        claim: Option<(&str, &str)>,
    ) -> ApiResult<Handle> {
        let main = cx.main()?;
        let id = cx.mod_id.clone();
        let kind = rule.kind();
        let what = if kind == Kind::Price { "price" } else { "reward" };
        // (one pass over every mod's rules for what an add asks of them: a batch of adds is as many passes)
        let tally = self.0.borrow().tally(&id, &rule, claim.is_some());
        if let Some((c, place)) = claim {
            // (a claim another mod declares is kept for it: no more places for the mods that share it, nor a new one)
            let declarer = services.claims.borrow().declarer(c, id.as_str()).map(str::to_owned);
            if let Some(who) = declarer {
                services.claims.borrow_mut().refuse(id.as_str(), format!("Refused the claim {c}: {who} declares it."));
                host_sys::log::warn(&format!(
                    "script runtime: {id} asked for a {what} at {place}, but {who} declares the claim {c}: refused"
                ));
                return Err(ApiError::new(ErrorClass::Claim, format!("{who} holds the claim {c}"))
                    .with_field(0, c)
                    .with_field(1, who.as_str()));
            }
            // (a clash: told before the room, so the mod and the Mods tab know whose place it is)
            if let Some(who) = tally.other {
                services
                    .claims
                    .borrow_mut()
                    .refuse(id.as_str(), format!("Refused a {what} at {place}: {who} has one there."));
                host_sys::log::warn(&format!(
                    "script runtime: {id} asked for a {what} at {place}, where {who} has one: refused (one mod a place)"
                ));
                return Err(ApiError::new(
                    ErrorClass::Claim,
                    format!("{id}'s {what} at {place} is refused: {who} has one there (one mod a place)"),
                )
                .with_field(0, c)
                .with_field(1, who.as_str()));
            }
        }
        let first = {
            if let Some((n, why)) = per_mod
                && tally.mine >= n
            {
                return Err(ApiError::limit(why.to_owned()));
            }
            if tally.all >= all.0 {
                return Err(ApiError::limit(all.1.to_owned()));
            }
            // (the game's table of event gives is smaller than the rewards': a give past it is refused here, never
            // taken and left out of the table)
            let gifts_max = game_core::layout::rewards::GIFTS_MAX;
            if matches!(rule, Rule::Gift(_)) && tally.gifts >= gifts_max {
                return Err(ApiError::limit(format!(
                    "no room for another event's give now (the mods together have {gifts_max})"
                )));
            }
            tally.mine == 0
        };
        // (the mod's first of a claimed kind: the claim, once)
        if first && let Some((c, _)) = claim {
            services.claims.borrow_mut().take_shared(main, id.as_str(), c)?;
        }
        let live = services.live_key();
        let h = {
            let mut r = self.0.borrow_mut();
            r.added += 1;
            let order = r.added;
            let h = r.rules.insert(&id, Entry { rule, order, live });
            if h.is_some() {
                r.mark(kind);
            }
            h
        };
        let Some(h) = h else {
            if first && let Some((c, _)) = claim {
                services.claims.borrow_mut().release(main, id.as_str(), c);
            }
            return Err(ApiError::limit("no room for another rule now"));
        };
        let (rules, owner) = (self.clone(), id.clone());
        services.live_hold(main, &id, live, format!("a rule ({kind:?})"), move |s, main| {
            rules.rule_drop(s, main, &owner, h);
        });
        Ok(h)
    }

    /// The game's actors, read once (at the first placement reward, the mods' content in the RomFS by then); `None`
    /// when there is no table to read, or the RomFS is not ready (read again at the next).
    fn game_actors(&self) -> Option<Rc<Vec<Vec<u8>>>> {
        if let Some(a) = &self.0.borrow().actors {
            return a.clone();
        }
        if !host_sys::romfs::ready() {
            return None;
        }
        let t0 = host_sys::time::now_ns();
        let a = game_core::songs::actor_names().map(Rc::new);
        host_sys::log::info(&format!(
            "script runtime: rewards: the game's actors read for the rewards' items ({}, {:.1} ms)",
            a.as_ref().map_or_else(|| "no table".to_owned(), |a| format!("{} actors", a.len())),
            (host_sys::time::now_ns() - t0) as f64 / 1e6
        ));
        self.0.borrow_mut().actors = Some(a.clone());
        a
    }

    fn drop_control_rules(&self, services: &Services, main: &MainThread, owner: &str) -> bool {
        let handles: Vec<_> = self
            .0
            .borrow()
            .rules
            .iter()
            .filter(|(_, id, entry)| {
                id.as_str() == owner && matches!(entry.rule.kind(), Kind::Grapple | Kind::Reach | Kind::Response)
            })
            .map(|(h, _, _)| h)
            .collect();
        let mut removed = false;
        for handle in handles {
            removed |= services.live_end(self.rule_drop(services, main, &ModId::new(owner), handle));
        }
        removed
    }

    fn response_songs(rules: &[Rule]) -> u16 {
        rules.iter().fold(0, |mask, rule| match rule {
            Rule::Response(song) => mask | (1 << *song as u8),
            _ => mask,
        })
    }

    fn grapple_reach(rules: &[Rule]) -> game_core::grapple::reach::Reach {
        let mut reach = game_core::grapple::reach::Reach::default();
        for rule in rules {
            if let Rule::Reach(request) = rule {
                reach.include(*request);
            }
        }
        reach
    }

    fn grapple_tools(rules: &[Rule]) -> game_core::grapple::Selection {
        let mut tools = game_core::grapple::Selection::default();
        for rule in rules {
            if let Rule::Grapple(selection, name) = rule {
                tools.include(*selection, name.as_deref());
            }
        }
        tools
    }

    /// A rule taken out: its live key; the kind's claim given back with its last.
    fn rule_drop(&self, services: &Services, main: &MainThread, id: &ModId, h: Handle) -> Option<LiveKey> {
        let (kind, live, last) = {
            let mut r = self.0.borrow_mut();
            let e = r.rules.remove(id, h)?;
            let kind = e.rule.kind();
            r.mark(kind);
            (kind, e.live, r.count(id, kind) == 0)
        };
        let claim = match kind {
            Kind::Reward => Some(REWARD_CLAIM),
            Kind::Price => Some(PRICE_CLAIM),
            _ => None,
        };
        if last && let Some(c) = claim {
            services.claims.borrow_mut().release(main, id.as_str(), c);
        }
        Some(live)
    }

    /// The rules of a kind, running mods in load order, each mod's in the order added.
    fn rules_of(&self, services: &Services, kind: Kind) -> Vec<Rule> {
        let order = Rc::clone(&services.load_order.borrow());
        let r = self.0.borrow();
        let mut out = Vec::new();
        if kind == Kind::Skip {
            // (the opening goes first, even when the script rules fill the table)
            out.extend(r.adventure_skips.iter().map(|n| Rule::Skip((*n).to_owned())));
        }
        for id in order.iter() {
            let mut mine: Vec<&Entry> =
                r.rules.iter().filter(|(_, o, e)| *o == id && e.rule.kind() == kind).map(|(_, _, e)| e).collect();
            mine.sort_by_key(|e| e.order);
            out.extend(mine.into_iter().map(|e| e.rule.clone()));
        }
        out
    }

    /// The frame's end: each changed kind's table made and published; the host's map for the rules
    /// that name one.
    fn publish(&self, services: &Services, main: &MainThread) {
        {
            let mut r = self.0.borrow_mut();
            let skips = services.adventure_skips();
            if r.adventure_skips != skips {
                r.adventure_skips = skips;
                r.mark(Kind::Skip);
            }
            if r.published.contains(&Kind::Reward) && game_core::rewards::given() != r.rewards_told {
                r.rewards_told = game_core::rewards::given();
                host_sys::log::info(&format!("script runtime: {} placements' drops rewarded so far", r.rewards_told));
            }
        }
        let dirty = std::mem::take(&mut self.0.borrow_mut().dirty);
        let mut again = Vec::new();
        for kind in dirty {
            let rules = self.rules_of(services, kind);
            let mut r = self.0.borrow_mut();
            if rules.is_empty() && !r.published.contains(&kind) {
                continue;
            }
            let ok = match kind {
                Kind::Life => {
                    let t: Vec<LifeRule> =
                        rules.iter().filter_map(|x| if let Rule::Life(l) = x { Some(*l) } else { None }).collect();
                    game_core::rules::life_set(&t).is_ok()
                }
                Kind::Reward => {
                    let drops: Vec<Reward> =
                        rules.iter().filter_map(|x| if let Rule::Reward(d) = x { Some(*d) } else { None }).collect();
                    let gifts: Vec<Gift> =
                        rules.iter().filter_map(|x| if let Rule::Gift(g) = x { Some(*g) } else { None }).collect();
                    // (a dungeon's item by Longshot's name by place: in the gifts' table, apart from the gifts, so the
                    // place's reward wins over any gift and the gifts' bound never drops it)
                    let places = game_core::rewards::dungeon_places(&drops);
                    // (the gifts' table only once a gift was ever made: a mod of other drops alone publishes none)
                    let any = !gifts.is_empty() || !places.is_empty();
                    let gifts_ok = if !any && !r.gifts_published {
                        true
                    } else {
                        game_core::rewards::gifts_set(&gifts, &places).is_ok()
                    };
                    if gifts_ok {
                        r.gifts_published = any;
                    }
                    game_core::rewards::set(&drops).is_ok() && gifts_ok
                }
                Kind::Skip => {
                    let mut names: Vec<String> = Vec::new();
                    for x in &rules {
                        if let Rule::Skip(n) = x
                            && !names.contains(n)
                        {
                            names.push(n.clone());
                        }
                    }
                    game_core::skips::set(&names).is_ok()
                }
                Kind::Price => {
                    let t: Vec<Price> = rules
                        .iter()
                        .filter_map(|x| if let Rule::Price { price, .. } = x { Some(*price) } else { None })
                        .collect();
                    game_core::rewards::prices_set(&t).is_ok()
                }
                Kind::Scale(k) => {
                    let t: Vec<game_core::rules::ScaleRule> =
                        rules.iter().filter_map(|x| if let Rule::Scale(_, s) = x { Some(*s) } else { None }).collect();
                    game_core::rules::scale_set(k, &t).is_ok()
                }
                Kind::Bottle => {
                    let t: Vec<Bottle> =
                        rules.iter().filter_map(|x| if let Rule::Bottle(b) = x { Some(*b) } else { None }).collect();
                    game_core::rewards::bottles_set(&t).is_ok()
                }
                Kind::Response => {
                    let names = Song::ALL.map(Song::name);
                    game_core::song_response::publish(main, Self::response_songs(&rules), &names)
                }
                Kind::Reach => {
                    game_core::grapple::reach::publish(main, Self::grapple_reach(&rules));
                    true
                }
                Kind::Grapple => {
                    Self::grapple_tools(&rules).publish(main, false);
                    true
                }
            };
            if ok {
                r.published.retain(|k| *k != kind);
                if !rules.is_empty() {
                    r.published.push(kind);
                }
            } else {
                // (not now, or out of memory: tried again next frame)
                again.push(kind);
            }
        }
        for k in again {
            self.0.borrow_mut().mark(k);
        }
        let need = self.0.borrow().rules.iter().any(|(_, _, e)| e.rule.needs_map());
        self.publish_map(need);
    }

    /// The host's map for the rules that name one: out of a load the current map, during one the map being loaded
    /// when the game has it, else none until the load ends; "" when no such rule runs.
    fn publish_map(&self, need: bool) {
        let mut r = self.0.borrow_mut();
        if !need && !r.map_published {
            return;
        }
        let mut map = String::new();
        if need && let Some(mgr) = game_core::flags::GameData::current() {
            let current = game_core::state::map(mgr).unwrap_or_default();
            let loading = game_core::state::loading(mgr) == Some(true);
            let reserved =
                if loading { game_core::state::reserved_map(mgr).unwrap_or_default() } else { String::new() };
            if !loading {
                r.map_before = Some(current.clone());
            }
            map = game_core::rules::map_pick(loading, &reserved, &current, r.map_before.as_deref());
        }
        game_core::rules::map_set(&map);
        r.map_published = need;
    }
}

impl GameService for Rules {
    fn step(&self, services: &mut Services, main: &MainThread, _scripts: &mut dyn api::script::ScriptHost) {
        if self.0.borrow().published.contains(&Kind::Response) {
            game_core::song_response::frame(main, services.storage.borrow().save_serial());
        }
    }

    fn frame_end(&self, services: &mut Services, main: &MainThread) {
        self.publish(services, main);
    }

    /// Every withdrawal before scripts run, even if the same frame restores the grant.
    fn permissions(&self, services: &Services, main: &MainThread) {
        let mut removed = false;
        for (owner, granted) in services.perms.borrow().changes_to(Permission::StateWrite) {
            if !granted {
                removed |= self.drop_control_rules(services, main, owner);
            }
        }
        if removed {
            // New contributions still wait for the end of the frame.
            game_core::song_response::retain(main, Self::response_songs(&self.rules_of(services, Kind::Response)));
            Self::grapple_tools(&self.rules_of(services, Kind::Grapple)).publish(main, true);
            game_core::grapple::reach::retain(main, Self::grapple_reach(&self.rules_of(services, Kind::Reach)));
        }
    }

    /// A runner's handles reclaimed if its parent stopped or restarted without a switch event.
    /// Runners are outside the load order, so only their quota and journal need clearing here.
    fn grants_moved(&self, services: &Services, main: &MainThread, id: &ModId) {
        let perms = services.perms.borrow();
        for runner in perms.followers(id.as_str()) {
            if !perms.holds_p(runner, Permission::StateWrite) {
                self.drop_control_rules(services, main, runner);
            }
        }
    }

    /// A fresh simulated world clears its selection: the running mods' is published again at the frame's end.
    fn world_reset(&self) {
        let mut kept = self.0.borrow_mut();
        kept.mark(Kind::Grapple);
        kept.mark(Kind::Reach);
        kept.mark(Kind::Response);
    }
}

impl RulesApi for Rules {
    fn remove(&self, services: &Services, cx: &mut CallCx<'_>, rule: Handle) -> ApiResult<bool> {
        let main = cx.main()?;
        Ok(services.live_end(self.rule_drop(services, main, cx.mod_id, rule)))
    }
}

impl DamageRulesApi for Rules {
    fn add(
        &self,
        services: &Services,
        cx: &mut CallCx<'_>,
        binding: DamageRulesBinding,
        rule: &DamageRule,
    ) -> ApiResult<Handle> {
        let mut g = LifeRule {
            side: if binding == DamageRulesBinding::RulesDamageTaken { Side::Taken } else { Side::Dealt },
            last: rule.last.unwrap_or(false),
            ..LifeRule::default()
        };
        life_amounts(&mut g, rule.scale, rule.add, rule.min, rule.max, 0)?;
        if let Some(w) = &rule.r#where {
            if let Some(t) = &w.target {
                if !word_ok(t, TYPE_MAX) {
                    return Err(arg(format!(
                        "a rule's where.target is an actor's type, a word of up to {TYPE_MAX} letters, digits and _ (as `Enemy_Octorok`)"
                    )));
                }
                g.has_target = true;
                g.target_hash = hash(t);
            }
            if let Some(d) = w.damage_type {
                // (the schema's name is the game's with its first letter lowered)
                let name = d.name();
                let game = name[..1].to_uppercase() + &name[1..];
                g.has_damage_type = true;
                g.damage_types = game_core::rules::damage_type_bit(&game).unwrap_or(0);
            }
            if let Some(k) = w.source_kind {
                g.has_source_kind = true;
                g.source_kind = if k == DamageSourceKind::Player { SourceKind::Player } else { SourceKind::Other };
            }
            if let Some(s) = &w.source {
                if s.r#type.as_deref().is_some_and(|t| !word_ok(t, TYPE_MAX))
                    || s.owner.as_deref().is_some_and(|t| !word_ok(t, TYPE_MAX))
                {
                    return Err(arg(format!(
                        "a rule's where.source.type and .owner are actors' types, words of up to {TYPE_MAX} letters, digits and _ (as `Enemy_Octorok`)"
                    )));
                }
                if let Some(t) = &s.r#type {
                    g.has_source_type = true;
                    g.source_type_hash = hash(t);
                }
                if let Some(o) = &s.owner {
                    g.has_source_owner = true;
                    g.source_owner_hash = hash(o);
                }
            }
            if let Some(d) = &w.damage {
                let bad = |v: Option<i64>| v.is_some_and(|v| !(0..=i64::from(i32::MAX)).contains(&v));
                if bad(d.min) || bad(d.max) {
                    return Err(arg("a rule's where.damage is a range of hits from 0, in quarter hearts"));
                }
                if let Some(m) = d.min {
                    g.has_damage_min = true;
                    g.damage_min = m as i32;
                }
                if let Some(m) = d.max {
                    g.has_damage_max = true;
                    g.damage_max = m as i32;
                }
            }
        }
        self.life_rule_add(services, cx, g)
    }
}

impl Rules {
    fn life_rule_add(&self, services: &Services, cx: &CallCx<'_>, g: LifeRule) -> ApiResult<Handle> {
        let per = format!("a mod may have {RULES_PER_MOD} rules at once (remove one first)");
        let all = format!("the mods together have {RULES_MAX} rules: no more can be added now");
        self.rule_add(services, cx, Rule::Life(g), Some((RULES_PER_MOD, &per)), (RULES_MAX, &all), None)
    }

    fn scale_add(
        &self,
        services: &Services,
        cx: &CallCx<'_>,
        kind: ScaleKind,
        scale: f64,
        limit: f64,
        key: Option<u32>,
    ) -> ApiResult<Handle> {
        if !(0.0..=limit).contains(&scale) {
            return Err(arg(format!("a rule's scale is 0 to {limit}, not {scale}")));
        }
        let rule = game_core::rules::ScaleRule { scale, has_key: key.is_some(), key: key.unwrap_or(0) };
        let per = format!("a mod may have {SCALES_PER_MOD} heal, fall and rupee rules at once (remove one first)");
        // (the three kinds share one pool: counted together)
        let id = cx.mod_id;
        let all_kinds = ScaleKind::ALL.map(Kind::Scale);
        {
            let r = self.0.borrow();
            let mine: usize = all_kinds.iter().map(|k| r.count(id, *k)).sum();
            let all: usize = all_kinds.iter().map(|k| r.count_all(*k)).sum();
            if mine >= SCALES_PER_MOD {
                return Err(ApiError::limit(per));
            }
            if all >= SCALES_MAX {
                return Err(ApiError::limit(format!(
                    "no room for another heal, fall or rupee rule now ({SCALES_MAX} at most)"
                )));
            }
        }
        self.rule_add(services, cx, Rule::Scale(kind, rule), None, (usize::MAX, ""), None)
    }
}

impl RulesActorLifeApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &ActorLifeRule) -> ApiResult<Handle> {
        let mut g = LifeRule { side: Side::Spawn, ..LifeRule::default() };
        life_amounts(&mut g, rule.scale, rule.add, rule.min, rule.max, 1)?;
        if let Some(w) = &rule.r#where {
            if let Some(t) = &w.target {
                if !word_ok(t, TYPE_MAX) {
                    return Err(arg(format!(
                        "a rule's where.target is an actor's type, a word of up to {TYPE_MAX} letters, digits and _ (as `Enemy_Octorok`)"
                    )));
                }
                g.has_target = true;
                g.target_hash = hash(t);
            }
            if let Some(m) = &w.map {
                if !word_ok(m, 63) {
                    return Err(arg("an actor-life rule's where.map is a map's name (as state().map gives it)"));
                }
                g.has_map = true;
                g.map_hash = hash(m);
            }
            if let Some(p) = &w.placement {
                g.placement = placement_id(p).ok_or_else(|| {
                    arg("an actor-life rule's where.placement is a placement's id (16 hex digits, not all 0)")
                })?;
                g.has_placement = true;
            }
        }
        self.life_rule_add(services, cx, g)
    }
}

impl RulesRewardsApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &RewardRule) -> ApiResult<Handle> {
        let shape = || arg("a reward is { where: { location } or { gives, map?, giver? }, give: { item } }");
        let w = rule.r#where.as_ref().ok_or_else(shape)?;
        let give = rule.give.as_ref().ok_or_else(shape)?;
        let item = give.item.as_deref().ok_or_else(shape)?;
        let gift = w.gives.is_some();
        if w.location.is_some() == gift || (!gift && (w.map.is_some() || w.giver.is_some())) {
            return Err(shape());
        }
        if !item_ok(item) {
            return Err(arg(format!(
                "a reward's give.item is an item by its actor's name (as Item_Bomb), up to {} bytes",
                game_core::layout::rewards::ITEM_CAP - 1
            )));
        }
        // (a dungeon's item by Longshot's name of no dungeon of the player's game: its give would find no flag)
        if let Some(e) = dungeon_name_refused(item, game_core::items::dungeon_known(item)) {
            return Err(e);
        }
        let r = if gift {
            let gives = w.gives.as_deref().unwrap_or_default();
            if !item_ok(gives) {
                return Err(arg("a reward's where.gives is an item by its actor's name (as Item_Melody_SariaSong)"));
            }
            // (a dungeon's item by Longshot's name, in place of any item: no actor has that name, so the action
            // gives the game's own item of its kind, and the named dungeon's flags are given, game_core::rewards::gift)
            let mut g = Gift {
                giver: 0,
                map: MapName::EMPTY,
                gives: ItemName::new(gives),
                item: ItemName::new(item),
                count: 0,
                text: game_core::rewards::GIFT_TEXT_ITEM,
            };
            if let Some(m) = &w.map {
                if !word_ok(m, game_core::layout::rewards::MAP_CAP - 1) {
                    return Err(arg("a reward's where.map is a map's name (as state().map gives it)"));
                }
                g.map = MapName::new(m);
            }
            if let Some(gv) = &w.giver {
                g.giver = location_id(gv)
                    .ok_or_else(|| arg("a reward's where.giver is a placement's id (16 hex digits, not all 0)"))?;
            }
            if let Some(c) = give.count {
                let max = game_core::layout::rewards::GIFT_COUNT_MAX;
                if !(1..=i64::from(max)).contains(&c) {
                    return Err(arg(format!("a reward's give.count is 1 to {max}, not {c}")));
                }
                g.count = c as i32;
            }
            match give.text.as_deref() {
                None => {}
                Some("keep") => g.text = game_core::rewards::GIFT_TEXT_KEEP,
                Some(t) => return Err(arg(format!("a reward's give.text is \"keep\" or left out, not {t:?}"))),
            }
            Rule::Gift(g)
        } else {
            if give.count.is_some() {
                return Err(arg(
                    "a reward's give.count is for an event's give (where.gives) only: a placement gives one of its item, so give a bundle item for more",
                ));
            }
            if give.text.is_some() {
                return Err(arg(
                    "a reward's give.text is for an event's give (where.gives) only: a placement's item is made as the reward's, its texts with it",
                ));
            }
            let id = w.location.as_deref().and_then(location_id).ok_or_else(|| {
                arg("a reward's where.location is a place as items.checked names it (map/id: the id 16 hex digits, not all 0), or its id alone")
            })?;
            // (a mod's own item or actor is in no RomFS table: its content is patched in as the game loads)
            if !services.content_declares(item)
                && let Some(e) = reward_item_refused(self.game_actors().as_deref().map(Vec::as_slice), item)
            {
                return Err(e);
            }
            Rule::Reward(Reward { id, item: ItemName::new(item) })
        };
        let place = match &r {
            Rule::Gift(g) => {
                let mut p = format!("the give of {}", g.gives.as_str());
                if !g.map.is_empty() {
                    p += &format!(" in {}", g.map.as_str());
                }
                if g.giver != 0 {
                    p += &format!(" by {:016x}", g.giver);
                }
                p
            }
            Rule::Reward(d) => format!("the place {:016x}", d.id),
            _ => String::new(),
        };
        let max = game_core::layout::rewards::REWARDS_MAX;
        let per = format!("a mod may have {max} rewards at once (remove one first)");
        self.rule_add(
            services,
            cx,
            r,
            Some((max, &per)),
            (max, "no room for another reward now"),
            Some((REWARD_CLAIM, &place)),
        )
    }
}

impl RulesSkipsApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &SkipRule) -> ApiResult<Handle> {
        let cap = game_core::layout::skips::NAME_CAP;
        let e = rule.event.as_deref().unwrap_or_default();
        if !word_ok(e, cap - 1) {
            return Err(arg(format!(
                "a skip is {{ event }}: the event's name, 1 to {} letters, digits and _",
                cap - 1
            )));
        }
        let per = format!("a mod may skip {SKIPS_PER_MOD} events at once (remove one first)");
        let all = format!(
            "no room for another skip now ({} skips at most, every mod's)",
            game_core::layout::skips::SKIPS_MAX
        );
        self.rule_add(
            services,
            cx,
            Rule::Skip(e.to_owned()),
            Some((SKIPS_PER_MOD, &per)),
            (game_core::layout::skips::SKIPS_MAX, &all),
            None,
        )
    }
}

impl RulesPricesApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &PriceRule) -> ApiResult<Handle> {
        let shape = || arg("a price is { where: { item?, map?, giver? } (one of them at least), price }");
        let w = rule.r#where.as_ref().ok_or_else(shape)?;
        let price = rule.price.ok_or_else(shape)?;
        if w.item.is_none() && w.map.is_none() && w.giver.is_none() {
            return Err(shape());
        }
        let max = game_core::layout::rewards::PRICE_MAX;
        if !(0..=i64::from(max)).contains(&price) {
            return Err(arg(format!("a price is 0 to {max} rupees, not {price}")));
        }
        let mut p = Price { item: ItemName::EMPTY, map: 0, price: price as u32, giver: 0 };
        if let Some(i) = &w.item {
            if !item_ok(i) {
                return Err(arg("a price's where.item is an item by its actor's name (as Item_Shield_Deku)"));
            }
            p.item = ItemName::new(i);
        }
        if let Some(m) = &w.map {
            if !word_ok(m, 63) {
                return Err(arg("a price's where.map is a map's name (as state().map gives it)"));
            }
            p.map = hash(m);
        }
        if let Some(g) = &w.giver {
            p.giver = placement_id(g)
                .ok_or_else(|| arg("a price's where.giver is a placement's id (16 hex digits, not all 0)"))?;
        }
        let mut place = format!("the offers of {}", w.item.as_deref().unwrap_or("any item"));
        if let Some(m) = &w.map {
            place += &format!(" in {m}");
        }
        if p.giver != 0 {
            place += &format!(" by {:016x}", p.giver);
        }
        let n = game_core::layout::rewards::PRICES_MAX;
        let per = format!("a mod may have {n} prices at once (remove one first)");
        self.rule_add(
            services,
            cx,
            Rule::Price { price: p, has_map: w.map.is_some() },
            Some((n, &per)),
            (n, "no room for another price now"),
            Some((PRICE_CLAIM, &place)),
        )
    }
}

impl RulesHealsApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &ScaleRule) -> ApiResult<Handle> {
        let s = rule.scale.ok_or_else(|| arg("a heal rule is { scale }"))?;
        self.scale_add(services, cx, ScaleKind::Heal, s, 100.0, None)
    }
}

impl RulesFallsApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &ScaleRule) -> ApiResult<Handle> {
        let s = rule.scale.ok_or_else(|| arg("a fall rule is { scale }"))?;
        self.scale_add(services, cx, ScaleKind::Fall, s, 100.0, None)
    }
}

impl RulesRupeesApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &RupeeRule) -> ApiResult<Handle> {
        let s = rule.scale.ok_or_else(|| arg("a rupee rule is { scale, where?: { reason? } }"))?;
        let key = match rule.r#where.as_ref().and_then(|w| w.reason) {
            None => None,
            // (the game's number of the reason: the site compares the pouch's add's own)
            Some(r) => Some(api::services::items::reason_game_value(r).ok_or_else(|| {
                arg("a rupee rule's where.reason is a reason the pouch's add gives (not learned or unknown)")
            })?),
        };
        self.scale_add(services, cx, ScaleKind::Rupees, s, 10.0, key)
    }
}

impl Rules {
    pub(super) fn add_reach_rule(
        &self,
        services: &Services,
        cx: &CallCx<'_>,
        reach: game_core::grapple::reach::Reach,
    ) -> ApiResult<Handle> {
        self.rule_add(
            services,
            cx,
            Rule::Reach(reach),
            Some((2, "a mod may have two reach rules at once (remove one first)")),
            (GRAPPLES_MAX, "no room for another reach rule now"),
            None,
        )
    }
}

impl RulesGrappleBouncesApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &GrappleBouncesRule) -> ApiResult<Handle> {
        if !services.feature_by_name("rules.grappleBounces.add") {
            return Err(ApiError::not_available("rules.grappleBounces.add"));
        }
        let tools = game_core::grapple::Tools::selected(rule.hookshot.unwrap_or(false), rule.longshot.unwrap_or(false))
            .ok_or_else(|| arg("select at least one grapple tool (hookshot or longshot)"))?;
        let material = rule.material.as_deref();
        if let Some(name) = material {
            if !services.feature_by_name("rules.grappleBounces.add.material") {
                return Err(ApiError::not_available("rules.grappleBounces.add.material"));
            }
            if name.trim().is_empty() {
                return Err(ApiError::argument("expected a collision material name"));
            }
            if !game_core::grapple::materials::resolve(cx.main()?, name, materials).map_err(ApiError::host)? {
                return Err(ApiError::argument("expected a unique primary collision material name"));
            }
        }
        let material = material.map(str::to_ascii_lowercase);
        self.rule_add(
            services,
            cx,
            Rule::Grapple(tools, material),
            Some((2, "a mod may have two grapple rules at once (remove one first)")),
            (GRAPPLES_MAX, "no room for another grapple rule now"),
            None,
        )
    }
}

fn materials() -> Result<(Vec<Option<String>>, usize), String> {
    if host_sys::FAKE {
        return Err("no simulated material catalog".into());
    }
    use content::byml::Document;

    let pack = host_sys::romfs::read_zs("Pack/Bootup.Nin_Ounce_NVN2.pack.zs", 64 << 20)
        .ok_or("physics settings unavailable")?;
    let file = content::pack::member_bytes(&pack, "Phive/Config/PhiveConfig.byml").ok_or("physics settings missing")?;
    let doc = Document::read(file).map_err(|e| format!("physics settings: {e}"))?;
    let root = doc.root.ok_or("empty physics settings")?;
    let list = |name| root.get(name).and_then(content::byml::Node::as_array).map(Vec::as_slice);
    let materials = list("MaterialCollection").ok_or("missing material table")?;
    let submaterials = list("SubMaterialCollection").ok_or("missing submaterial table")?;
    let names = materials
        .iter()
        .map(|row| {
            row.text().or_else(|| row.get("ComponentName").and_then(content::byml::Node::text)).map(str::to_owned)
        })
        .collect();
    Ok((names, submaterials.len()))
}

impl RulesBottlesApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &BottleRule) -> ApiResult<Handle> {
        let shape = || arg("a bottle rule is { where: { gives }, give: { item } }: contents by their pouch names");
        let gives = rule.r#where.as_ref().and_then(|w| w.gives.as_deref()).ok_or_else(shape)?;
        let item = rule.give.as_ref().and_then(|g| g.item.as_deref()).ok_or_else(shape)?;
        if !item_ok(gives) || !item_ok(item) {
            return Err(shape());
        }
        let per = format!("a mod may have {BOTTLES_PER_MOD} bottle rules at once (remove one first)");
        let max = game_core::layout::rewards::BOTTLES_MAX;
        self.rule_add(
            services,
            cx,
            Rule::Bottle(Bottle { gives: ItemName::new(gives), item: ItemName::new(item) }),
            Some((BOTTLES_PER_MOD, &per)),
            (max, "no room for another bottle rule now"),
            None,
        )
    }
}

impl RulesSongResponseApi for Rules {
    fn add(&self, services: &Services, cx: &mut CallCx<'_>, rule: &SongResponseRule) -> ApiResult<Handle> {
        if !services.feature_by_name("rules.songResponse.add") {
            return Err(ApiError::not_available("rules.songResponse.add"));
        }
        let SongResponseStart::Continuation = rule.start;
        if !game_core::song_response::standard(rule.song as u8) {
            return Err(arg("select a standard field song"));
        }
        self.rule_add(
            services,
            cx,
            Rule::Response(rule.song),
            Some((12, "a mod may hold 12 song response rules at once")),
            (RESPONSES_MAX, "no room for another song response rule now"),
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::call::TestHost;
    use api::disk::MemDisk;
    use api::error::ErrorClass;
    use api::services::ServicesConfig;
    use std::sync::Arc;

    /// The service, and services over the first game's fakes to lend it.
    fn made() -> (Rules, Services) {
        let config = Services::config_for_tests(Arc::new(MemDisk::new()));
        (Rules::default(), Services::new(ServicesConfig { game: game_core::parts(), ..config }))
    }

    /// A reward of `item` for the place `id`.
    fn reward(id: &str, item: &str) -> RewardRule {
        RewardRule {
            r#where: Some(api::bindings::RewardWhere { location: Some(id.into()), ..Default::default() }),
            give: Some(api::bindings::RewardGive { item: Some(item.into()), ..Default::default() }),
        }
    }

    /// A chest rewarded with an item the game cannot make has nothing to make, and stays shut (PR 3645's run: a
    /// made-up name in Kokiri Forest's chests). A placement's reward is an item of the game's actor table (the
    /// player's RomFS, a mod's own items in it), the game's own dungeon key among them, or a dungeon's item by
    /// Longshot's name, which the chest makes as the game's own item of its kind (when the table has it); a made-up
    /// name is refused; with no actor table to read, nothing is refused.
    #[test]
    fn a_reward_by_place_is_an_actor_of_the_game() {
        host_sys::fake::reset();
        host_sys::fake::put_romfs(
            "RSDB/ActorInfo.Product.100.rstbl.byml.zs",
            &game_core::songs::fake::table(&["Item_Boomerang", "Item_Dungeon_SmallKey"]),
        );
        let main = MainThread::for_tests();
        let (r, s) = made();
        let id = ModId::new("a/rando");
        let mut h = TestHost::default();
        let mut cx = CallCx::on_main(&main, &id, &mut h);
        let add = |cx: &mut CallCx<'_>, item: &str| RulesRewardsApi::add(&r, &s, cx, &reward("00a1b2c3d4e5f607", item));
        assert!(add(&mut cx, "Item_Boomerang").is_ok());
        assert!(add(&mut cx, "Item_Dungeon_SmallKey").is_ok(), "the game's own dungeon key");
        let e = add(&mut cx, "Item_NoSuchThing").expect_err("a made-up item");
        assert_eq!(e.class, ErrorClass::Argument);
        assert!(e.message.contains("Item_NoSuchThing"), "{}", e.message);
        assert!(
            add(&mut cx, "Item_Dungeon_SmallKey_ForestTemple").is_ok(),
            "Longshot's name of a dungeon's key: the chest makes the game's own key, counted for the Forest Temple"
        );
        let e = add(&mut cx, "Item_Dungeon_Map_ForestTemple").expect_err("the game has no map actor here");
        assert_eq!(e.class, ErrorClass::Argument);
        assert!(e.message.contains("Item_Dungeon_Map"), "{}", e.message);
        // (an event's gift is not a chest's: unchanged)
        let gift = RewardRule {
            r#where: Some(api::bindings::RewardWhere { gives: Some("Item_Bomb".into()), ..Default::default() }),
            give: Some(api::bindings::RewardGive { item: Some("Item_Boomerang".into()), ..Default::default() }),
        };
        assert!(RulesRewardsApi::add(&r, &s, &mut cx, &gift).is_ok());
        // (a gift of a dungeon's item by Longshot's name, in place of the game's own item of its kind or of any other:
        // the event gives the game's item of the kind, #3924)
        let dungeon_gift = |gives: &str| RewardRule {
            r#where: Some(api::bindings::RewardWhere { gives: Some(gives.into()), ..Default::default() }),
            give: Some(api::bindings::RewardGive {
                item: Some("Item_Dungeon_SmallKey_ForestTemple".into()),
                ..Default::default()
            }),
        };
        assert!(RulesRewardsApi::add(&r, &s, &mut cx, &dungeon_gift("Item_Dungeon_SmallKey")).is_ok());
        assert!(RulesRewardsApi::add(&r, &s, &mut cx, &dungeon_gift("Item_Bomb")).is_ok(), "in place of a bomb");

        host_sys::fake::reset();
        let (r, s) = made();
        let id = ModId::new("a/other");
        let mut h = TestHost::default();
        let mut cx = CallCx::on_main(&main, &id, &mut h);
        let r = RulesRewardsApi::add(&r, &s, &mut cx, &reward("00a1b2c3d4e5f607", "Item_NoSuchThing"));
        assert!(r.is_ok(), "no actor table to read: nothing refused");
    }

    /// An event's give names its gift's item in its item-get texts unless `give.text` is "keep" (Willow Woods' report,
    /// part 9): "keep" is taken for a gift, any other text is refused, and so is a text on a placement's reward, whose
    /// item is made as the reward's, its texts with it.
    #[test]
    fn a_gifts_text_is_keep_or_left_out() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let (r, s) = made();
        let id = ModId::new("a/rando");
        let mut h = TestHost::default();
        let mut cx = CallCx::on_main(&main, &id, &mut h);
        let gift = |text: Option<&str>| RewardRule {
            r#where: Some(api::bindings::RewardWhere { gives: Some("Item_Bomb".into()), ..Default::default() }),
            give: Some(api::bindings::RewardGive {
                item: Some("Item_Boomerang".into()),
                text: text.map(Into::into),
                ..Default::default()
            }),
        };
        assert!(RulesRewardsApi::add(&r, &s, &mut cx, &gift(None)).is_ok(), "left out: the gift's item's texts");
        assert!(RulesRewardsApi::add(&r, &s, &mut cx, &gift(Some("keep"))).is_ok(), "the game's texts");
        let e = RulesRewardsApi::add(&r, &s, &mut cx, &gift(Some("Keep"))).expect_err("not \"keep\"");
        assert_eq!(e.class, ErrorClass::Argument);
        assert!(e.message.contains("give.text"), "{}", e.message);
        let mut placed = reward("00a1b2c3d4e5f607", "Item_Boomerang");
        placed.give.as_mut().expect("a give").text = Some("keep".into());
        let e = RulesRewardsApi::add(&r, &s, &mut cx, &placed).expect_err("a placement's text");
        assert_eq!(e.class, ErrorClass::Argument);
        assert!(e.message.contains("where.gives"), "{}", e.message);
    }

    /// A gift of a dungeon's item by Longshot's name in place of any item an event gives (#3924: a randomizer's key as
    /// an NPC's prize): accepted for a dungeon of the player's game, with its count; a dungeon the game has no flags of
    /// (a typo) is still refused. A fake game with the Forest Temple's small keys' Int flag alone; made-up addresses.
    #[test]
    fn a_gift_of_a_dungeons_item_in_place_of_any_item_is_taken_and_a_typo_is_not() {
        use game_core::locations::{Location, fake as places};
        use host_sys::fake;
        const HOLDER: u64 = 0x8000_0000;
        const MGR: u64 = 0x8001_0000;
        const ENTRIES: u64 = 0x8002_0000;
        const TABLE: u64 = 0x8003_0000;
        fake::reset();
        places::reset();
        for at in [HOLDER, MGR, ENTRIES, TABLE] {
            fake::map(at, 0x1000);
        }
        fake::write_u64(HOLDER, HOLDER + 0x100);
        fake::write_u64(HOLDER + 0x100, MGR);
        places::set(Location::flags_manager, HOLDER);
        let keys = game_core::flags::hash(b"DungeonInfo.ForestTemple.SmallKeyNum");
        let c = game_core::flags::FlagKind::Int.container();
        fake::write_u32(MGR + c.at + 8, 1);
        fake::write_u64(MGR + c.at + 16, ENTRIES);
        fake::write_u64(MGR + c.at + 24, TABLE);
        fake::write_u32(MGR + c.at + 36, 4);
        fake::write_u32(TABLE + u64::from(keys % 4) * 8, keys);
        assert_eq!(game_core::items::dungeon_known("Item_Dungeon_SmallKey_ForestTemple"), Some(true));

        let main = MainThread::for_tests();
        let (r, s) = made();
        let id = ModId::new("a/rando");
        let mut h = TestHost::default();
        let mut cx = CallCx::on_main(&main, &id, &mut h);
        let gift = |gives: &str, item: &str, count: Option<i64>| RewardRule {
            r#where: Some(api::bindings::RewardWhere {
                gives: Some(gives.into()),
                map: Some("KokiriForest".into()),
                ..Default::default()
            }),
            give: Some(api::bindings::RewardGive { item: Some(item.into()), count, ..Default::default() }),
        };
        let key = "Item_Dungeon_SmallKey_ForestTemple";
        for gives in ["Item_Shield_Deku", "Item_Bomb", "Item_Dungeon_Map", "Item_Dungeon_SmallKey"] {
            let r = RulesRewardsApi::add(&r, &s, &mut cx, &gift(gives, key, None));
            assert!(r.is_ok(), "in place of {gives}: {:?}", r.err().map(|e| e.message));
        }
        assert!(RulesRewardsApi::add(&r, &s, &mut cx, &gift("Item_Bomb", key, Some(3))).is_ok(), "three keys");
        let e = RulesRewardsApi::add(&r, &s, &mut cx, &gift("Item_Bomb", key, Some(0))).expect_err("a count of 0");
        assert_eq!(e.class, ErrorClass::Argument);
        let typo = "Item_Dungeon_SmallKey_ForestTempl";
        let e = RulesRewardsApi::add(&r, &s, &mut cx, &gift("Item_Bomb", typo, None)).expect_err("a typo");
        assert_eq!(e.class, ErrorClass::Argument);
        assert!(e.message.contains(typo), "{}", e.message);
        fake::reset();
        places::reset();
    }

    /// A dungeon's item by Longshot's name of a dungeon the player's game has no flags of (a typo) is refused, as no
    /// give could count it; with no game data yet to ask, nothing is (the game's flags: game-core's tests).
    #[test]
    fn a_dungeon_item_of_no_dungeon_of_the_game_is_refused() {
        let e = dungeon_name_refused("Item_Dungeon_SmallKey_ForestTempl", Some(false)).expect("refused");
        assert_eq!(e.class, ErrorClass::Argument);
        assert!(e.message.contains("Item_Dungeon_SmallKey_ForestTempl"), "{}", e.message);
        assert!(dungeon_name_refused("Item_Dungeon_SmallKey_ForestTemple", Some(true)).is_none());
        assert!(dungeon_name_refused("Item_Dungeon_SmallKey_ForestTempl", None).is_none(), "no game data yet");
    }

    /// A mod's own items reach the game as patches made while it loads, not in its RomFS's actor table (PR 3645's run:
    /// a mod's copy of the blue rupee and of the Boomerang were refused). A reward of an item or actor a mod's content
    /// declared, by its game name, is accepted; one no mod declared still is not.
    #[test]
    fn a_mods_own_item_is_a_reward_by_place() {
        host_sys::fake::reset();
        host_sys::fake::put_romfs(
            "RSDB/ActorInfo.Product.100.rstbl.byml.zs",
            &game_core::songs::fake::table(&["Item_Boomerang", "Obj_Rupee_Blue"]),
        );
        let main = MainThread::for_tests();
        let (r, s) = made();
        let mut c = content::plan::Content::new("me/items", "en");
        let rupee = c.declare("item", br#"{"id":"Rupee7","from":"Obj_Rupee_Blue"}"#).expect("an item");
        s.content_added(&ModId::new("me/items"), c);
        let id = ModId::new("a/rando");
        let mut h = TestHost::default();
        let mut cx = CallCx::on_main(&main, &id, &mut h);
        let added = RulesRewardsApi::add(&r, &s, &mut cx, &reward("00a1b2c3d4e5f607", &rupee));
        assert!(added.is_ok(), "{rupee}, another mod's item: {added:?}");
        let other = rupee.replace("Rupee7", "Rupee8");
        assert!(
            RulesRewardsApi::add(&r, &s, &mut cx, &reward("00a1b2c3d4e5f607", &other)).is_err(),
            "{other}: no mod's"
        );
    }

    #[test]
    fn life_amounts_are_held_to_their_limits() {
        let mut g = LifeRule::default();
        assert!(life_amounts(&mut g, Some(2.0), Some(-3), Some(0), Some(10), 0).is_ok());
        assert!(g.has_scale && g.add == -3 && g.max == 10);
        assert!(life_amounts(&mut g, Some(1001.0), None, None, None, 0).is_err());
        assert!(life_amounts(&mut g, None, None, Some(0), None, 1).is_err(), "an actor's life is at least 1");
    }

    // ---- several mods' rewards and prices ----

    use api::bindings::{PriceWhere, RewardGive, RewardWhere};
    use api::manifest::{Reader, parse};
    use api::perms::Grants;

    const A: &str = "a/chests";
    const B: &str = "b/prizes";

    /// The service, with mods running.
    struct Running {
        rules: Rules,
        services: Services,
    }

    /// Mods `a/chests` and `b/prizes` running, in that load order.
    fn two_mods(main: &MainThread) -> Running {
        mods(main, &[A, B])
    }

    /// These mods running, in that load order.
    fn mods(main: &MainThread, ids: &[&str]) -> Running {
        let (rules, mut services) = made();
        for &id in ids {
            let json = format!(
                "{{\"id\":\"{id}\",\"name\":\"X\",\"version\":\"1.0.0\",\"permissions\":[\"state.write\"],\"multiplayer\":\"all\"}}"
            );
            let m = Arc::new(parse(json.as_bytes(), Reader::Player).unwrap());
            services.mod_starting(main, &ModId::new(id), &m, &Grants::from_names(["state.write"]), false);
        }
        Running { rules, services }
    }

    #[test]
    fn song_response_rules_withdraw_by_owner_at_unload() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let mut s = two_mods(&main);
        s.services.set_previews_on(vec!["rules.songResponse.add".to_owned()]);
        let mask = |s: &Running| Rules::response_songs(&s.rules.rules_of(&s.services, Kind::Response));
        let add = |owner: &str, song| {
            let (id, mut h) = (ModId::new(owner), TestHost::default());
            let mut cx = CallCx::on_main(&main, &id, &mut h);
            RulesSongResponseApi::add(
                &s.rules,
                &s.services,
                &mut cx,
                &SongResponseRule { song, start: SongResponseStart::Continuation },
            )
            .unwrap()
        };
        assert_eq!(mask(&s), 0);
        add(A, Song::ALL[0]);
        add(A, Song::ALL[7]);
        add(B, Song::ALL[7]);
        assert_eq!(mask(&s), 1 | 1 << 7);
        s.services.mod_stopped(&main, &ModId::new(A));
        assert_eq!(mask(&s), 1 << 7);
        s.services.mod_stopped(&main, &ModId::new(B));
        assert_eq!(mask(&s), 0);
        s.rules.publish(&s.services, &main);
        assert!(!s.rules.0.borrow().published.contains(&Kind::Response));
    }

    fn gift_rule(gives: &str, map: Option<&str>, item: &str) -> RewardRule {
        RewardRule {
            r#where: Some(RewardWhere {
                gives: Some(gives.into()),
                map: map.map(Into::into),
                ..RewardWhere::default()
            }),
            give: Some(RewardGive { item: Some(item.into()), ..RewardGive::default() }),
        }
    }

    fn price_rule(item: Option<&str>, map: Option<&str>, price: i64) -> PriceRule {
        PriceRule {
            r#where: Some(PriceWhere { item: item.map(Into::into), map: map.map(Into::into), ..PriceWhere::default() }),
            price: Some(price),
        }
    }

    fn add_reward(s: &Running, main: &MainThread, id: &str, rule: &RewardRule) -> ApiResult<Handle> {
        let (id, mut h) = (ModId::new(id), TestHost::default());
        RulesRewardsApi::add(&s.rules, &s.services, &mut CallCx::on_main(main, &id, &mut h), rule)
    }

    fn add_price(s: &Running, main: &MainThread, id: &str, rule: &PriceRule) -> ApiResult<Handle> {
        let (id, mut h) = (ModId::new(id), TestHost::default());
        RulesPricesApi::add(&s.rules, &s.services, &mut CallCx::on_main(main, &id, &mut h), rule)
    }

    /// The drops' table the game would be given now: (place, item).
    fn drops(s: &Running) -> Vec<(u64, String)> {
        let all: Vec<Reward> = s
            .rules
            .rules_of(&s.services, Kind::Reward)
            .iter()
            .filter_map(|x| if let Rule::Reward(d) = x { Some(*d) } else { None })
            .collect();
        let t = game_core::rewards::RewardTable::new(&all);
        t.map(|t| t.rewards().iter().map(|r| (r.id, r.item.as_str().to_owned())).collect()).unwrap_or_default()
    }

    fn gifts(s: &Running) -> Vec<String> {
        s.rules
            .rules_of(&s.services, Kind::Reward)
            .iter()
            .filter_map(|x| if let Rule::Gift(g) = x { Some(g.item.as_str().to_owned()) } else { None })
            .collect()
    }

    fn prices(s: &Running) -> Vec<u32> {
        s.rules
            .rules_of(&s.services, Kind::Price)
            .iter()
            .filter_map(|x| if let Rule::Price { price, .. } = x { Some(price.price) } else { None })
            .collect()
    }

    #[test]
    fn two_mods_rewarding_different_places_both_apply() {
        let main = MainThread::for_tests();
        let s = two_mods(&main);
        add_reward(&s, &main, A, &reward("KokiriForest/00000000000000a1", "Item_Bomb")).unwrap();
        // (a second mod's chest, and a minigame's prize: other places)
        add_reward(&s, &main, B, &reward("KokiriForest/00000000000000b2", "Item_Arrow"))
            .expect("another mod's reward at another place");
        add_reward(&s, &main, B, &gift_rule("Item_Rupee_Purple", Some("MarketTown"), "Obj_Heart_Piece"))
            .expect("another mod's prize");
        assert_eq!(drops(&s), [(0xa1, "Item_Bomb".to_owned()), (0xb2, "Item_Arrow".to_owned())]);
        assert_eq!(gifts(&s), ["Obj_Heart_Piece"]);
        // (prices too: one shop's item each)
        add_price(&s, &main, A, &price_rule(Some("Item_Shield_Deku"), None, 1)).unwrap();
        add_price(&s, &main, B, &price_rule(Some("Item_Bomb"), Some("KokiriForest"), 2)).expect("another mod's price");
        assert_eq!(prices(&s), [1, 2]);
    }

    #[test]
    fn two_mods_rewarding_one_place_the_second_is_refused_naming_both() {
        let main = MainThread::for_tests();
        let mut s = two_mods(&main);
        add_reward(&s, &main, A, &reward("KokiriForest/00000000000000a1", "Item_Bomb")).unwrap();
        // (the id alone names the same place)
        let e = add_reward(&s, &main, B, &reward("00000000000000a1", "Item_Arrow")).expect_err("one place, two mods");
        assert_eq!(e.class, ErrorClass::Claim);
        assert!(e.message.contains(A) && e.message.contains(B) && e.message.contains("00000000000000a1"), "{e}");
        assert_eq!(e.fields, [Some("items.rewards".to_owned()), Some(A.to_owned())]);
        assert_eq!(drops(&s), [(0xa1, "Item_Bomb".to_owned())], "the first mod's reward kept");

        add_reward(&s, &main, A, &gift_rule("Item_Rupee_Purple", Some("MarketTown"), "Obj_Heart_Piece")).unwrap();
        let e = add_reward(&s, &main, B, &gift_rule("Item_Rupee_Purple", Some("MarketTown"), "Item_Bomb"))
            .expect_err("one event's give, two mods");
        assert!(e.class == ErrorClass::Claim && e.message.contains(A) && e.message.contains(B), "{e}");
        // (the same give in any map is another place: the map's wins there)
        add_reward(&s, &main, B, &gift_rule("Item_Rupee_Purple", None, "Item_Bomb")).expect("a give in any map");

        add_price(&s, &main, A, &price_rule(Some("Item_Bomb"), Some("KokiriForest"), 1)).unwrap();
        let e = add_price(&s, &main, B, &price_rule(Some("Item_Bomb"), Some("KokiriForest"), 2))
            .expect_err("one offer, two mods");
        assert!(e.class == ErrorClass::Claim && e.message.contains(A) && e.message.contains(B), "{e}");
        assert_eq!(e.fields[0].as_deref(), Some("items.prices"));
        assert_eq!(prices(&s), [1]);

        // (the first mod stopped: the place is free)
        s.services.mod_stopped(&main, &ModId::new(A));
        add_reward(&s, &main, B, &reward("00000000000000a1", "Item_Arrow")).expect("a stopped mod's place");
        assert_eq!(drops(&s), [(0xa1, "Item_Arrow".to_owned())]);
    }

    #[test]
    fn one_mod_alone_rewards_as_before() {
        let main = MainThread::for_tests();
        let s = two_mods(&main);
        let first = add_reward(&s, &main, A, &reward("KokiriForest/00000000000000a1", "Item_Bomb")).unwrap();
        assert_eq!(s.services.claims.borrow().holder("items.rewards"), Some(A), "the first reward takes the claim");
        let later = add_reward(&s, &main, A, &reward("00000000000000a1", "Item_Arrow")).unwrap();
        assert_eq!(drops(&s), [(0xa1, "Item_Arrow".to_owned())], "a later reward of the mod's for one place wins");
        let mut h = TestHost::default();
        let id = ModId::new(A);
        let mut cx = CallCx::on_main(&main, &id, &mut h);
        assert!(RulesApi::remove(&s.rules, &s.services, &mut cx, later).unwrap());
        assert_eq!(drops(&s), [(0xa1, "Item_Bomb".to_owned())]);
        assert!(RulesApi::remove(&s.rules, &s.services, &mut cx, first).unwrap());
        assert_eq!(
            s.services.claims.borrow().holder("items.rewards"),
            None,
            "the last one removed gives the claim back"
        );
        assert!(drops(&s).is_empty());
    }

    #[test]
    fn a_mod_that_declares_the_claim_rewards_alone() {
        let main = MainThread::for_tests();
        let s = two_mods(&main);
        // (a randomizer: its manifest's claims hold every place for it)
        s.services.claims.borrow_mut().declare(A, &["items.rewards".to_owned()]);
        let e = add_reward(&s, &main, B, &reward("00000000000000b2", "Item_Arrow")).expect_err("declared by another");
        assert!(e.class == ErrorClass::Claim && e.message.contains(A), "{e}");
        add_reward(&s, &main, A, &reward("00000000000000a1", "Item_Bomb")).unwrap();
        let e =
            add_reward(&s, &main, B, &gift_rule("Item_Bomb", None, "Item_Arrow")).expect_err("held by a randomizer");
        assert!(e.class == ErrorClass::Claim && e.message.contains(A), "{e}");
        assert_eq!(drops(&s), [(0xa1, "Item_Bomb".to_owned())]);
    }

    /// A mod that declares a shared claim, running while other mods share it (the loader keeps one turned on then off
    /// until they give it back: this is the defence behind that check): its own rewards are refused while they hold places, and from then on the claim is kept for it, as a
    /// declared claim is: no other mod joins the sharers, and the sharers add no more places. Once they stop, the
    /// declarer takes it alone. The same for prices.
    #[test]
    fn a_declarer_started_while_others_share_keeps_the_claim_for_itself() {
        const C: &str = "c/rando";
        const D: &str = "d/late";
        let main = MainThread::for_tests();
        let mut s = mods(&main, &[A, B, C, D]);
        add_reward(&s, &main, A, &reward("00000000000000a1", "Item_Bomb")).unwrap();
        add_reward(&s, &main, B, &reward("00000000000000b2", "Item_Arrow")).unwrap();
        add_price(&s, &main, A, &price_rule(Some("Item_Bomb"), None, 1)).unwrap();
        add_price(&s, &main, B, &price_rule(Some("Item_Arrow"), None, 2)).unwrap();
        // (the randomizer starts: its manifest declares both claims)
        s.services.claims.borrow_mut().declare(C, &["items.rewards".to_owned(), "items.prices".to_owned()]);
        let e = add_reward(&s, &main, C, &reward("00000000000000c3", "Item_Bomb")).expect_err("others share it");
        assert_eq!(e.fields, [Some("items.rewards".to_owned()), Some(A.to_owned())]);
        for (who, place) in [(D, "00000000000000d4"), (A, "00000000000000a5"), (B, "00000000000000b6")] {
            let e = add_reward(&s, &main, who, &reward(place, "Item_Bomb")).expect_err("kept for the declarer");
            assert_eq!(e.fields, [Some("items.rewards".to_owned()), Some(C.to_owned())], "{who}: {e}");
            let e = add_price(&s, &main, who, &price_rule(Some("Item_Shield_Deku"), Some(place), 3))
                .expect_err("prices kept for the declarer");
            assert_eq!(e.fields, [Some("items.prices".to_owned()), Some(C.to_owned())], "{who}: {e}");
        }
        assert_eq!(drops(&s), [(0xa1, "Item_Bomb".to_owned()), (0xb2, "Item_Arrow".to_owned())]);
        assert_eq!(prices(&s), [1, 2]);
        // (the sharers stopped: the declarer's)
        s.services.mod_stopped(&main, &ModId::new(A));
        s.services.mod_stopped(&main, &ModId::new(B));
        add_reward(&s, &main, C, &reward("00000000000000c3", "Item_Bomb")).expect("the declarer's alone");
        add_price(&s, &main, C, &price_rule(Some("Item_Bomb"), None, 4)).expect("its prices too");
        assert_eq!(s.services.claims.borrow().holders("items.rewards"), [C]);
    }

    /// The game's table of event gives holds 1,024 (`GIFTS_MAX`), fewer than the rewards' 4,096: a give past it is
    /// refused at its `add` (a `LimitError`), never taken and then left out of the table the game reads, where it
    /// would still hold its place against another mod. Two mods, 600 gives each.
    #[test]
    fn event_gives_past_the_games_table_are_refused_at_their_add() {
        let main = MainThread::for_tests();
        let s = two_mods(&main);
        let max = game_core::layout::rewards::GIFTS_MAX;
        for i in 0..600 {
            add_reward(&s, &main, A, &gift_rule(&format!("Item_A{i}"), None, "Item_Bomb")).expect("a's give");
        }
        for i in 0..max - 600 {
            add_reward(&s, &main, B, &gift_rule(&format!("Item_B{i}"), None, "Item_Bomb")).expect("b's give");
        }
        let e = add_reward(&s, &main, B, &gift_rule("Item_B_last", None, "Item_Bomb")).expect_err("the table full");
        assert_eq!(e.class, ErrorClass::Limit, "{e}");
        assert_eq!(gifts(&s).len(), max, "every give taken is in the table");
        add_reward(&s, &main, B, &reward("00000000000000b2", "Item_Arrow")).expect("a chest's reward still has room");
    }

    /// A price for offers another mod has is refused as the clash it is (`ClaimError` naming both, the Mods tab's
    /// note), even when the prices' table is full: the clash is told before the room.
    #[test]
    fn a_clash_is_told_even_with_the_table_full() {
        let main = MainThread::for_tests();
        let s = two_mods(&main);
        let max = game_core::layout::rewards::PRICES_MAX;
        for i in 0..max {
            add_price(&s, &main, A, &price_rule(Some("Item_Bomb"), Some(&format!("Map{i}")), 1)).expect("a's price");
        }
        let e = add_price(&s, &main, B, &price_rule(Some("Item_Bomb"), Some("Map0"), 2)).expect_err("a's offers");
        assert_eq!(e.class, ErrorClass::Claim, "{e}");
        assert!(e.message.contains(A) && e.message.contains(B), "{e}");
        assert!(s.services.claims.borrow().note(B).contains(A), "the Mods tab's note");
        let e = add_price(&s, &main, B, &price_rule(Some("Item_Bomb"), Some("Elsewhere"), 2)).expect_err("no room");
        assert_eq!(e.class, ErrorClass::Limit, "{e}");
    }

    /// Rules of different reach from two mods are no clash, and where both match the narrower one wins, whichever
    /// mod loaded first, as the game's sites pick it (`game_core::rewards::price_of`, `gift_of`): a price for an
    /// item in any map from one mod and the same item's in one map from the other; an event's give in any map from
    /// one mod and the same give in one map from the other. Each in both load orders, asked inside the narrower
    /// rule's map and outside it (F7 of #3783: the give's test only said both were taken).
    #[test]
    fn the_narrower_of_two_mods_rules_wins_in_either_order() {
        let main = MainThread::for_tests();
        let broad = price_rule(Some("Item_Bomb"), None, 7);
        let narrow = price_rule(Some("Item_Bomb"), Some("Shop"), 3);
        for order in [[(A, &broad), (B, &narrow)], [(B, &narrow), (A, &broad)]] {
            let s = two_mods(&main);
            for (who, rule) in order {
                add_price(&s, &main, who, rule).expect("no clash: different reach");
            }
            let all: Vec<Price> = s
                .rules
                .rules_of(&s.services, Kind::Price)
                .iter()
                .filter_map(|x| if let Rule::Price { price, .. } = x { Some(*price) } else { None })
                .collect();
            let of = |map: &str| game_core::rewards::price_of(&all, b"Item_Bomb", hash(map), 0);
            let first = order[0].0;
            assert_eq!(of("Shop"), Some(3), "{first} first: the map's price in the map");
            assert_eq!(of("Field"), Some(7), "{first} first: the broad one elsewhere");
            assert_eq!(game_core::rewards::price_of(&all, b"Item_Arrow", hash("Shop"), 0), None, "another item: none");
        }
        // (an event's give: the prize of one map's minigame over a give changed in every map)
        let broad = gift_rule("Item_Rupee_Purple", None, "Item_Bomb");
        let narrow = gift_rule("Item_Rupee_Purple", Some("MarketTown"), "Obj_Heart_Piece");
        // (each mod as the first loaded, and each rule as the first added)
        for (loaded, order) in [
            ([A, B], [(A, &broad), (B, &narrow)]),
            ([A, B], [(B, &narrow), (A, &broad)]),
            ([A, B], [(A, &narrow), (B, &broad)]),
            ([B, A], [(A, &broad), (B, &narrow)]),
        ] {
            let s = mods(&main, &loaded);
            for (who, rule) in order {
                add_reward(&s, &main, who, rule).expect("no clash: different reach");
            }
            let all: Vec<Gift> = s
                .rules
                .rules_of(&s.services, Kind::Reward)
                .iter()
                .filter_map(|x| if let Rule::Gift(g) = x { Some(*g) } else { None })
                .collect();
            assert_eq!(all.len(), 2, "both in the table the game is given");
            let of = |map: &str| {
                game_core::rewards::gift_of(&all, b"Item_Rupee_Purple", map.as_bytes(), 0)
                    .map(|i| i.as_str().to_owned())
            };
            let said = format!("{} loaded first, {}'s rule added first", loaded[0], order[0].0);
            assert_eq!(of("MarketTown").as_deref(), Some("Obj_Heart_Piece"), "{said}: the map's give in the map");
            assert_eq!(of("HyruleField").as_deref(), Some("Item_Bomb"), "{said}: the broad one elsewhere");
            assert_eq!(game_core::rewards::gift_of(&all, b"Item_Arrow", b"MarketTown", 0), None, "another give: none");
        }
    }

    /// One mod's largest batch of rewards by place, added in one go: every one taken up to the table's room, the next
    /// refused, and the time it took said (`cargo test -p game-code a_mods_largest_batch -- --nocapture`). Each add
    /// looks through the rules kept so far (its mod's count, every mod's, and another mod's rule at its place), so a
    /// batch costs its size squared, held by the table's room (F11 of #3783: the cost measured).
    #[test]
    fn a_mods_largest_batch_of_rewards_is_taken_whole() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let (r, s) = made();
        let id = ModId::new("a/rando");
        let mut h = TestHost::default();
        let mut cx = CallCx::on_main(&main, &id, &mut h);
        let max = game_core::layout::rewards::REWARDS_MAX;
        let rules: Vec<RewardRule> = (1..=max + 1).map(|i| reward(&format!("{i:016x}"), "Item_Bomb")).collect();
        let t0 = std::time::Instant::now();
        for rule in &rules[..max] {
            RulesRewardsApi::add(&r, &s, &mut cx, rule).expect("room for it");
        }
        let took = t0.elapsed();
        eprintln!(
            "rules: {max} rewards by place added by one mod in {:.2} ms ({:.2} us an add)",
            took.as_secs_f64() * 1e3,
            took.as_secs_f64() * 1e6 / max as f64
        );
        let e = RulesRewardsApi::add(&r, &s, &mut cx, &rules[max]).expect_err("the table full");
        assert_eq!(e.class, ErrorClass::Limit, "{e}");
    }

    /// The same batch shared by two mods, the worst for the look for a clash: the first mod holds half the table, and
    /// each of the second's adds is compared with every one of them. All taken, the tables the game is given whole,
    /// the time said.
    #[test]
    fn a_second_mods_largest_batch_beside_anothers_is_taken_whole() {
        host_sys::fake::reset();
        let main = MainThread::for_tests();
        let s = two_mods(&main);
        let max = game_core::layout::rewards::REWARDS_MAX;
        let rules: Vec<RewardRule> = (1..=max).map(|i| reward(&format!("{i:016x}"), "Item_Bomb")).collect();
        for r in &rules[..max / 2] {
            add_reward(&s, &main, A, r).expect("a's reward");
        }
        let t0 = std::time::Instant::now();
        for r in &rules[max / 2..] {
            add_reward(&s, &main, B, r).expect("b's reward at another place");
        }
        let took = t0.elapsed();
        eprintln!(
            "rules: {} rewards by place added by a second mod beside another's {} in {:.2} ms ({:.2} us an add)",
            max - max / 2,
            max / 2,
            took.as_secs_f64() * 1e3,
            took.as_secs_f64() * 1e6 / (max - max / 2) as f64
        );
        assert_eq!(drops(&s).len(), max, "every one in the table the game is given");
        let e = add_reward(&s, &main, B, &reward("00000000000000a1", "Item_Arrow")).expect_err("a's place");
        assert_eq!(e.class, ErrorClass::Claim, "{e}");
    }
}
