//! What a game's code uses that the host does not have ([`Index::missing`]; `longshot-builder dev missing`): functions of
//! the console's SDK, and of its graphics library, NVN.

use crate::index::{Index, Result};
use image::Hook;
use std::collections::{BTreeSet, HashSet};

/// A function the game uses and the host does not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    /// The service it is of: its C++ namespace, or `nvn`.
    pub service: String,
    /// Its name, without its arguments.
    pub name: String,
    /// The SDK's symbol; none for an NVN function, which the game asks for by its name.
    pub symbol: Option<String>,
    /// In how many places the game uses it.
    pub uses: usize,
}

/// `nn::audio::Foo` of `_ZN2nn5audio3FooE...` and `foo` of `_Z3foo...` (the arguments left out); any other as it is.
pub fn cpp_name(symbol: &str) -> String {
    let Some(rest) = symbol.strip_prefix("_Z") else { return symbol.into() };
    let nested = rest.strip_prefix('N');
    let mut rest = nested.unwrap_or(rest);
    rest = rest.strip_prefix('K').unwrap_or(rest);
    let mut parts = Vec::new();
    while nested.is_some() || parts.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let Some(part) = rest[..digits].parse().ok().and_then(|n: usize| rest[digits..].get(..n)) else { break };
        parts.push(part);
        rest = &rest[digits + part.len()..];
    }
    if parts.is_empty() { symbol.into() } else { parts.join("::") }
}

impl Index {
    /// Whether the game's own modules call the SDK function `symbol`, one of `imports`.
    pub fn calls_import(&self, imports: &[Hook], symbol: &str) -> Result<bool> {
        let of_sdk: HashSet<u64> = self.functions()?.iter().filter(|f| f.module == "sdk").map(|f| f.entry).collect();
        let calls = self.calls_table()?;
        let mut hooks = imports.iter().filter(|h| h.sym == symbol);
        Ok(hooks.any(|h| calls.to(h.addr).any(|c| !of_sdk.contains(&c.caller))))
    }

    /// What the game uses of `imports` (the SDK functions its modules import, at their guest addresses) and of NVN that
    /// the host does not have, the most used first. `sdk`: the C names of the SDK functions it has; `nvn`: its NVN
    /// functions. An SDK function's uses are its calls outside the SDK's own module; an NVN one's, the places that read
    /// the pointer the game got for its name at the start.
    pub fn missing(&self, imports: &[Hook], sdk: &BTreeSet<String>, nvn: &BTreeSet<String>) -> Result<Vec<Missing>> {
        let of_sdk: HashSet<u64> = self.functions()?.iter().filter(|f| f.module == "sdk").map(|f| f.entry).collect();
        let calls = self.calls_table()?;
        let mut out = Vec::new();
        for hook in imports {
            let name = cpp_name(&hook.sym);
            if sdk.contains(&hook.name) || nvn.contains(&name) {
                continue;
            }
            let service = match name.rsplit_once("::") {
                Some((service, _)) => service,
                None if name.starts_with("nvn") => "nvn",
                None => "",
            };
            out.push(Missing {
                service: service.into(),
                uses: calls.to(hook.addr).filter(|c| !of_sdk.contains(&c.caller)).count(),
                symbol: Some(hook.sym.clone()),
                name,
            });
        }
        let refs = self.refs()?;
        let nvn_name = |s: &str| s.strip_prefix("nvn").is_some_and(|s| s.starts_with(|c: char| c.is_ascii_uppercase()));
        for (at, name) in self.strings_table()?.iter().filter(|(_, s)| nvn_name(s) && !nvn.contains(s)) {
            // (the loader keeps each pointer right after it asked for it: its next reference is the variable's)
            let kept = refs.windows(2).filter(|w| w[0].target == *at && w[0].kind == "addr");
            let uses = kept
                .filter(|w| w[1].f == w[0].f && w[1].kind != "addr")
                .map(|w| refs.iter().filter(|r| r.target == w[1].target && r.f != w[1].f).count())
                .sum();
            out.push(Missing { service: "nvn".into(), name: name.clone(), symbol: None, uses });
        }
        out.retain(|m| m.uses > 0);
        out.sort_by(|a, b| (b.uses, &a.name).cmp(&(a.uses, &b.name)));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::scratch;

    /// A game of its own: a loader that asks for three NVN functions by name and keeps each pointer, a function that
    /// calls through two of them and calls SDK functions, and the SDK's own call, which is not the game's.
    #[test]
    fn what_the_game_uses_and_the_host_lacks() {
        let d = scratch("missing");
        let file = |name: &str, lines: &[&str]| std::fs::write(d.join(name), lines.join("\n")).unwrap();
        file("functions.tsv", &["1000\t9\t0\tmain\t", "2000\t9\t0\tsubsdk0\t", "9000\t9\t0\tsdk\t"]);
        file(
            "calls.tsv",
            &["2000\t2000\tbl\t100\t0", "2000\t2004\tbl\t200\t0", "2000\t2008\ttail\t200\t0", "9000\t9000\tbl\t300\t0"],
        );
        file("strings.tsv", &["a000\t\"nvnQueuePresent\"", "a100\t\"nvnQueueSubmit\"", "a200\t\"nvnQueueFinish\""]);
        file(
            "refs.tsv",
            &[
                "1000\t1000\taddr\ta000",
                "1000\t1004\tstore\tb000",
                "1000\t1008\taddr\ta100",
                "1000\t100c\tstore\tb008",
                "1000\t1010\taddr\ta200",
                "1000\t1014\tstore\tb010",
                "2000\t200c\tload\tb000",
                "2000\t2010\tload\tb008",
            ],
        );
        let import = |addr, sym: &str| Hook { addr, name: format!("imp_{sym}"), sym: sym.into() };
        let imports = [
            import(0x100, "_ZN2nn5audio4PlayEv"),
            import(0x200, "_ZN2nn5audio6RecordEPKvm"),
            import(0x300, "_ZN2nn3ldn4ScanEv"),
        ];
        let calls = |symbol: &str| Index::open(&d).unwrap().calls_import(&imports, symbol).unwrap();
        assert!(calls("_ZN2nn5audio4PlayEv") && !calls("_ZN2nn3ldn4ScanEv"), "the SDK's own call is not the game's");
        let sdk = BTreeSet::from(["imp__ZN2nn5audio4PlayEv".to_string()]);
        let nvn = BTreeSet::from(["nvnQueuePresent".to_string()]);
        let missing = |service: &str, name: &str, symbol: Option<&str>, uses| Missing {
            service: service.into(),
            name: name.into(),
            symbol: symbol.map(str::to_string),
            uses,
        };
        assert_eq!(
            Index::open(&d).unwrap().missing(&imports, &sdk, &nvn).unwrap(),
            [
                missing("nn::audio", "nn::audio::Record", Some("_ZN2nn5audio6RecordEPKvm"), 2),
                missing("nvn", "nvnQueueSubmit", None, 1),
            ]
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_symbol_s_name() {
        for (symbol, name) in [
            ("_ZNK2nn3hid4Pad23GetEv", "nn::hid::Pad2::Get"),
            ("_Z8nvnThing3FooPv", "nvnThing"),
            ("nvnQueuePresent", "nvnQueuePresent"),
            ("_ZTV3Foo", "_ZTV3Foo"),
            ("_ZN99999999999999999999xE", "_ZN99999999999999999999xE"),
        ] {
            assert_eq!(cpp_name(symbol), name);
        }
    }
}
