//! Native document layout shared by Notes and Meetings.
use foundry_ui::radius;
mod selection;
#[cfg(test)]
mod vault_tests;

use crate::markdown::{self, MarkdownRow, Part, Tone};
use foundry_core::obsidian::{self, VaultIndex, VaultNote};
use foundry_model::markdown_model::{self, Block, InlineRun, InlineStyle};
use foundry_runtime::runtime::{Database, locked};
use foundry_ui::clock::Instant;
use foundry_ui::theme::*;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, Focusable, ImageSource, MouseButton, Render, Role,
    Window, div, img, prelude::*, px,
};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::{borrow::Cow, ops::Range, path::Path, sync::Arc};

enum Row {
    Markdown(MarkdownRow),
    Image {
        source: ImageSource,
        alt: String,
    },
    Missing(String),
    /// A vault note's frontmatter as `key: value` pairs, shown above its body.
    Properties(Vec<(String, String)>),
}
/// Vertical padding around the properties block's secondary-text lines.
const PROPERTIES_PADDING: f32 = 8.;
pub(crate) struct Document {
    rows: Vec<Row>,
    empty: &'static str,
    focus: FocusHandle,
    selection: selection::Selection,
}
impl Document {
    pub(crate) fn note(text: &str, cwd: &str, store: &Database, cx: &mut Context<Self>) -> Self {
        let mut rows = Vec::new();
        let mut at = 0;
        for ImageSpan {
            range: span,
            url,
            alt,
            ..
        } in image_spans(text, Options::all())
        {
            if span.start < at || span.end > text.len() {
                continue;
            }
            append_markdown(&mut rows, &text[at..span.start], cwd);
            let source = if url.starts_with("/note-assets/") {
                locked(store)
                    .and_then(|store| store.note_image_path(&url))
                    .map(ImageSource::from)
            } else if url.starts_with("https://")
                || url.starts_with("http://")
                || url.starts_with("data:image/")
            {
                Ok(ImageSource::from(url))
            } else {
                let path = Path::new(&url);
                Ok(ImageSource::from(if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    Path::new(cwd).join(path)
                }))
            };
            rows.push(match source {
                Ok(source) => Row::Image { source, alt },
                Err(error) => Row::Missing(error),
            });
            at = span.end;
        }
        append_markdown(&mut rows, &text[at..], cwd);
        Self::new(rows, "No description", cx)
    }

    /// A vault note's preview. `note` is its vault-relative path. Links stay
    /// inside `index`: wikilinks and relative `.md` links become `vault:`
    /// links, unresolved wikilinks render muted, and other local paths are
    /// inert. Images load only from the vault, http(s) or data URLs.
    pub(crate) fn vault(
        text: &str,
        note: &str,
        index: &VaultIndex,
        cx: &mut Context<Self>,
    ) -> Self {
        // A byte-order mark is an encoding marker, not text: skip it so the
        // frontmatter still opens the note. The file keeps it.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        // Split the frontmatter off once. Image spans and every prose segment
        // then index into the body, so a later `---` block is never taken
        // for frontmatter.
        let (frontmatter, body) = markdown_model::split_frontmatter(text);
        let mut rows = Vec::new();
        if let Some(frontmatter) = frontmatter {
            let properties = properties(frontmatter);
            if !properties.is_empty() {
                rows.push(Row::Properties(properties));
            }
        }
        let mut options = Options::all();
        options.remove(
            Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
                | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS,
        );
        let mut at = 0;
        for image in image_spans(body, options) {
            if image.range.start < at || image.range.end > body.len() {
                continue;
            }
            append_vault(&mut rows, &body[at..image.range.start], note, index);
            at = image.range.end;
            vault_embed(&mut rows, image, note, index);
        }
        append_vault(&mut rows, &body[at..], note, index);
        Self::new(rows, "Empty note", cx)
    }

    pub(crate) fn meeting(text: &str, cx: &mut Context<Self>) -> Self {
        Self::prose(text, "No summary yet", cx)
    }

    /// Read-only prose from a provider or issue has no local file authority.
    pub(crate) fn prose(text: &str, empty: &'static str, cx: &mut Context<Self>) -> Self {
        let rows = markdown_model::parse_full_hard_breaks(text)
            .blocks
            .iter()
            .flat_map(|block| markdown::rows(&block.block))
            .map(|mut row| {
                // A model-produced document has no project/file authority.
                // Images remain inert text in the native Markdown model.
                row.infer_file_links = false;
                let restrict = |runs: &mut Vec<markdown_model::InlineRun>| {
                    for run in runs {
                        if run.style.link.as_ref().is_some_and(|url| {
                            !["https://", "http://", "mailto:"]
                                .iter()
                                .any(|scheme| url.starts_with(scheme))
                        }) {
                            run.style.link = None;
                        }
                    }
                };
                match &mut row.part {
                    Part::Text { runs, .. } => restrict(runs),
                    Part::Table { cells, .. } => cells.iter_mut().flatten().for_each(restrict),
                    _ => {}
                }
                Row::Markdown(row)
            })
            .collect();
        Self::new(rows, empty, cx)
    }

    fn new(rows: Vec<Row>, empty: &'static str, cx: &mut Context<Self>) -> Self {
        let mut joined = Vec::with_capacity(rows.len());
        for row in rows {
            // Transcript rendering chunks fences for virtualization. A flowing
            // document keeps each fence in one bordered, selectable block.
            if let Row::Markdown(MarkdownRow {
                part: Part::Code { fence, lines },
                ..
            }) = &row
                && let Some(Row::Markdown(MarkdownRow {
                    part:
                        Part::Code {
                            fence: previous,
                            lines: previous_lines,
                        },
                    ..
                })) = joined.last_mut()
                && Arc::ptr_eq(fence, previous)
                && previous_lines.end == lines.start
            {
                previous_lines.end = lines.end;
                continue;
            }
            joined.push(row);
        }
        let rows = joined;
        let text = rows
            .iter()
            .map(|row| match row {
                Row::Markdown(row) => markdown::selection_text(row).into(),
                Row::Image { alt, .. } => alt.clone().into(),
                Row::Missing(error) => error.clone().into(),
                Row::Properties(properties) => properties
                    .iter()
                    .map(|(key, value)| format!("{key}\t{value}"))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into(),
            })
            .collect();
        Self {
            rows,
            empty,
            focus: cx.focus_handle(),
            selection: selection::Selection::new(text),
        }
    }
}

