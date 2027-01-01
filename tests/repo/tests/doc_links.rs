//! Links from page to page: every link of our own Markdown files that is no web address names a file or a folder that is
//! there and, after `#`, a heading of that page (GitHub's anchor for it). A heading renamed in one page breaks the
//! links of others, and nothing shows it until a reader follows one. The links of code to the docs: `doc_anchors.rs`.
use regex::Regex;
use repo_checks::{anchors_in, anchors_of, line_of, read, root, tracked, without_code};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

/// Pages this rule does not read: others' code, and the website's, whose links are its own addresses (its build checks
/// them).
const SKIP: [&str; 4] = ["third_party/", "gpu/vk/eden/", "gpu/vk/sirit/", "website/"];

/// `[text](target)` and `![text](target "title")`, the target alone or in `<>`, on the line of its bracket or the next.
static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\]\([ \t]*\n?[ \t>]*(?:<([^>\n]*)>|([^\s()]*(?:\([^\s()]*\)[^\s()]*)*))(?:\s+["'][^)]*)?\s*\)"#)
        .unwrap()
});
/// `[name]: target`, a line of its own, its target there or on the next one.
static NAMED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^ {0,3}\[[^\]\n]+\]:[ \t]*\n?[ \t]*(?:<([^>\n]*)>|([^\s>]+))").unwrap());
/// `mailto:`, `https://`, `//host`.
static ELSEWHERE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[A-Za-z][A-Za-z0-9+.-]*:|//)").unwrap());

/// The links of a page that stay in the repository, in its order: the line each starts at, the target. Code holds none.
fn links(text: &str) -> Vec<(usize, String)> {
    let text = without_code(text);
    let found = NAMED.captures_iter(&text).chain(INLINE.captures_iter(&text));
    let mut out: Vec<(usize, String)> = found
        .filter_map(|m| Some((line_of(&text, m.get(0)?.start()), m.get(1).or(m.get(2))?.as_str().to_owned())))
        .filter(|(_, t)| !t.is_empty() && !ELSEWHERE.is_match(t))
        .collect();
    out.sort();
    out
}

/// `target` as the page `from` writes it, from the root: its `.` and `..` walked. None: it leaves the repository.
fn resolve(from: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = if target.starts_with('/') { Vec::new() } else { from.split('/').collect() };
    parts.pop();
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => drop(parts.pop()?),
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

/// What is wrong with the link `target` of the page `from`, if anything.
fn wrong(from: &str, target: &str, heads: &mut BTreeMap<String, BTreeSet<String>>) -> Option<String> {
    let (path, anchor) = target.split_once('#').map_or((target, None), |(p, a)| (p, Some(a)));
    let path = path.split('?').next().unwrap_or("").replace("%20", " ");
    let page = if path.is_empty() {
        from.to_owned()
    } else {
        match resolve(from, &path) {
            Some(p) => p,
            None => return Some("leaves the repository".into()),
        }
    };
    if !root().join(&page).exists() {
        return Some(format!("{page} is not there"));
    }
    let anchor = anchor.filter(|a| !a.is_empty() && page.ends_with(".md"))?;
    let heads = heads.entry(page.clone()).or_insert_with(|| anchors_of(&page));
    (!heads.contains(anchor)).then(|| format!("{page} has no heading #{anchor}"))
}

#[test]
fn the_link_rule() {
    let page = "See [a](b.md#c), ![p](<d e.png>) and [w](https://x.y/z.md).\n\n```md\n[no](none.md)\n```\n`[no](none.md)` [t](f.md \"T\")\n\n[n]: g.md#h\n[p](q(r).md) [m](mailto:a@b)\n";
    let want = [(1, "b.md#c"), (1, "d e.png"), (6, "f.md"), (8, "g.md#h"), (9, "q(r).md")];
    assert_eq!(links(page), want.map(|(n, t)| (n, t.to_owned())));
    let wrapped = "a\n[guide](\n  missing.md)\n\n[n]:\n  gone.md\n~~~md\n[no](none.md)\n```\n[no](none.md)\n~~~\n[yes](<x y.md>\n\"T\")\n";
    let want = [(2, "missing.md"), (5, "gone.md"), (12, "x y.md")];
    assert_eq!(links(wrapped), want.map(|(n, t)| (n, t.to_owned())));
    let page = "# One `a/b`\n~~~md\n# Example\n~~~\n````\n```\n# Inner\n````\n`<a id=\"word\">` <a id=\"here\"></a>\n## One `a/b`\n";
    assert_eq!(anchors_in(page), ["one-ab", "here", "one-ab-1"].map(String::from).into());
    assert_eq!(resolve("docs/modding/a.md", "../dev/b.md").as_deref(), Some("docs/dev/b.md"));
    assert_eq!(resolve("README.md", "./docs/").as_deref(), Some("docs"));
    assert_eq!(resolve("README.md", "../x.md"), None);
    let mut heads = BTreeMap::new();
    let mut at = |t: &str| wrong("docs/modding/assets.md", t, &mut heads);
    assert_eq!(at("#models-from-gltf"), None);
    assert_eq!(at("files.md#typed-patches-changing-keys-not-whole-files"), None);
    assert_eq!(
        wrong("docs/dev/reference/profiles.md", "releases.md#recomplauncher-settings", &mut BTreeMap::new()),
        None
    );
    assert!(at("#no-such-heading").is_some_and(|w| w.contains("no heading")));
    assert!(at("none.md").is_some_and(|w| w.contains("not there")));
}

#[test]
fn every_link_between_pages_resolves() {
    let (mut bad, mut heads, mut pages, mut found) = (Vec::new(), BTreeMap::new(), 0, 0);
    for page in tracked().into_iter().filter(|f| f.ends_with(".md") && !SKIP.iter().any(|s| f.contains(s))) {
        pages += 1;
        for (line, target) in links(&read(&page)) {
            found += 1;
            if let Some(why) = wrong(&page, &target, &mut heads) {
                bad.push(format!("{page}:{line}: {target}: {why}"));
            }
        }
    }
    assert!(pages > 100 && found > 1000, "the rule looked at {pages} pages and {found} links: it reads too little");
    assert!(bad.is_empty(), "links between pages:\n  {}", bad.join("\n  "));
    println!("links between pages: {found} in {pages} pages, each resolves");
}
