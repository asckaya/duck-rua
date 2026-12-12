//! Documentation hygiene: every relative link resolves, every `.md` is reachable from an index,
//! and no index promises a file that is not there.
//!
//! This is the part of `cargo xtask docs` that no off-the-shelf link checker does: a tool can tell
//! you a link is broken, but only this repository knows which two files are the indexes.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

/// The two files a document may be reached from.
const INDEXES: [&str; 2] = ["README.md", "docs/README.md"];

pub fn check(root: &Path) -> Result<()> {
    let documents = tracked_markdown(root)?;
    let mut problems = Vec::new();

    for document in &documents {
        check_links(root, document, &mut problems);
    }
    check_reachable(root, &documents, &mut problems);
    check_index_promises(root, &mut problems);

    if problems.is_empty() {
        println!("docs-check: ok ({} documents)", documents.len());
        return Ok(());
    }
    for problem in &problems {
        println!("{problem}");
    }
    println!("docs-check: failed");
    anyhow::bail!("{} documentation problem(s)", problems.len())
}

/// Every `.md` git knows about, minus the build outputs.
fn tracked_markdown(root: &Path) -> Result<Vec<PathBuf>> {
    let listing = Command::new("git")
        .current_dir(root)
        .args(["ls-files", "-z", "--", "*.md"])
        .output()
        .context("running `git ls-files`")?;
    anyhow::ensure!(
        listing.status.success(),
        "`git ls-files` failed: is this a repository?"
    );

    let mut documents: Vec<PathBuf> = listing
        .stdout
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8_lossy(entry).into_owned())
        .filter(|path| !path.starts_with("target/") && !path.starts_with("web/node_modules/"))
        .map(PathBuf::from)
        .collect();
    documents.sort();
    Ok(documents)
}

/// 1. A relative link points at a file that exists, and at an anchor that exists inside it.
fn check_links(root: &Path, document: &Path, problems: &mut Vec<String>) {
    let text = match fs::read_to_string(root.join(document)) {
        Ok(text) => text,
        Err(error) => {
            problems.push(format!("unreadable: {} ({error})", document.display()));
            return;
        }
    };

    for link in links(&text) {
        let (target, anchor) = match link.split_once('#') {
            Some((target, anchor)) => (target, Some(anchor)),
            None => (link.as_str(), None),
        };
        // A link that stays inside this page is an anchor on this page.
        let target = if target.is_empty() {
            document
        } else {
            Path::new(target)
        };
        if link.starts_with("http://")
            || link.starts_with("https://")
            || link.starts_with("mailto:")
            || link.starts_with('/')
        {
            continue;
        }
        let resolved = if target.is_absolute() {
            root.join(target.strip_prefix("/").unwrap_or(target))
        } else {
            document.parent().unwrap_or(Path::new("")).join(target)
        };
        let resolved = normalize(&resolved);
        if !resolved.exists() {
            problems.push(format!("dangling: {} -> {link}", document.display()));
            continue;
        }
        if let Some(anchor) = anchor.filter(|anchor| !anchor.is_empty()) {
            let headings = match fs::read_to_string(&resolved) {
                Ok(text) => slugs(&text),
                // Only markdown has headings to check; a link into a PNG with a fragment is fine.
                Err(_) => continue,
            };
            if !headings.contains(anchor) {
                problems.push(format!(
                    "dangling anchor: {} -> {link} (no heading `{anchor}` in {})",
                    document.display(),
                    resolved.strip_prefix(root).unwrap_or(&resolved).display()
                ));
            }
        }
    }
}

/// `a/./b` and `a/../b` are the same file to every filesystem, and OS calls are allowed to differ
/// about the first of those. Normalising keeps `exists()` honest.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// 2. A document nobody links from an index is a document nobody reads.
fn check_reachable(root: &Path, documents: &[PathBuf], problems: &mut Vec<String>) {
    let index_text: String = INDEXES
        .iter()
        .filter_map(|index| fs::read_to_string(root.join(index)).ok())
        .collect();

    for document in documents {
        let shown = document.display().to_string();
        if INDEXES.contains(&shown.as_str()) {
            continue;
        }
        // A document is reachable if an index names it, by path or by bare file name: a reader
        // clicks `sim.md` and gets `docs/zh-CN/sim.md` whether the link spells out the directory
        // or not.
        let name = document
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        if !(index_text.contains(shown.as_str()) || index_text.contains(name.as_ref())) {
            problems.push(format!(
                "unreachable: {shown} (link it from README.md or docs/README.md)"
            ));
        }
    }
}

/// 3. The index must not promise files that are not there.
fn check_index_promises(root: &Path, problems: &mut Vec<String>) {
    let index = root.join(INDEXES[1]);
    let Ok(text) = fs::read_to_string(&index) else {
        return;
    };
    let promised: BTreeSet<String> = links(&text)
        .into_iter()
        .map(|link| link.split('#').next().unwrap_or_default().to_owned())
        .filter(|link| link.ends_with(".md"))
        .collect();

    for link in promised {
        let resolved = if let Some(rest) = link.strip_prefix("../") {
            root.join(rest)
        } else {
            index.parent().unwrap_or(root).join(&link)
        };
        if !resolved.exists() {
            let shown = resolved
                .strip_prefix(root)
                .unwrap_or(&resolved)
                .display()
                .to_string();
            problems.push(format!("docs/README.md names a missing file: {shown}"));
        }
    }
}

/// Every `](target)` in the file, outside fenced code blocks.
fn links(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find("](") {
            rest = &rest[start + 2..];
            let Some(end) = rest.find(')') else { break };
            found.push(
                rest[..end]
                    .trim()
                    .trim_matches('<')
                    .trim_matches('>')
                    .to_owned(),
            );
            rest = &rest[end..];
        }
    }
    found
}

/// The anchors a GitHub-rendered page offers, in the form a link would use.
fn slugs(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let heading = line.trim_start().strip_prefix('#')?;
            let heading = heading.trim_start_matches('#').trim();
            let mut slug = String::with_capacity(heading.len());
            for character in heading.chars() {
                match character {
                    ' ' => slug.push('-'),
                    c if c.is_alphanumeric() || c == '-' || c == '_' => {
                        slug.push(c.to_lowercase().next().unwrap_or(c))
                    }
                    _ => {}
                }
            }
            Some(slug)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found_and_fenced_blocks_are_not() {
        let text = "see [a](docs/a.md) and [b](./b.md#x)\n```\n[x](nope.md)\n```\n";
        assert_eq!(links(text), vec!["docs/a.md", "./b.md#x"]);
    }

    #[test]
    fn slugs_follow_what_a_reader_would_type() {
        let headings = slugs("# Stop reasons\n## 端口\n# `code` and *emphasis*\n");
        assert!(headings.contains("stop-reasons"));
        assert!(headings.contains("端口"));
        assert!(headings.contains("code-and-emphasis"));
    }

    #[test]
    fn normalising_climbs_out_of_a_directory() {
        assert_eq!(
            normalize(Path::new("docs/zh-CN/../../README.md")),
            PathBuf::from("README.md")
        );
        assert_eq!(
            normalize(Path::new("docs/./pages.md")),
            PathBuf::from("docs/pages.md")
        );
    }
}
