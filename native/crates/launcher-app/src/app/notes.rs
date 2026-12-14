//! Render GitHub release notes with launcher widgets. Parse once per release.
use eframe::egui;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd, TextMergeStream};
use std::sync::Arc;

pub(super) struct Notes(Vec<Block>);

pub(super) fn history<'a>(
    ui: &mut egui::Ui,
    id: impl egui::AsIdSalt,
    entries: impl Iterator<Item = (&'a str, &'a Notes)>,
    scroll: f32,
) -> bool {
    ui.add_space(8.);
    ui.separator();
    let mut entries = entries.peekable();
    if entries.peek().is_none() {
        ui.label("No release notes are available for this channel yet.");
        return false;
    }
    let area = egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false]);
    super::shell::scroll_page(ui, area, scroll, |ui| {
        for (index, (tag, notes)) in entries.enumerate() {
            if index > 0 {
                ui.add_space(12.);
                ui.separator();
            }
            ui.add_space(6.);
            ui.label(egui::RichText::new(tag).size(18.).strong());
            ui.add_space(4.);
            notes.show(ui);
        }
    })
}

enum Block {
    Paragraph(Vec<Span>),
    Rule,
}

struct Span {
    text: String,
    style: Style,
}

#[derive(Clone, Default)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    heading: Option<HeadingLevel>,
    link: Option<Arc<str>>,
}

fn web_link(raw: &str) -> Option<Arc<str>> {
    let url = reqwest::Url::parse(raw).ok()?;
    (matches!(url.scheme(), "https" | "http") && url.has_host()).then(|| Arc::from(url.as_str()))
}

impl Notes {
    pub(super) fn parse(source: &str) -> Self {
        let source = source.trim_start_matches('\u{feff}');
        let mut blocks = Vec::new();
        let mut line = Vec::new();
        let mut lists = Vec::new();
        let mut parents = Vec::new();
        let mut style = Style::default();
        let finish = |blocks: &mut Vec<Block>, line: &mut Vec<Span>| {
            if !line.is_empty() {
                blocks.push(Block::Paragraph(std::mem::take(line)));
            }
        };
        let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        for event in TextMergeStream::new(Parser::new_ext(source, options)) {
            match event {
                Event::Start(tag) => {
                    parents.push(style.clone());
                    match tag {
                        Tag::Strong => style.bold = true,
                        Tag::Emphasis => style.italic = true,
                        Tag::Strikethrough => style.strike = true,
                        Tag::Heading { level, .. } => style.heading = Some(level),
                        Tag::CodeBlock(_) => style.code = true,
                        Tag::Link { dest_url, .. } => style.link = web_link(&dest_url),
                        // Keep alt text. Never load images or execute embedded HTML.
                        Tag::Image { .. } => style.link = None,
                        Tag::BlockQuote(_) => style.italic = true,
                        Tag::List(start) => lists.push(start),
                        Tag::Item => {
                            finish(&mut blocks, &mut line);
                            let mut text = "    ".repeat(lists.len().saturating_sub(1).min(6));
                            if let Some(Some(number)) = lists.last_mut() {
                                text.push_str(&format!("{number}. "));
                                *number += 1;
                            } else {
                                text.push_str("• ");
                            }
                            line.push(Span {
                                text,
                                style: style.clone(),
                            });
                        }
                        _ => {}
                    }
                }
                Event::End(tag) => {
                    match tag {
                        TagEnd::Paragraph
                        | TagEnd::Heading(_)
                        | TagEnd::Item
                        | TagEnd::CodeBlock => {
                            finish(&mut blocks, &mut line);
                        }
                        TagEnd::List(_) => {
                            lists.pop();
                        }
                        _ => {}
                    }
                    style = parents.pop().unwrap_or_default();
                }
                Event::Text(text) => line.push(Span {
                    // The launcher's bundled font has no right arrow glyph.
                    text: if !style.code && text.contains('→') {
                        text.replace('→', ">")
                    } else {
                        text.into_string()
                    },
                    style: style.clone(),
                }),
                Event::Code(text) => line.push(Span {
                    text: text.into_string(),
                    style: Style {
                        code: true,
                        ..style.clone()
                    },
                }),
                Event::TaskListMarker(done) => line.push(Span {
                    text: if done { "[x] " } else { "[ ] " }.into(),
                    style: style.clone(),
                }),
                Event::SoftBreak | Event::HardBreak => finish(&mut blocks, &mut line),
                Event::Rule => {
                    finish(&mut blocks, &mut line);
                    blocks.push(Block::Rule);
                }
                _ => {}
            }
        }
        finish(&mut blocks, &mut line);
        Self(blocks)
    }

    pub(super) fn show(&self, ui: &mut egui::Ui) {
        if self.0.is_empty() {
            ui.label("This release has no changelog.");
            return;
        }
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = ui.text_style_height(&egui::TextStyle::Body);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for block in &self.0 {
                match block {
                    Block::Rule => {
                        ui.separator();
                    }
                    Block::Paragraph(spans) => {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                            for span in spans {
                                span.show(ui);
                            }
                        });
                    }
                }
            }
        });
    }
}

impl Span {
    fn show(&self, ui: &mut egui::Ui) {
        let style = &self.style;
        let mut text = egui::RichText::new(&self.text);
        if let Some(level) = style.heading {
            text = text.size(match level {
                HeadingLevel::H1 => 21.,
                HeadingLevel::H2 => 19.,
                _ => 16.,
            });
        }
        if style.italic {
            text = text.italics();
        }
        if style.strike {
            text = text.strikethrough();
        }
        if style.code {
            text = text.code();
        }
        if style.bold || style.heading.is_some() {
            self.show_bold(ui, text);
        } else if let Some(url) = &style.link {
            ui.hyperlink_to(text.color(ui.visuals().hyperlink_color), url.as_ref());
        } else {
            ui.label(text);
        }
    }

