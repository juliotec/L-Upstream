//! One slot per primary material in the game's own order. A contact uses
//! only checked indices and one atomic byte. No names or allocation at a site.
use super::{AtomicU8, Ordering, Selection, Tool, Tools};

struct Catalog {
    names: Vec<Option<String>>,
    tools: Vec<AtomicU8>,
    submaterials: u32,
}

impl Catalog {
    fn new(mut names: Vec<Option<String>>, submaterials: usize) -> Result<Self, String> {
        if names.is_empty() || names.len() > u32::MAX as usize || submaterials == 0 {
            return Err("invalid physics settings".into());
        }
        let submaterials = u32::try_from(submaterials).map_err(|_| "invalid submaterial count")?;
        for name in names.iter_mut().flatten() {
            name.make_ascii_lowercase();
        }
        Ok(Self { tools: (0..names.len()).map(|_| AtomicU8::new(0)).collect(), names, submaterials })
    }

    fn index(&self, name: &str) -> Option<usize> {
        let mut found =
            self.names.iter().enumerate().filter(|(_, s)| s.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(name)));
        let index = found.next()?.0;
        found.next().is_none().then_some(index)
    }
}

#[cfg(not(any(test, feature = "fake")))]
static CATALOG: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
#[cfg(any(test, feature = "fake"))]
thread_local! {
    static CATALOG: std::cell::RefCell<Option<Catalog>> = const { std::cell::RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&Catalog) -> R) -> Option<R> {
    #[cfg(not(any(test, feature = "fake")))]
    {
        CATALOG.get().map(f)
    }
    #[cfg(any(test, feature = "fake"))]
    {
        CATALOG.with_borrow(|c| c.as_ref().map(f))
    }
}

/// Resolve on first use, outside the impact and aim paths. Keep gaps in the
/// table so a nameless row never shifts later primary indices.
pub fn resolve(
    _main: &game_sites::MainThread,
    name: &str,
    read: impl FnOnce() -> Result<(Vec<Option<String>>, usize), String>,
) -> Result<bool, String> {
    if with(|_| ()).is_none() {
        let (names, count) = read()?;
        let table = Catalog::new(names, count)?;
        #[cfg(not(any(test, feature = "fake")))]
        let _ = CATALOG.set(table);
        #[cfg(any(test, feature = "fake"))]
        CATALOG.set(Some(table));
    }
    Ok(with(|c| c.index(name).is_some()).unwrap_or(false))
}

// A worker may have read the previous filtered tool mask before this publish.
// Store the unrestricted and material-specific bits together for each hit.
// Keep them separate so a withdrawal cannot enable a pending rule of the other kind.
pub(super) fn update(selection: &Selection, withdrawing: bool) {
    let unrestricted = selection.tools.0 & (Tool::Hookshot as u8 | Tool::Longshot as u8);
    with(|c| {
        for (name, mask) in c.names.iter().zip(&c.tools) {
            let filtered = name.as_ref().and_then(|n| selection.filters.get(n)).map_or(0, |t| t.0);
            let tools = unrestricted | (filtered << 2);
            if withdrawing {
                mask.fetch_and(tools, Ordering::AcqRel);
            } else {
                mask.store(tools, Ordering::Release);
            }
        }
    });
}

pub(super) fn row(pair: u64) -> Option<Tools> {
    with(|c| {
        if pair >> u32::BITS >= u64::from(c.submaterials) {
            return None;
        }
        Some(Tools(c.tools.get(pair as u32 as usize)?.load(Ordering::Acquire)))
    })?
}

/// The sight follows explicit material choices only.
pub(super) fn matches(tool: Tool, pair: u64) -> bool {
    row(pair).is_some_and(|r| r.filtered(tool))
}

#[cfg(feature = "fake")]
pub(super) fn reset() {
    CATALOG.set(None);
}

/// Define the primary collision names of a simulated world.
#[cfg(feature = "fake")]
pub fn test_materials(names: &[&str]) -> Result<(), String> {
    let c = Catalog::new(names.iter().map(|n| Some((*n).to_owned())).collect(), 1)?;
    if names.iter().any(|name| name.trim().is_empty() || c.index(name).is_none()) {
        return Err("expected distinct nonempty collision material names".into());
    }
    if let Some(same) = with(|old| old.names == c.names) {
        return if same { Ok(()) } else { Err("use a fresh game to change material names".into()) };
    }
    CATALOG.set(Some(c));
    Ok(())
}

#[cfg(feature = "fake")]
pub(super) fn test_pair(name: &str) -> Option<u64> {
    with(|c| c.index(name))?.map(|n| n as u64)
}

#[cfg(test)]
pub(super) fn fixture() {
    CATALOG.set(Some(Catalog::new(["fabric", "tile", "glass"].map(|s| Some(s.into())).into(), 7).unwrap()));
}

#[test]
fn grapple_material_names_preserve_indices_and_reject_ambiguity() {
    let c = Catalog::new(vec![Some("Floor".into()), None, Some("Fabric".into()), Some("FLOOR".into())], 2).unwrap();
    assert_eq!(c.index("floor"), None);
    assert_eq!(c.index("flooring"), None);
    assert_eq!(c.index("fabric"), Some(2));
    assert_eq!(c.index("Fabric"), Some(2));
    assert!(Catalog::new(vec![None], 0).is_err());
}
