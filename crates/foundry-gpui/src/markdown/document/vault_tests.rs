use super::*;
use foundry_core::obsidian::{VaultIndex, VaultNote};
use std::path::PathBuf;

fn index() -> VaultIndex {
    let note = |relative: &str| VaultNote {
        relative: relative.into(),
        name: relative
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".md")
            .into(),
        bytes: 0,
    };
    VaultIndex::new(
        PathBuf::from("/vault"),
        vec![
            note("Ideas/Idea.md"),
            note("Ideas/My Note.md"),
            note("Ideas/Odd%FF.md"),
            note("Ideas/Sibling.md"),
            note("Ideas/sub/Deep.md"),
            note("Plan.md"),
            note("Projects/Roadmap.md"),
        ],
        vec!["assets".into(), "Ideas".into(), "Projects".into()],
        vec![
            "assets/doc.pdf".into(),
            "assets/My Pic.png".into(),
            "assets/pic.png".into(),
        ],
        false,
    )
}

/// Every run that carries a link or is muted, as (text, link, muted).
fn links(doc: &Document) -> Vec<(String, Option<String>, bool)> {
    let mut out = Vec::new();
    for row in &doc.rows {
        let Row::Markdown(row) = row else { continue };
        assert!(!row.infer_file_links);
        let mut inspect = |runs: &[markdown_model::InlineRun]| {
            for run in runs {
                if run.style.link.is_some() || run.style.muted {
                    out.push((run.text.clone(), run.style.link.clone(), run.style.muted));
                }
            }
        };
        match &row.part {
            Part::Text { runs, .. } => inspect(runs),
            Part::Table { cells, .. } => cells.iter().flatten().for_each(|runs| inspect(runs)),
            _ => {}
        }
    }
    out
}

fn link(text: &str, url: &str) -> (String, Option<String>, bool) {
    (text.into(), Some(url.into()), false)
}

/// One line per row: what it draws and where its links and images point.
fn describe(row: &Row) -> String {
    match row {
        Row::Properties(properties) => {
            let pairs: Vec<_> = properties
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            format!("properties {}", pairs.join("; "))
        }
        Row::Image {
            source: ImageSource::Resource(gpui::Resource::Path(path)),
            alt,
        } => format!("image {} ({alt})", path.display()),
        Row::Image {
            source: ImageSource::Resource(gpui::Resource::Uri(_)),
            alt,
        } => format!("remote image ({alt})"),
        Row::Image { .. } => "other image".into(),
        Row::Missing(error) => format!("missing {error}"),
        Row::Markdown(row) => match &row.part {
            Part::Text { runs, heading } => {
                let text: String = runs
                    .iter()
                    .map(|run| match &run.style.link {
                        Some(link) => format!("[{}]({link})", run.text),
                        None => run.text.clone(),
                    })
                    .collect();
                format!("h{heading} {text}")
            }
            Part::Rule => "rule".into(),
            _ => "other".into(),
        },
    }
}

#[gpui::test]
fn vault_document_links_resolved_wikilinks_and_mutes_unresolved_ones(
    cx: &mut gpui::TestAppContext,
) {
    let text = "See [[Idea|my idea]], [[Plan#Goals]] and [[Ghost]].\n\n| Link |\n| --- |\n| [[Projects/Roadmap]] |\n\n[[My%20Note]]";
    let doc = cx.new(|cx| Document::vault(text, "Ideas/Today.md", &index(), cx));
    doc.read_with(cx, |doc, _| {
        assert_eq!(
            links(doc),
            [
                link("my idea", "vault:Ideas/Idea.md"),
                link("Plan#Goals", "vault:Plan.md"),
                ("Ghost".into(), None, true),
                link("Projects/Roadmap", "vault:Projects/Roadmap.md"),
                // Wikilinks name notes as written; only Markdown links decode.
                ("My%20Note".into(), None, true),
            ]
        );
    });
}

