//! `mod schema`: the JSON Schema of `mod.toml` (draft 2020-12), printed: `api`'s, made beside the game's reader of
//! manifests ([`api::manifest::schema`]), so it says what this Longshot's reader takes. `mod init` and `mod types`
//! write the same to a mod's `types/mod.schema.json`, and name the served copy in its `mod.toml` (its `#:schema` line,
//! [`api::manifest::schema::URL`]). `mod schema map` prints a map's file's ([`content::plan::whole::SCHEMA`]).
//!
//! The result (`--output json`): `{"url", "schema"}`.

use std::ffi::OsString;

use api::manifest::schema;
use content::plan::whole;
use serde_json::json;

use crate::args::Args;
use crate::cx::BuilderCx;
use crate::error::{Error, Result};
use crate::out::Out;

/// Runs `mod schema [map]`.
pub(crate) fn run(args: &[OsString], _cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let a = Args::parse("schema", args, &[], &[])?;
    match a.at_most("schema", 1)? {
        [] => {}
        [what] if what.as_str() == "map" => {
            let schema: serde_json::Value = serde_json::from_str(whole::SCHEMA).unwrap_or_default();
            out.line(whole::SCHEMA.trim_end());
            out.result(json!({"url": whole::SCHEMA_URL, "schema": schema}));
            return Ok(());
        }
        _ => return Err(Error::Usage("mod schema [map]: mod.toml's, or a map's file's".into())),
    }
    let text = schema::text();
    out.line(text.trim_end());
    out.result(json!({"url": schema::URL, "schema": schema::schema()}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::testing::FakeBuilder;

    #[test]
    fn it_prints_the_schema() {
        let (r, text) = FakeBuilder::new("schema").run(&["schema"]);
        assert!(r.is_ok(), "{text}");
        let printed: serde_json::Value = serde_json::from_str(&text).expect("the schema, as JSON");
        assert_eq!(printed, api::manifest::schema::schema());
        let (r, text) = FakeBuilder::new("schema-map").run(&["schema", "map"]);
        assert!(r.is_ok() && text.trim_end() == content::plan::whole::SCHEMA.trim_end(), "{text}");
        let served = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../website/public/schemas/map.schema.json");
        let served = std::fs::read_to_string(served).expect("the site's copy").replace("\r\n", "\n");
        assert_eq!(served, content::plan::whole::SCHEMA.replace("\r\n", "\n"), "mod schema map > the site's copy");
        let (r, _) = FakeBuilder::new("schema-arg").run(&["schema", "extra"]);
        assert!(matches!(r, Err(crate::error::Error::Usage(_))));
    }
}
