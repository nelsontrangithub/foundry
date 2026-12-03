use super::*;
use crate::obsidian::vault::tests::{scanned, vault};
use crate::obsidian::MAX_ENTRIES;

fn resolved(index: &VaultIndex, target: &str) -> Option<String> {
    index.resolve(target).map(|n| n.relative.clone())
}

#[test]
fn wikilinks_resolve_by_name_case_insensitively_and_prefer_the_shortest_path() {
    let dir = vault(&["Idea.md", "Archive/Old/Idea.md"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(resolved(&index, "idea").as_deref(), Some("Idea.md"));
    assert_eq!(resolved(&index, "IDEA.MD").as_deref(), Some("Idea.md"));
}

#[test]
fn equal_length_matches_pick_the_lexicographically_smaller_path() {
    let dir = vault(&["b/Idea.md", "a/Idea.md"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(resolved(&index, "Idea").as_deref(), Some("a/Idea.md"));
}

#[test]
fn folder_qualified_and_extension_links_resolve_exactly() {
    let dir = vault(&["Idea.md", "Archive/Old/Idea.md"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(
        resolved(&index, "Archive/Old/Idea").as_deref(),
        Some("Archive/Old/Idea.md")
    );
    assert_eq!(
        resolved(&index, "archive/old/idea.md").as_deref(),
        Some("Archive/Old/Idea.md")
    );
    assert_eq!(resolved(&index, "Idea.md").as_deref(), Some("Idea.md"));
    assert_eq!(resolved(&index, "Old/Idea"), None);
}

#[test]
fn heading_suffix_is_ignored_for_resolution() {
    let dir = vault(&["Idea.md"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(resolved(&index, "Idea#Plan").as_deref(), Some("Idea.md"));
    assert_eq!(split_target("Idea#Plan"), ("Idea", Some("Plan")));
    assert_eq!(split_target("Idea"), ("Idea", None));
}

#[test]
fn embeds_resolve_files_by_name_anywhere_in_the_vault() {
    let dir = vault(&["Projects/b.md", "assets/pic.png", "Projects/deep/pic.png"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    let found = index.resolve_file("pic.png", "Projects/b.md").unwrap();
    assert_eq!(found, dir.path().join("assets/pic.png"));
}

#[test]
fn embeds_prefer_the_note_folder_then_vault_relative_paths() {
    let dir = vault(&["Projects/b.md", "assets/pic.png", "Projects/pic.png"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(
        index.resolve_file("pic.png", "Projects/b.md").unwrap(),
        dir.path().join("Projects/pic.png")
    );
    assert_eq!(
        index
            .resolve_file("assets/pic.png", "Projects/b.md")
            .unwrap(),
        dir.path().join("assets/pic.png")
    );
    assert_eq!(
        index.resolve_file("Idea", "b.md"),
        None,
        "unknown embeds do not resolve"
    );
}

#[test]
fn note_embeds_resolve_to_their_file() {
    let dir = vault(&["Idea.md", "Projects/b.md"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(
        index.resolve_file("Idea.md", "Projects/b.md").unwrap(),
        dir.path().join("Idea.md")
    );
}

#[test]
fn unknown_targets_and_parent_escapes_do_not_resolve() {
    let dir = vault(&["Idea.md", "assets/pic.png"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert!(index.resolve("../x").is_none());
    assert!(index.resolve("/etc/hosts").is_none());
    assert!(index.resolve("Nope").is_none());
    assert!(index.resolve_file("../pic.png", "Idea.md").is_none());
    assert!(index.resolve_file("/etc/hosts", "Idea.md").is_none());
    assert!(index
        .resolve_file("assets/../assets/pic.png", "Idea.md")
        .is_none());
}

/// The linear resolver the lookups replaced, kept as the reference they must match.
fn reference_resolve<'a>(index: &'a VaultIndex, target: &str) -> Option<&'a VaultNote> {
    let target = split_target(target).0.trim();
    if target.is_empty() || escapes_vault(target) {
        return None;
    }
    let wanted = without_md(target).to_lowercase();
    let qualified = target.contains('/');
    index
        .notes
        .iter()
        .filter(|note| {
            if qualified {
                without_md(&note.relative).to_lowercase() == wanted
            } else {
                note.name.to_lowercase() == wanted
            }
        })
        .min_by(|a, b| {
            a.relative
                .len()
                .cmp(&b.relative.len())
                .then_with(|| a.relative.cmp(&b.relative))
        })
}

/// The linear embed resolver the lookups replaced.
fn reference_resolve_file(index: &VaultIndex, target: &str, from: &str) -> Option<PathBuf> {
    let target = target.trim();
    if target.is_empty() || escapes_vault(target) {
        return None;
    }
    let known = |relative: &str| {
        index
            .files
            .binary_search_by(|f| crate::obsidian::vault::path_order(f, relative))
            .is_ok()
            || index.note(relative).is_some()
    };
    let beside = match from.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{target}"),
        None => target.to_owned(),
    };
    let found = [beside, target.to_owned()]
        .into_iter()
        .find(|candidate| known(candidate))
        .or_else(|| {
            let leaf = target.rsplit('/').next().unwrap_or(target).to_lowercase();
            index
                .files
                .iter()
                .chain(index.notes.iter().map(|n| &n.relative))
                .filter(|path| path.rsplit('/').next().unwrap_or(path).to_lowercase() == leaf)
                .min_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)))
                .cloned()
        })?;
    Some(index.root.join(found))
}

fn note_at(relative: &str) -> VaultNote {
    let leaf = relative.rsplit('/').next().unwrap();
    VaultNote {
        relative: relative.to_owned(),
        name: leaf[..leaf.len() - 3].to_owned(),
        bytes: 0,
    }
}

/// Case variants that coexist only on a case-sensitive volume, duplicate names in several
/// folders, both extension cases, and names whose case folding is not one-to-one.
fn mixed_index() -> VaultIndex {
    let notes = [
        "Idea.md",
        "idea.md",
        "Archive/Idea.md",
        "Archive/Old/IDEA.md",
        "b/Idea.md",
        "a/Idea.md",
        "Plan.MD",
        "Projects/Plan.md",
        "Projects/plan.MD",
        "Projects/Roadmap.md",
        "My Note.md",
        "Deep/er/My Note.md",
        "ΣΑΣ.md",
        "Greek/σας.md",
        "straße.md",
        "STRASSE.md",
        "x/Ünïcode.md",
        "pic.png.md",
    ];
    let files = [
        "assets/pic.png",
        "Projects/pic.png",
        "PIC.PNG",
        "assets/Doc.pdf",
        "b/IDEA.png",
        "Deep/er/pic.png",
        "Idea",
    ];
    VaultIndex::new(
        PathBuf::from("/vault"),
        notes.iter().map(|n| note_at(n)).collect(),
        vec!["Archive".into(), "assets".into(), "b".into()],
        files.iter().map(|f| f.to_string()).collect(),
        false,
    )
}

fn targets(index: &VaultIndex) -> Vec<String> {
    let mut bases: Vec<String> = Vec::new();
    for note in &index.notes {
        bases.push(note.name.clone());
        bases.push(note.relative.clone());
        bases.push(without_md(&note.relative).to_owned());
        if let Some((_, rest)) = note.relative.split_once('/') {
            bases.push(rest.to_owned());
        }
    }
    for file in &index.files {
        bases.push(file.clone());
        bases.push(file.rsplit('/').next().unwrap().to_owned());
    }
    bases.extend(
        [
            "Ghost",
            "Archive/Ghost",
            "",
            "/Idea",
            "../Idea",
            "Archive/../Idea",
            "Archive/",
            "./Idea",
            "#only",
            "Idea#",
        ]
        .map(str::to_owned),
    );
    let cases: [fn(&str) -> String; 4] =
        [str::to_owned, str::to_uppercase, str::to_lowercase, |s| {
            s.chars()
                .enumerate()
                .flat_map(|(i, c)| {
                    let flipped: Vec<char> = if i % 2 == 0 {
                        c.to_uppercase().collect()
                    } else {
                        c.to_lowercase().collect()
                    };
                    flipped
                })
                .collect()
        }];
    let mut out = Vec::new();
    for base in &bases {
        for case in cases {
            let cased = case(base);
            for suffix in ["", ".md", ".MD"] {
                for tail in ["", "#Heading", "#^block", "|alias", " "] {
                    out.push(format!("{cased}{suffix}{tail}"));
                    out.push(format!(" {cased}{suffix}{tail}"));
                }
            }
        }
    }
    out
}

#[test]
fn lookups_resolve_exactly_as_the_linear_reference() {
    let index = mixed_index();
    let targets = targets(&index);
    assert!(targets.len() > 5_000, "{}", targets.len());
    let mut resolved = 0;
    for target in &targets {
        let expected = reference_resolve(&index, target).map(|n| n.relative.as_str());
        assert_eq!(
            index.resolve(target).map(|n| n.relative.as_str()),
            expected,
            "resolve {target:?}"
        );
        resolved += usize::from(expected.is_some());
        for from in [
            "",
            "Idea.md",
            "Projects/b.md",
            "Deep/er/x.md",
            "assets/y.md",
        ] {
            assert_eq!(
                index.resolve_file(target, from),
                reference_resolve_file(&index, target, from),
                "resolve_file {target:?} from {from:?}"
            );
        }
    }
    // The inputs reach both outcomes, so the comparison is not vacuous.
    assert!(resolved > 1_000 && resolved < targets.len(), "{resolved}");
}

#[test]
fn name_links_read_the_lookup_built_with_the_index_not_the_note_list() {
    let dir = vault(&["Idea.md", "Archive/Old/Idea.md"]);
    let mut index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    // Blank every note name after the scan: a walk over the names would now find nothing,
    // while the lookup the scan built still answers.
    for note in &mut index.notes {
        note.name.clear();
    }
    assert_eq!(resolved(&index, "idea").as_deref(), Some("Idea.md"));
    assert_eq!(resolved(&index, "IDEA.md#Plan").as_deref(), Some("Idea.md"));
}