/// Shared flowing prose layout. Owners retain their own scrolling and caching.
pub(crate) fn document_row(row: &MarkdownRow, body: AnyElement) -> Div {
    div()
        .w_full()
        .pt(px(row.gap))
        .min_w_0()
        .flex()
        .gap_2()
        .pl(px(
            row.indent.saturating_sub(usize::from(row.marker.is_some())) as f32 * 16.,
        ))
        .when(row.quote > 0, |d| {
            d.border_l_2().border_color(content(0.16)).pl_3()
        })
        .when_some(row.marker.clone(), |d, marker| {
            d.child(
                div()
                    .min_w(px(16.))
                    .flex_shrink_0()
                    .text_size(px(14.))
                    .line_height(px(24.))
                    .text_color(content(0.78))
                    .child(marker),
            )
        })
        .child(div().flex_1().min_w_0().child(body))
}
fn append_markdown(rows: &mut Vec<Row>, text: &str, cwd: &str) {
    for block in &markdown_model::parse_full_hard_breaks(text).blocks {
        for mut row in markdown::rows(&block.block) {
            markdown::resolve_file_links(&mut row, cwd);
            rows.push(Row::Markdown(row));
        }
    }
}

/// An image in Markdown source: its byte span, URL and alt text, and whether
/// it is an Obsidian `![[embed]]`.
struct ImageSpan {
    range: Range<usize>,
    url: String,
    alt: String,
    wiki: bool,
}

