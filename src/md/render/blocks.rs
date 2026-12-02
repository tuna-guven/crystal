//! Where a block starts and ends (`start`, `end`): headings and their
//! sections, paragraphs, lists and task items, quotes and callouts, code
//! blocks, tables, links and images, footnote definitions.

use pulldown_cmark::{LinkType, Tag, TagEnd};

use super::*;
use crate::md::callout::callout;
use crate::md::link::clickable;
use crate::md::notelink::note_link;
use crate::md::safe::sanitize;
use crate::ui::grid::{Mods, display_width};

impl<'s> Builder<'s> {
    pub(super) fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.start_block(),
            Tag::TableHead | Tag::TableRow => {
                if matches!(tag, Tag::TableHead) {
                    self.push_style(|s| s.mods(s.mods | Mods::BOLD));
                }
                if let Some(t) = self.table.as_mut() {
                    t.rows.push(Vec::new());
                }
            }
            Tag::Heading { level, .. } => {
                self.start_block();
                let (icon, style) = heading_mark(level);
                let level = level as u8;
                // Only a heading outside quotes and lists opens a section:
                // it is drawn two columns per level in, and what follows
                // it two more. The icon is a hanging marker, so a wrapped
                // heading lines up under its text.
                if self.containers.is_empty() {
                    self.section_indent = self.sectioned(2 * u16::from(level - 1));
                    self.sections.push(Section {
                        line: self.line_starts.len(),
                        level,
                        end: 0,
                        callout: None,
                    });
                }
                self.containers.push(Container::Item {
                    marker: Run {
                        text: Text::Fixed(icon),
                        style,
                        link: None,
                        url: None,
                        at: None,
                    },
                    width: 2,
                    shown: false,
                });
                self.push_style(|_| style);
            }
            // A callout (MD8): its rows on its tint, no bar (CB3), its
            // first line its title (`callout_title`).
            Tag::BlockQuote(_) => {
                self.start_block();
                let found = callout(self.source.as_str(), self.at);
                self.containers.push(match &found {
                    Some(c) => Container::Callout(c.look.tint()),
                    None => Container::Quote(QUOTE_BAR),
                });
                // A foldable callout is a section, from its title's row.
                let fold = found.as_ref().and_then(|c| c.fold);
                self.callouts.push(fold.map(|open| {
                    self.sections.push(Section {
                        line: self.line_starts.len(),
                        level: 0,
                        end: 0,
                        callout: Some(!open),
                    });
                    self.sections.len() - 1
                }));
                // A `[!secret]` with a body: hidden unless shown (MD11).
                if let Some(c) = &found
                    && c.is_secret(self.source.as_str())
                    && let Some(body) = c.body(self.source.as_str(), self.range.end)
                {
                    let n = self.secrets;
                    self.secrets += 1;
                    if !self.shown_secrets.contains(&n) {
                        self.secret = Some((self.range.clone(), n, body.start));
                    }
                }
                if let Some(c) = found {
                    // An unknown type's name as written.
                    let label = match c.look.label {
                        Some(label) => Text::Fixed(label),
                        None => Text::Source(c.kind.clone()),
                    };
                    self.title = Some(Title {
                        title: c.title,
                        style: c.look.title(),
                        icon: c.look.icon,
                        label,
                        drawn: false,
                        styled: false,
                    });
                }
            }
            Tag::CodeBlock(_) => {
                self.start_block();
                self.push_style(|_| CODE);
            }
            Tag::List(first) => {
                self.start_block();
                self.containers.push(Container::List(first));
            }
            Tag::Item => {
                self.flush();
                let marker = match self.containers.last_mut() {
                    Some(Container::List(Some(n))) => {
                        let number = *n;
                        *n = n.saturating_add(1);
                        let safe = sanitize(&format!("{number}. "));
                        let len = safe.as_str().len();
                        self.extra.push(safe);
                        Text::Extra(self.extra.len() - 1, 0..len)
                    }
                    _ => Text::Fixed("• "),
                };
                let width = match &marker {
                    Text::Extra(i, _) => self
                        .extra
                        .get(*i)
                        .map_or(0, |extra| display_width(extra.as_str())),
                    _ => 2,
                };
                self.containers.push(Container::Item {
                    marker: Run {
                        text: marker,
                        style: DIM,
                        link: None,
                        url: None,
                        at: None,
                    },
                    width: u16::try_from(width).unwrap_or(2).min(16),
                    shown: false,
                });
            }
            Tag::Table(aligns) => {
                self.start_block();
                self.table = Some(Table {
                    aligns,
                    rows: Vec::new(),
                    head: 0,
                });
            }
            Tag::TableCell => {}
            Tag::Emphasis => self.push_style(|s| s.mods(s.mods | Mods::ITALIC)),
            Tag::Strong => self.push_style(|s| s.mods(s.mods | Mods::BOLD)),
            Tag::Strikethrough => self.push_style(|s| s.mods(s.mods | Mods::CROSSED_OUT)),
            Tag::Superscript | Tag::Subscript => self.push_style(|s| s),
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                if let LinkType::WikiLink { .. } = link_type {
                    let target = self.text(&dest_url);
                    self.current_link = u32::try_from(self.page_links.len()).ok();
                    self.page_links.push(PageLink::note(target));
                }
                // A target that may be clickable is checked as the parser
                // decoded it, before sanitizing: an entity that decodes to
                // ESC (`&#27;`) is refused here. Its address is not shown.
                let wiki = matches!(link_type, LinkType::WikiLink { .. });
                if !wiki && clickable(&dest_url) {
                    let target = self.text(&dest_url);
                    self.current_url = u32::try_from(self.urls.len()).ok();
                    self.urls.push(target);
                }
                // A Markdown link naming a note (not another file type) is
                // a link to it, as a `[[link]]`, its address hidden (LK3).
                let address = !matches!(link_type, LinkType::Autolink | LinkType::Email);
                let note = (!wiki && address && self.current_url.is_none())
                    .then(|| note_link(&dest_url))
                    .flatten()
                    .filter(|l| !l.file);
                if let Some(note) = note {
                    let target = self.extra_text(&note.target);
                    self.current_link = u32::try_from(self.page_links.len()).ok();
                    let mut link = PageLink::note(target);
                    link.markdown = true;
                    self.page_links.push(link);
                }
                let shown = match link_type {
                    LinkType::Autolink | LinkType::Email | LinkType::WikiLink { .. } => None,
                    _ if dest_url.is_empty() || self.current_url.is_some() => None,
                    _ if self.current_link.is_some() => None,
                    _ => Some(self.text(&dest_url)),
                };
                self.links.push(shown);
                self.push_style(|s| LINK.mods(s.mods | Mods::UNDERLINED));
            }
            // An embed, `![[name]]`, is a link to the note, as the index
            // counts it; its note is not drawn here (0080).
            Tag::Image {
                link_type: link_type @ LinkType::WikiLink { .. },
                dest_url,
                title,
                id,
            } => {
                self.embeds.push(true);
                self.start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                });
            }
            // `![text](note.md)` too: Obsidian embeds the note (LK3).
            Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            } if !matches!(link_type, LinkType::Autolink | LinkType::Email)
                && note_link(&dest_url).is_some_and(|l| !l.file) =>
            {
                self.embeds.push(true);
                self.start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                });
            }
            Tag::Image { .. } => {
                self.embeds.push(false);
                self.add(Text::Fixed("[image: "), DIM);
                self.links.push(None);
                self.push_style(|_| DIM);
            }
            // A footnote's definition, where it is written: its number
            // hangs as a list item's marker, a link back to its first
            // reference (MD5).
            Tag::FootnoteDefinition(label) => {
                self.start_block();
                let n = self.footnotes.number(&label).unwrap_or(0);
                let number = self.footnote_link(Foot::Definition(n));
                let width = display_width(self.text_of(&number));
                let mut link = self.current_link.take();
                // No reference names it: its number leads nowhere.
                if !self.footnotes.referenced(n) {
                    self.page_links.pop();
                    link = None;
                }
                if let Some(l) = link.and_then(|l| self.page_links.get_mut(l as usize)) {
                    l.line = Some(self.line_starts.len());
                }
                self.containers.push(Container::Item {
                    marker: Run {
                        text: number,
                        style: if link.is_some() { LINK } else { DIM },
                        link,
                        url: None,
                        at: None,
                    },
                    width: u16::try_from(width).unwrap_or(2).min(16),
                    shown: false,
                });
            }
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_) => self.start_block(),
        }
    }

    pub(super) fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.take_block_id();
                self.flush();
                self.blank = true;
            }
            TagEnd::HtmlBlock => {
                self.flush();
                self.blank = true;
            }
            TagEnd::Table => {
                self.draw_table();
                self.blank = true;
            }
            TagEnd::Heading(level) => {
                self.pop_style();
                let text = self.heading.take().unwrap_or_default();
                self.headings.push((text, self.line_starts.len()));
                self.flush();
                // The icon's marker.
                self.containers.pop();
                if self.containers.is_empty() {
                    self.section_indent = self.sectioned(2 * u16::from(level as u8));
                }
                self.blank = true;
            }
            TagEnd::CodeBlock => {
                // The block's last line break ends it; it is not a line.
                if let Some(Run {
                    text: Text::Source(r),
                    ..
                }) = self.content.last_mut()
                    && self.source.as_str()[r.clone()].ends_with('\n')
                {
                    r.end -= 1;
                }
                self.pop_style();
                self.draw_code();
                self.blank = true;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.containers.pop();
                if let Some(Some(i)) = self.callouts.pop()
                    && let Some(section) = self.sections.get_mut(i)
                {
                    section.end = self.line_starts.len();
                }
                self.blank = true;
            }
            TagEnd::List(_) => {
                self.flush();
                self.containers.pop();
                self.blank = true;
            }
            TagEnd::Item => {
                self.take_block_id();
                self.flush();
                self.containers.pop();
            }
            TagEnd::TableHead => {
                self.pop_style();
                if let Some(t) = self.table.as_mut() {
                    t.head = t.rows.len();
                }
            }
            TagEnd::TableRow => {}
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.content);
                if let Some(row) = self.table.as_mut().and_then(|t| t.rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript => self.pop_style(),
            TagEnd::Link => {
                self.current_link = None;
                self.current_url = None;
                self.pop_style();
                if let Some(Some(url)) = self.links.pop() {
                    self.add(Text::Fixed(" ("), DIM);
                    // A reference link's address is written elsewhere in
                    // the note: number it by the link.
                    self.add_at(url, DIM, Some(self.at));
                    self.add(Text::Fixed(")"), DIM);
                }
            }
            TagEnd::Image if self.embeds.pop() == Some(true) => self.end(TagEnd::Link),
            TagEnd::Image => {
                self.pop_style();
                self.links.pop();
                self.add(Text::Fixed("]"), DIM);
            }
            TagEnd::FootnoteDefinition => {
                self.flush();
                self.containers.pop();
                self.blank = true;
            }
            TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => {
                self.flush();
                self.blank = true;
            }
        }
    }
}
