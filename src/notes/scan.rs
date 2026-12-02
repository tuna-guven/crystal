//! Reading one Markdown note for the index (decision 0034): its tags
//! (outside code), its links, headings, block ids and aliases, in one pass
//! of the same parser the renderer uses, so the index and the screen
//! never disagree on what is a link. Plain text notes are not scanned.

use pulldown_cmark::{Event, LinkType, Tag, TagEnd};
use zeroize::Zeroizing;

use super::*;
use crate::md::comment::{comments, hidden};
use crate::md::notelink::note_link;
use crate::md::props;
use crate::md::render::block_id;
use crate::md::{events, heading_text, push_wiped};

/// What a Markdown note says about itself.
#[derive(Default)]
pub(super) struct Scan {
    pub(super) tags: Vec<Zeroizing<String>>,
    pub(super) links: Vec<Link>,
    pub(super) headings: Vec<Zeroizing<String>>,
    pub(super) blocks: Vec<Zeroizing<String>>,
    pub(super) aliases: Vec<Zeroizing<String>>,
}

/// Obsidian tags, wikilink targets, headings and block ids in Markdown;
/// tags only outside code.
pub(super) fn scan(body: &str) -> Scan {
    let mut tags = Vec::new();
    let mut links = Vec::new();
    let mut aliases = Vec::new();
    let mut headings = Vec::new();
    let mut heading: Option<Zeroizing<String>> = None;
    let mut in_code = false;
    let mut front = false;
    // A heading or `^id` wholly in a comment is hidden, so not indexed;
    // links and tags in comments are, as in Obsidian (MD15).
    let comments = comments(body);
    for (event, range) in events(body) {
        if let (Some(h), Some(text)) = (&mut heading, heading_text(&event)) {
            push_wiped(h, text);
        }
        match event {
            Event::Start(Tag::CodeBlock(_)) => in_code = true,
            Event::End(TagEnd::CodeBlock) => in_code = false,
            // Frontmatter is no Markdown: only its `tags` property holds
            // tags, and a value that is one `[[link]]` is a link, as in
            // Obsidian (decision 0080).
            Event::Start(Tag::MetadataBlock(_)) => front = true,
            Event::End(TagEnd::MetadataBlock(_)) => front = false,
            Event::Text(_) if front => {
                let inner = &body[range];
                let found = props::tags(inner).into_iter().map(|t| &inner[t]);
                tags.extend(found.map(|t| Zeroizing::new(t.to_owned())));
                let found = props::links(inner).into_iter().map(|l| &inner[l.target]);
                links.extend(found.map(|t| Link {
                    target: Zeroizing::new(t.to_owned()),
                    form: Form::Wiki,
                }));
                // `aliases` (Obsidian's key, any case), a list or one
                // value; an empty one is none (LK6), and so is one that
                // would end the link it is written in, `[[Note|alias]]`
                // (`[[`, `]]` or `|`, LK9).
                for prop in props::props(inner) {
                    if let props::Prop::Field { key, values } = prop
                        && inner[key].eq_ignore_ascii_case("aliases")
                    {
                        let found = values.into_iter().map(|v| inner[v].trim());
                        let fits = |v: &&str| {
                            !v.is_empty()
                                && !v.contains("[[")
                                && !v.contains("]]")
                                && !v.contains('|')
                        };
                        aliases.extend(found.filter(fits).map(|v| Zeroizing::new(v.to_owned())));
                    }
                }
            }
            // The heading's source is at least as long as its text
            // (entities only shrink), so the buffer never reallocates.
            Event::Start(Tag::Heading { .. }) => {
                heading = Some(Zeroizing::new(String::with_capacity(range.len())));
            }
            Event::End(TagEnd::Heading(_)) => {
                let found = heading.take();
                if !hidden(&comments, body, &range) {
                    headings.extend(found);
                }
            }
            // Inline code and HTML hold no tags.
            Event::Text(text) if !in_code => tags_in(&text, &mut tags),
            // An embed, `![[name]]`, is parsed as an image; as in Obsidian
            // it is a link too (backlinks, `links`), drawn as a link to
            // the note (decision 0080).
            Event::Start(
                Tag::Link {
                    link_type: LinkType::WikiLink { .. },
                    dest_url,
                    ..
                }
                | Tag::Image {
                    link_type: LinkType::WikiLink { .. },
                    dest_url,
                    ..
                },
            ) => links.push(Link {
                target: Zeroizing::new(dest_url.to_string()),
                form: Form::Wiki,
            }),
            // A Markdown link or image naming a note (decision 0082); not
            // an autolink or an address, which name no note.
            Event::Start(
                Tag::Link {
                    link_type,
                    dest_url,
                    ..
                }
                | Tag::Image {
                    link_type,
                    dest_url,
                    ..
                },
            ) if !matches!(link_type, LinkType::Autolink | LinkType::Email) => {
                if let Some(found) = note_link(&dest_url).filter(|l| !l.file) {
                    links.push(Link {
                        target: found.target,
                        form: Form::Markdown,
                    });
                }
            }
            _ => {}
        }
    }
    let mut at = 0;
    let mut blocks = Vec::new();
    for line in body.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some((cut, id)) = block_id(line)
            && !hidden(&comments, body, &(start + cut..start + line.len()))
        {
            blocks.push(Zeroizing::new(id.to_owned()));
        }
    }
    Scan {
        tags,
        links,
        headings,
        blocks,
        aliases,
    }
}

/// `#tag` at the start or after whitespace: letters, digits, `_`, `-`,
/// `/`, and not only digits (`#1` is not a tag).
pub(super) fn tags_in(text: &str, out: &mut Vec<Zeroizing<String>>) {
    let mut previous = ' ';
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '#' && previous.is_whitespace() {
            let start = at + 1;
            let mut end = start;
            while let Some(&(i, n)) = chars.peek() {
                if n.is_alphanumeric() || matches!(n, '_' | '-' | '/') {
                    end = i + n.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let tag = text[start..end].trim_end_matches('/');
            if !tag.is_empty() && !tag.chars().all(|c| c.is_ascii_digit()) {
                out.push(Zeroizing::new(tag.to_owned()));
            }
            previous = ' ';
            continue;
        }
        previous = c;
    }
}