/// Every image in `text`. Documents draw images as their own rows and parse
/// the prose between them.
fn image_spans(text: &str, options: Options) -> Vec<ImageSpan> {
    let mut spans = Vec::new();
    let mut open = None;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                ..
            }) => {
                open = Some(ImageSpan {
                    range,
                    url: dest_url.to_string(),
                    alt: String::new(),
                    wiki: matches!(link_type, LinkType::WikiLink { .. }),
                })
            }
            Event::Text(value) if open.is_some() => open.as_mut().unwrap().alt.push_str(&value),
            Event::End(TagEnd::Image) => {
                if let Some(mut image) = open.take() {
                    image.range.end = range.end;
                    spans.push(image);
                }
            }
            _ => {}
        }
    }
    spans
}

/// Vault prose with links kept inside the vault and no inferred file chips.
fn append_vault(rows: &mut Vec<Row>, text: &str, note: &str, index: &VaultIndex) {
    for block in &markdown_model::parse_vault_body(text).blocks {
        for mut row in markdown::rows(&block.block) {
            row.infer_file_links = false;
            vault_links(&mut row, note, index);
            rows.push(Row::Markdown(row));
        }
    }
}

/// An embed in a vault note. A note becomes a link to it, an image the image
/// row can draw loads from the vault or http(s), and any other vault file
/// says it can't be previewed.
fn vault_embed(rows: &mut Vec<Row>, image: ImageSpan, note: &str, index: &VaultIndex) {
    let ImageSpan { url, alt, wiki, .. } = image;
    if ["https://", "http://", "data:image/"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
    {
        rows.push(Row::Image {
            source: ImageSource::from(url),
            alt,
        });
        return;
    }
    let target = obsidian::split_target(&url).0;
    // `![](My%20Pic.png)` escapes spaces; `![[My Pic.png]]` names the file as written.
    let target = if wiki {
        Cow::Borrowed(target)
    } else {
        percent_decode(target)
    };
    // The vault-relative path the embed names. Core resolution refuses `..`,
    // so a climbing path resolves from the note's folder and must name that
    // exact entry, never a same-named file elsewhere.
    let found = if target.split('/').any(|part| part == "..") {
        vault_path(&target, note).filter(|path| index.note(path).is_some() || index.has_file(path))
    } else {
        index
            .resolve(&target)
            .map(|found| found.relative.clone())
            .or_else(|| {
                let path = index.resolve_file(&target, note)?;
                Some(path.strip_prefix(&index.root).ok()?.to_str()?.to_owned())
            })
    };
    let Some(relative) = found else {
        rows.push(Row::Missing(format!("Image not found in vault: {url}")));
        return;
    };
    if index.note(&relative).is_some() || has_extension(&relative, &["md"]) {
        rows.extend(note_link(alt, &relative));
    } else if has_extension(&relative, gpui::Img::extensions()) {
        rows.push(Row::Image {
            source: ImageSource::from(index.root.join(&relative)),
            alt,
        });
    } else {
        rows.push(Row::Missing(format!("Can't preview {url} here")));
    }
}

/// Whether the file name in `path` ends with one of `extensions`, ignoring case.
fn has_extension(path: &str, extensions: &[&str]) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        extensions
            .iter()
            .any(|known| known.eq_ignore_ascii_case(ext))
    })
}

/// An embedded note, drawn as a paragraph that links to it.
fn note_link(alt: String, relative: &str) -> impl Iterator<Item = Row> {
    let text = if alt.trim().is_empty() {
        Path::new(relative)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(relative)
            .to_owned()
    } else {
        alt
    };
    let runs = vec![InlineRun {
        text,
        style: InlineStyle {
            link: Some(format!("vault:{relative}")),
            ..Default::default()
        },
    }];
    markdown::rows(&Block::Paragraph { runs })
        .into_iter()
        .map(|mut row| {
            row.infer_file_links = false;
            Row::Markdown(row)
        })
}

