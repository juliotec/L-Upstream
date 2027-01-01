//! The sky of a map of the mod's (`map`'s `sky`): that of one of the game's maps, in place of its base's.
//!
//! A map's parameters name its sky in four places ([`KEYS`]). The world manager is where the day is: the time tables of
//! palettes (the sun's, the sky's and the air's colours at each hour), the sun and the moon. A dungeon's has one palette
//! and no hours, so a field's sky over a dungeon's world would stay as it is at every hour.

use super::outputs::GameFiles;
use crate::byml::Dict;

/// What a map's parameters say of its sky: the models and the light it is made of, its clouds, its air (dust, leaves,
/// embers) and the world manager its day is in.
const KEYS: [&str; 4] = ["EnvSetName", "CloudEnvType", "EnvEffectType", "WorldMgrName"];

/// A map's parameters with the sky of the game's map `sky`, when it names one.
pub(super) fn set(root: &mut Dict, sky: Option<&str>, game: Option<&dyn GameFiles>) -> Result<(), String> {
    if let (Some(sky), Some(game)) = (sky, game) {
        let theirs = super::settings::params_of(game, sky).map_err(|why| format!("its sky: {why}"))?;
        for key in KEYS {
            // (a map with no clouds of its own says none: what the map it is like says would be another sky's)
            match theirs.get(key) {
                Some(v) => root.set(key, v.clone()),
                None => _ = root.remove(key),
            }
        }
    }
    Ok(())
}
