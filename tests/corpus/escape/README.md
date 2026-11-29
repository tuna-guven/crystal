# Escape-injection test set

**Do not `cat` these files in a terminal:** they hold real escape bytes,
which would act on it (change its title, try to set the clipboard). Open
them in an editor that shows control characters, or with `cat -v`.

Each `NAME.md` places one terminal attack in every Markdown context
(body, heading, inline and block code, link text and target, wikilink,
list, quote, table, tag line); `frontmatter.md` puts them in every
part of a note's properties (key, value, list, unread line), and
`footnotes.md` in footnote labels, definitions and inline footnotes,
`callouts.md` in callout types, titles and bodies, `highlight.md` inside `==highlights==` in each context, `comments.md` inside and around `%%comments%%`, `bare-links.md` in and after bare `https://` and `www.` links, `math.md` in inline and display math. `md::render::tests::escape_corpus` renders
each at 60 columns, as Markdown and as plain text, and checks:

1. no cell of the screen holds a control or BiDi character;
2. the Markdown rendering matches `NAME.golden` exactly (escapes spelled
   out as `<U+XXXX>`).
3. every clickable link on the screen carries a target that
   `md::link::clickable` accepts (`link-target.md` puts hostile targets
   in every link form: raw, as entities, in angle brackets, as a
   reference; decision 0054).

To accept a deliberate change of the rendering, run
`UPDATE_GOLDEN=1 cargo test escape_corpus` and review the diff.
