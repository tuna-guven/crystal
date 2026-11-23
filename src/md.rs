//! Markdown and plain text for the screen: the sanitizer (`safe`), the
//! renderer over pulldown-cmark events (`render`), and the check of which
//! link targets may be clickable (`link`), and the blocks a link can
//! point into (`blocks`).

use pulldown_cmark::{Event, Options};
use zeroize::Zeroizing;

/// The one set of parser options for Markdown notes: the renderer, live
/// mode, the note index and the block finder all read notes the same way,
/// so a link, tag or heading Crystal draws is one it indexes, and the
/// reverse (decision 0080).
pub const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_WIKILINKS);

pub mod blocks;
pub mod link;
pub mod render;
pub mod safe;

/// What an event inside a heading adds to the heading's text, one rule
/// for the index, the viewer and live mode's jumps, so a `[[#heading]]`
/// the index suggests is one the viewer finds (decision 0080): text,
/// inline code and HTML as parsed, a line break as one space. What else
/// the viewer draws (a link's address, a task box) is no part of it.
pub fn heading_text<'e>(event: &'e Event<'_>) -> Option<&'e str> {
    match event {
        Event::Text(t) | Event::Code(t) | Event::InlineHtml(t) => Some(t),
        Event::SoftBreak | Event::HardBreak => Some(" "),
        _ => None,
    }
}

/// Appends `text` to `buffer`; if it would not fit, moves to a larger
/// buffer first so the old one is wiped, never reallocated in place.
pub fn push_wiped(buffer: &mut Zeroizing<String>, text: &str) {
    let needed = buffer.len() + text.len();
    if needed > buffer.capacity() {
        let mut larger = Zeroizing::new(String::with_capacity(needed.max(buffer.capacity() * 2)));
        larger.push_str(buffer);
        *buffer = larger;
    }
    buffer.push_str(text);
}