/// Keep a vault note's links inside the vault. Wikilinks and relative `.md`
/// links become `vault:` links, an unresolved wikilink turns muted, web and
/// mail links stay, and every other target loses its link.
fn vault_links(row: &mut MarkdownRow, note: &str, index: &VaultIndex) {
    let resolve = |runs: &mut Vec<InlineRun>| {
        for run in runs {
            let Some(url) = run.style.link.take() else {
                continue;
            };
            if let Some(target) = url.strip_prefix("wiki:") {
                match index.resolve(target) {
                    Some(found) => run.style.link = Some(format!("vault:{}", found.relative)),
                    None => run.style.muted = true,
                }
            } else if ["https://", "http://", "mailto:"]
                .iter()
                .any(|scheme| url.starts_with(scheme))
            {
                run.style.link = Some(url);
            } else if let Some(found) = relative_note(&url, note, index) {
                run.style.link = Some(format!("vault:{}", found.relative));
            }
        }
    };
    match &mut row.part {
        Part::Text { runs, .. } => resolve(runs),
        Part::Table { cells, .. } => cells.iter_mut().flatten().for_each(resolve),
        _ => {}
    }
}

/// A relative Markdown link to a note, such as `../My%20Plan.md#Goals`,
/// resolved from `note`'s folder and then, as Obsidian does, from the vault
/// root or by name.
fn relative_note<'a>(url: &str, note: &str, index: &'a VaultIndex) -> Option<&'a VaultNote> {
    let path = percent_decode(obsidian::split_target(url).0);
    let is_note = path
        .len()
        .checked_sub(3)
        .and_then(|at| path.get(at..))
        .is_some_and(|ext| ext.eq_ignore_ascii_case(".md"));
    if !is_note || path.starts_with('/') || path.contains(':') {
        return None;
    }
    vault_path(&path, note)
        .and_then(|joined| index.resolve(&joined))
        .or_else(|| index.resolve(&path))
}