#[gpui::test]
fn vault_document_renders_frontmatter_as_properties_and_resolves_embeds(
    cx: &mut gpui::TestAppContext,
) {
    let text = "---\ntitle: Plan\ntags:\n  - a\n  - b\n---\n# Heading\n\n![[pic.png]]\n\n![[missing.png]]\n\n![[Plan]]\n\n![remote](https://example.com/x.png)\n\n![](assets/My%20Pic.png)\n\n![up](../assets/pic.png)\n\n![](../elsewhere/pic.png)\n\n![](../../outside.png)\n\n![](sub/Deep.md)\n\n![[sub/Deep.md]]\n\n![](../Plan.md)\n\n![[doc.pdf]]\n\nBody\n\n---\nlate: x\n---\n";
    let doc = cx.new(|cx| Document::vault(text, "Ideas/Today.md", &index(), cx));
    doc.read_with(cx, |doc, _| {
        assert_eq!(
            doc.rows.iter().map(describe).collect::<Vec<_>>(),
            [
                "properties title=Plan; tags=a, b",
                "h1 Heading",
                "image /vault/assets/pic.png (pic.png)",
                "missing Image not found in vault: missing.png",
                "h0 [Plan](vault:Plan.md)",
                "remote image (remote)",
                // Markdown embeds decode `%20`.
                "image /vault/assets/My Pic.png ()",
                // `..` resolves from the note's folder to an exact vault file,
                // never to a same-named file elsewhere, and never outside.
                "image /vault/assets/pic.png (up)",
                "missing Image not found in vault: ../elsewhere/pic.png",
                "missing Image not found in vault: ../../outside.png",
                // An embedded note, found beside this one or through `..`,
                // is a link to it rather than an image.
                "h0 [Deep](vault:Ideas/sub/Deep.md)",
                "h0 [sub/Deep.md](vault:Ideas/sub/Deep.md)",
                "h0 [Plan](vault:Plan.md)",
                // A vault file the image row can't draw says so.
                "missing Can't preview doc.pdf here",
                "h0 Body",
                // A dashed block after the opening one is ordinary Markdown.
                "rule",
                "h2 late: x",
            ]
        );
    });
}

#[gpui::test]
fn a_byte_order_mark_does_not_hide_the_frontmatter(cx: &mut gpui::TestAppContext) {
    // Windows editors save UTF-8 with a leading byte-order mark; the file keeps it.
    let text = "\u{feff}---\ntitle: Plan\n---\n# Heading\n";
    let doc = cx.new(|cx| Document::vault(text, "Plan.md", &index(), cx));
    doc.read_with(cx, |doc, _| {
        assert_eq!(
            doc.rows.iter().map(describe).collect::<Vec<_>>(),
            ["properties title=Plan", "h1 Heading"]
        );
    });
}

#[gpui::test]
fn vault_document_drops_non_vault_file_links(cx: &mut gpui::TestAppContext) {
    let text = "[x](/etc/hosts) [f](file:///etc/hosts) [up](../../outside.md) [r](../Projects/Roadmap.md) [s](Sibling.md#Part) [root](Plan.md) [enc](My%20Note.md#Part%201) [odd](Odd%FF.md) [web](https://example.com) [mail](mailto:a@example.com) `src/main.rs`";
    let doc = cx.new(|cx| Document::vault(text, "Ideas/Today.md", &index(), cx));
    doc.read_with(cx, |doc, _| {
        assert_eq!(
            links(doc),
            [
                link("r", "vault:Projects/Roadmap.md"),
                link("s", "vault:Ideas/Sibling.md"),
                link("root", "vault:Plan.md"),
                link("enc", "vault:Ideas/My Note.md"),
                // `%FF` is not UTF-8, so the target stays as written.
                link("odd", "vault:Ideas/Odd%FF.md"),
                link("web", "https://example.com"),
                link("mail", "mailto:a@example.com"),
            ]
        );
        let Row::Markdown(row) = &doc.rows[0] else {
            panic!("expected prose")
        };
        let Part::Text { runs, .. } = &row.part else {
            panic!("expected text")
        };
        let chip = runs.iter().find(|run| run.style.code).unwrap();
        assert!(markdown::code_link(chip, row.infer_file_links).is_none());
    });
}

