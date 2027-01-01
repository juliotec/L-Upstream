//! The rules guide (docs/modding/rules.md) names every field a damage rule has, in the section that lists them ("A
//! rule"): the schema's records `DamageRule`, `DamageWhere` and `DamageSource` (games/oot/modapi/schema/types.toml),
//! which the API's types and the reference are made from. A field added to the schema is in the reference at the next
//! build; this keeps it from being left out of the guide. A test alone, in the crate's own as `flag_names.rs` is.
use std::path::Path;

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(rel);
    String::from_utf8(std::fs::read(&path).unwrap_or_else(|e| panic!("{rel}: {e}"))).expect("UTF-8")
}

/// The names of a schema record's fields, in its order.
fn fields(schema: &toml::Table, record: &str) -> Vec<String> {
    let records = schema["record"].as_array().expect("the schema's records");
    let r = records
        .iter()
        .find(|r| r.get("name").and_then(toml::Value::as_str) == Some(record))
        .unwrap_or_else(|| panic!("no record {record} in the schema"));
    let fields = r["fields"].as_array().expect("its fields");
    assert!(!fields.is_empty(), "{record} has no field");
    fields.iter().map(|f| f["name"].as_str().expect("a field's name").to_owned()).collect()
}

/// A guide's section: from its `## ` heading to the next one (the guide's other sections name other rules' fields).
fn section<'a>(guide: &'a str, heading: &str) -> &'a str {
    let start = guide.find(heading).unwrap_or_else(|| panic!("no section {heading:?} in the guide"));
    let rest = &guide[start + heading.len()..];
    &rest[..rest.find("\n## ").unwrap_or(rest.len())]
}

#[test]
fn the_guide_names_every_field_of_a_damage_rule() {
    let schema: toml::Table = toml::from_str(&read("games/oot/modapi/schema/types.toml")).expect("TOML");
    let guide = read("docs/modding/rules.md");
    let rule = section(&guide, "\n## A rule\n");
    // (as the section's table writes them: a rule's own field as `scale`, a field of its `where` as `where.target`, a
    //  field of `where.source` as `type`. `where` itself is its fields')
    let own = fields(&schema, "DamageRule");
    let mut asked: Vec<String> = own.iter().filter(|f| *f != "where").map(|f| format!("`{f}`")).collect();
    asked.extend(fields(&schema, "DamageWhere").iter().map(|f| format!("`where.{f}`")));
    asked.extend(fields(&schema, "DamageSource").iter().map(|f| format!("`{f}`")));
    let missing: Vec<&String> = asked.iter().filter(|a| !rule.contains(a.as_str())).collect();
    assert!(
        missing.is_empty(),
        "docs/modding/rules.md (\"A rule\") does not name {missing:?}, which a damage rule has"
    );
}