    fn show_bold(&self, ui: &mut egui::Ui, text: egui::RichText) {
        // egui's default font has only one weight. Ink each glyph twice, but
        // register it just once for selection, copying and accessibility.
        let link = self.style.link.as_deref();
        let (color, kind) = if link.is_some() {
            (ui.visuals().hyperlink_color, egui::Role::Link)
        } else {
            (ui.visuals().strong_text_color(), egui::Role::Label)
        };
        let mut label = egui::Label::new(text.color(color).extra_letter_spacing(0.45));
        if link.is_some() {
            label = label.sense(egui::Sense::click());
        }
        let (pos, galley, response) = label.layout_in_ui(ui);
        response.widget_info(|| egui::WidgetInfo::labeled(kind, ui.is_enabled(), &self.text));
        if ui.is_rect_visible(response.rect) {
            if ui.style().interaction.selectable_labels {
                egui::text_selection::LabelSelectionState::label_text_selection(
                    ui,
                    &response,
                    pos,
                    galley.clone(),
                    color,
                    egui::Stroke::NONE,
                );
            } else {
                ui.painter().galley(pos, galley.clone(), color);
            }
            let offset = egui::vec2(1. / ui.ctx().pixels_per_point(), 0.);
            let mut ink = egui::epaint::TextShape::new(pos + offset, galley, color);
            if link.is_some() && (response.hovered() || response.has_focus()) {
                ink.underline = egui::Stroke::new(1.0_f32, color);
            }
            ui.painter().add(ink);
        }
        if let Some(url) = link {
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let new_tab = response.clicked_with_open_in_background();
            if new_tab || response.clicked() {
                ui.ctx().open_url(egui::OpenUrl {
                    url: url.into(),
                    new_tab,
                });
            }
            if ui.style().url_in_tooltip {
                response.on_hover_text(url);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(notes: &Notes) -> impl Iterator<Item = &Span> {
        notes.0.iter().flat_map(|block| match block {
            Block::Paragraph(line) => line.as_slice(),
            Block::Rule => &[],
        })
    }

    #[test]
    fn menu_paths_use_a_visible_separator_without_rewriting_code() {
        let notes = Notes::parse("**CMZ Redux → Latest Preview** and `a → b`");
        let text: Vec<_> = spans(&notes).map(|s| s.text.as_str()).collect();
        assert_eq!(text, ["CMZ Redux > Latest Preview", " and ", "a → b"]);
    }

    #[test]
    fn commonmark_formats_lists_code_and_nested_emphasis() {
        let notes = Notes::parse("## Changes\n\n3. ***New***\n4. Use `**literal**`\n\n- ~~Old~~");
        let all: Vec<_> = spans(&notes).collect();
        assert_eq!(all[0].style.heading, Some(HeadingLevel::H2));
        assert_eq!(all[1].text, "3. ");
        assert!(all[2].style.bold && all[2].style.italic);
        assert_eq!(all[3].text, "4. ");
        assert!(!all[4].style.bold && !all[4].style.italic);
        assert!(all[5].style.code && all[5].text == "**literal**");
        assert_eq!(all[6].text, "• ");
        assert!(all[7].style.strike);
    }

    #[test]
    fn bold_filenames_copy_once_and_bold_links_open_once() {
        let ctx = egui::Context::default();
        let notes = Notes::parse("**Setup.exe**\n\n[**Details**](https://example.com/)");
        let draw = |events| {
            crate::app::test_frame(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        ui.style_mut().interaction.selectable_labels = true;
                        notes.show(ui);
                    });
                },
            )
        };
        let frame = draw(vec![]);
        let bounds = |name: &str| {
            frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == name => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        };
        let file = bounds("Setup.exe");
        let start = file.left_center() + egui::vec2(0.5, 0.);
        let end = file.right_center() - egui::vec2(0.5, 0.);
        draw(vec![egui::Event::PointerMoved(start), button(start, true)]);
        draw(vec![egui::Event::PointerMoved(end)]);
        draw(vec![button(end, false)]);
        let copy = draw(vec![egui::Event::Copy]);
        assert!(matches!(copy.platform_output.commands.as_slice(),
            [egui::OutputCommand::CopyText(text)] if text == "Setup.exe"));
        let link = bounds("Details").center();
        draw(vec![egui::Event::PointerMoved(link), button(link, true)]);
        let click = draw(vec![button(link, false)]);
        assert!(matches!(click.platform_output.commands.as_slice(),
            [egui::OutputCommand::OpenUrl(url)] if url.url == "https://example.com/"));
    }

    #[test]
    fn only_web_links_can_open_and_images_stay_text() {
        let notes = Notes::parse(concat!(
            "[a](https://example.com/) [b](http://example.com/) ",
            "[c](file:///etc/passwd) [d](javascript:alert) [e](steam://run/1) [f](./README) ",
            "![logo](https://example.com/image.png) <img src='file:///private'>"
        ));
        let links: Vec<_> = spans(&notes)
            .filter_map(|span| span.style.link.as_deref())
            .collect();
        assert_eq!(links, ["https://example.com/", "http://example.com/"]);
        let text: String = spans(&notes).map(|span| span.text.as_str()).collect();
        assert_eq!(text.trim(), "a b c d e f logo");
    }
}
