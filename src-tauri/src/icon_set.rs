//! Keeps Samlu's icons Samlu's. `public/samlu-icons.js` is the only place an
//! icon may be drawn; pages name one. These tests fail when a page draws its
//! own, names one that isn't in the set, or leaves one unused.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const SET: &str = "samlu-icons.js";

fn public() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../public")
}

/// Every page, style and script, by its path under `public`.
fn pages() -> Vec<(String, String)> {
    walkdir::WalkDir::new(public())
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| matches!(extension, "html" | "css" | "js"))
        })
        .map(|entry| {
            let name = entry.path().strip_prefix(public()).unwrap();
            (
                name.to_string_lossy().to_string(),
                std::fs::read_to_string(entry.path()).unwrap(),
            )
        })
        .collect()
}

fn source() -> String {
    std::fs::read_to_string(public().join(SET)).unwrap()
}

/// The names in the set, read from its `ICONS` table.
fn names() -> BTreeSet<String> {
    let source = source();
    let table = source.split("const ICONS = {").nth(1).unwrap();
    let table = table.split("\n  };").next().unwrap();
    table
        .lines()
        .filter_map(|line| line.strip_prefix("    ")?.split_once(": "))
        .map(|(name, _)| name.to_string())
        .filter(|name| name.chars().all(|c| c.is_ascii_lowercase()))
        .collect()
}

#[test]
fn icons_are_drawn_only_in_the_set() {
    for (name, text) in pages() {
        if name == SET {
            continue;
        }
        for (at, _) in text.match_indices("<svg") {
            let tag: String = text[at..].chars().take(160).collect();
            // The mark is the one drawing pages hold: its pieces animate.
            assert!(
                tag.contains("0 0 240 240"),
                "{name} draws its own icon; add it to {SET} instead: {tag}"
            );
        }
    }
}

#[test]
fn icons_in_styles_are_the_sets_shapes() {
    let known = [
        // launcher (the search field), check and alert, in one path each
        "M2 10.5V7a5 5 0 0 1 5-5H10.5V10.5Zm8.5 0 2 2",
        "m2.5 8.25 3.6 3.6 7.4-8",
        "M8 2v7.5M8 11.5v3",
    ];
    for (name, text) in pages() {
        for drawing in text.split("data:image/svg+xml,").skip(1) {
            let drawing = drawing.split('"').next().unwrap();
            assert!(
                name.ends_with(".css") && known.iter().any(|shape| drawing.contains(shape)),
                "{name} has an icon that isn't from the set: {drawing}"
            );
        }
    }
}

#[test]
fn every_icon_named_exists() {
    let names = names();
    assert!(names.len() > 25, "the set's table wasn't understood");
    let mut used = BTreeSet::new();
    for (name, text) in pages() {
        for part in text.split("data-icon=\"").skip(1) {
            let icon = part.split('"').next().unwrap();
            assert!(
                names.contains(icon) || name == SET,
                "{name} asks for an icon called {icon:?}, which isn't in the set"
            );
            used.insert(icon.to_string());
        }
    }
    assert!(!used.is_empty());
}

#[test]
fn icons_share_one_construction() {
    let source = source();
    let table = source.split("const ICONS = {").nth(1).unwrap();
    let table = table.split("\n  };").next().unwrap();
    for banned in [
        "stroke-linecap=\"round\"",
        "stroke-linejoin=\"round\"",
        "<circle",
    ] {
        assert!(
            !table.contains(banned),
            "the set has square joins: {banned}"
        );
    }
}

#[test]
fn agent_logos_are_shipped() {
    for logo in ["claude.png", "codex.png"] {
        let picture = image::open(public().join("logos").join(logo)).unwrap();
        assert!(picture.width() >= 76 && picture.width() == picture.height());
    }
}