#[gpui::test]
fn vault_document_link_click_dispatches_open_vault_link(cx: &mut gpui::TestAppContext) {
    use gpui::{CursorStyle, VisualTestContext, point};
    use std::{cell::RefCell, rc::Rc};

    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    cx.update(|cx| {
        cx.on_action(move |action: &crate::file_link::OpenVaultLink, _| {
            seen.borrow_mut().push(action.0.clone())
        });
    });
    let text = "---\ntitle: Plan\n---\n[[Plan]] and [[Ghost]]";
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| Document::vault(text, "Today.md", &index(), cx))
        })
        .unwrap()
    });
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    // One secondary-text line inside the properties padding, then the
    // paragraph's gap and the middle of its 24 px prose line.
    let gap = window
        .update(visual, |doc, _, _| match &doc.rows[1] {
            Row::Markdown(row) => row.gap,
            _ => panic!("expected prose after the properties"),
        })
        .unwrap();
    let top = PROPERTIES_PADDING * 2. + crate::controls::page::META_LINE + gap;
    let line = top + 24. / 2.;
    let cursor = |visual: &mut VisualTestContext, x: f32, y: f32| {
        visual.simulate_mouse_move(point(px(x), px(y)), None, Default::default());
        visual.run_until_parked();
        window
            .update(visual, |_, window, _| window.cursor_style())
            .unwrap()
    };
    let hand = Some(CursorStyle::PointingHand);

    // The prose starts exactly where the properties block's metrics put it.
    assert_ne!(cursor(visual, 10., top - 1.), hand);
    assert_eq!(cursor(visual, 10., top + 1.), hand);
    // "Plan" is a link; the unresolved "Ghost" is muted and inert.
    assert_eq!(cursor(visual, 10., line), hand);
    let ghost = 90.;
    assert_ne!(cursor(visual, ghost, line), hand);
    visual.simulate_click(point(px(ghost), px(line)), Default::default());
    visual.run_until_parked();
    assert!(opened.borrow().is_empty());
    visual.simulate_click(point(px(10.), px(line)), Default::default());
    visual.run_until_parked();
    assert_eq!(*opened.borrow(), ["Plan.md"]);
}

#[test]
fn percent_decode_rewrites_only_escapes_that_form_utf8() {
    for (text, decoded) in [
        ("My%20Note.md", "My Note.md"),
        ("caf%C3%A9", "café"),
        ("%2e%2E/up", "../up"),
        // Not escapes: kept byte for byte.
        ("100%", "100%"),
        ("%2", "%2"),
        ("%zz", "%zz"),
        ("%+1", "%+1"),
        // Escapes that aren't UTF-8 leave the whole target as written.
        ("Odd%FF.md", "Odd%FF.md"),
        ("half%C3", "half%C3"),
    ] {
        assert_eq!(percent_decode(text), decoded, "text={text:?}");
    }
    assert!(matches!(percent_decode("plain"), Cow::Borrowed("plain")));
}

#[test]
fn properties_join_list_items_and_skip_nested_maps() {
    let frontmatter = "title: Plan: phase 2\ntags:\n  - a\n  - b\nauthor:\n  name: Ada\n  links:\n    - nested\nstatus: draft\n# note: a comment\n- top: sequence\naliases: x\n  - y\n";
    assert_eq!(
        properties(frontmatter),
        [
            ("title", "Plan: phase 2"),
            ("tags", "a, b"),
            ("author", ""),
            ("status", "draft"),
            ("aliases", "x, y"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
    );
}