/// `path` joined onto the folder of `note` with `.` and `..` resolved, or
/// `None` when it climbs out of the vault.
fn vault_path(path: &str, note: &str) -> Option<String> {
    let mut parts: Vec<&str> = match note.rsplit_once('/') {
        Some((folder, _)) => folder.split('/').collect(),
        None => Vec::new(),
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Decodes `%XX` escapes in a Markdown link or image target, as Obsidian
/// writes them for spaces. Text whose escapes don't decode to UTF-8 stays as
/// written.
fn percent_decode(text: &str) -> Cow<'_, str> {
    if !text.contains('%') {
        return Cow::Borrowed(text);
    }
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escape = bytes
            .get(at + 1..at + 3)
            .filter(|hex| bytes[at] == b'%' && hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match escape {
            Some(byte) => {
                decoded.push(byte);
                at += 3;
            }
            None => {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded).map_or(Cow::Borrowed(text), Cow::Owned)
}

/// Frontmatter as display pairs: each top-level `key: value` line, with any
/// indented `- item` lines under it joined into its value. Nested maps and
/// other YAML are skipped.
fn properties(frontmatter: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // Whether the last line was a key or one of its list items.
    let mut open = false;
    for line in frontmatter.lines() {
        let item = line
            .strip_prefix(char::is_whitespace)
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix("- "));
        if let Some(item) = item {
            if open && let Some((_, value)) = out.last_mut() {
                if !value.is_empty() {
                    value.push_str(", ");
                }
                value.push_str(item.trim());
            }
            continue;
        }
        open = false;
        // Indented lines belong to nested maps; `#` and `-` open comments and
        // top-level sequences, never keys.
        if line.starts_with(|c: char| c.is_whitespace() || c == '#' || c == '-') {
            continue;
        }
        if let Some((key, value)) = line.split_once(':')
            && !key.trim().is_empty()
        {
            out.push((key.trim().to_owned(), value.trim().to_owned()));
            open = true;
        }
    }
    out
}
impl Focusable for Document {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Document {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selection.begin_frame();
        div()
            .id("markdown-document")
            .track_focus(&self.focus)
            .key_context("TranscriptSelection")
            .on_action(cx.listener(|this, _: &crate::input::Copy, _, cx| {
                if let Some(text) = this.selection.copy() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.platform && event.keystroke.key == "a" {
                    this.selection.select_all();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if !this.selection.is_pointer_down() {
                        this.selection.clear();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event, _, cx| this.selection.move_pointer(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event, _, cx| this.selection.end_pointer(event, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event, _, cx| this.selection.end_pointer(event, cx)),
            )
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .when(self.rows.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(13.))
                        .text_color(crate::controls::page::secondary_ink())
                        .child(self.empty),
                )
            })
            .children(self.rows.iter().enumerate().map(|(ix, row)| {
                match row {
                    Row::Image { source, alt } => div()
                        .mt_3()
                        .mb_3()
                        .w_full()
                        .min_w_0()
                        .child(
                            img(source.clone())
                                .id(("document-image", ix))
                                .role(Role::Image)
                                .aria_label(alt.clone())
                                .max_w_full()
                                .max_h(px(640.))
                                .rounded(px(radius::CONTROL))
                                .object_fit(gpui::ObjectFit::Contain),
                        )
                        .into_any_element(),
                    Row::Missing(error) => div()
                        .py_2()
                        .text_size(px(12.))
                        .text_color(crate::controls::page::secondary_ink())
                        .child(error.clone())
                        .into_any_element(),
                    Row::Properties(properties) => crate::controls::page::meta()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py(px(PROPERTIES_PADDING))
                        .rounded(px(radius::CONTAINER))
                        .bg(content(0.03))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(properties.iter().map(|(key, value)| {
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .gap_3()
                                .child(
                                    div()
                                        .w(px(120.))
                                        .flex_shrink_0()
                                        .truncate()
                                        .child(key.clone()),
                                )
                                .child(div().flex_1().min_w_0().child(value.clone()))
                        }))
                        .into_any_element(),
                    Row::Markdown(row) => {
                        let id: gpui::SharedString = format!("document-markdown-{ix}").into();
                        let selection = Some(self.selection.row(ix, cx.weak_entity()));
                        let body: AnyElement = match &row.part {
                            Part::Code { fence, lines } => div()
                                .id(id.clone())
                                .overflow_x_scroll()
                                .rounded(px(radius::CONTAINER))
                                .border_1()
                                .border_color(content(0.1))
                                .bg(content(0.03))
                                .py_2()
                                .child(markdown::code_lines_selected(
                                    fence,
                                    lines.clone(),
                                    None,
                                    "",
                                    false,
                                    selection,
                                ))
                                .into_any_element(),
                            _ => markdown::body_selected(
                                row,
                                id,
                                Tone::Normal,
                                None,
                                Instant::now(),
                                selection,
                            ),
                        };
                        document_row(row, body).into_any_element()
                    }
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn meeting_prose_uses_native_rows_without_file_actions_or_image_fetches(
        cx: &mut gpui::TestAppContext,
    ) {
        let text = "## Decisions\n\n**Keep** `config.json` and [website](https://example.com). [email](mailto:test@example.com) [file](file:///private/data) [script](javascript:alert). ![tracking](https://example.com/pixel.png)\n\n| Link | Detail |\n| --- | --- |\n| [local](../secrets.txt) | `secret.txt` |\n\n<script>dangerous()</script>\n\n```rust\nlet answer = 42;\n```";
        let doc = cx.new(|cx| Document::meeting(text, cx));
        doc.read_with(cx, |doc, _| {
            let mut links = Vec::new();
            let mut inline_code = 0;
            let mut code_blocks = 0;
            for row in &doc.rows {
                let Row::Markdown(row) = row else {
                    panic!("Meeting prose cannot fetch images")
                };
                assert!(!row.infer_file_links);
                let mut inspect = |runs: &[markdown_model::InlineRun]| {
                    for run in runs {
                        assert!(!run.text.contains("dangerous()"));
                        if run.style.code {
                            inline_code += 1;
                            assert!(markdown::code_link(run, row.infer_file_links).is_none());
                        }
                        if let Some(link) = &run.style.link {
                            links.push(link.clone());
                        }
                    }
                };
                match &row.part {
                    Part::Text { runs, .. } => inspect(runs),
                    Part::Table { cells, .. } => {
                        cells.iter().flatten().for_each(|runs| inspect(runs))
                    }
                    Part::Code { fence, .. } => {
                        code_blocks += 1;
                        assert!(fence.code.contains("let answer = 42;"));
                    }
                    _ => {}
                }
            }
            assert_eq!(links, ["https://example.com", "mailto:test@example.com"]);
            assert_eq!(inline_code, 2);
            assert_eq!(code_blocks, 1);
        });
    }
}
