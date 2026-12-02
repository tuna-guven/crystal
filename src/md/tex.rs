//! Math, second tier (MD20): common TeX turned into Unicode, one rule for
//! the viewer and live mode. Nothing is copied: a math's TeX becomes
//! pieces of the note's own text, each drawn as written, hidden, or as a
//! fixed symbol from the tables here.
//!
//! - A command (`\alpha`, `\to`, `\sum`) in `COMMANDS` is its symbol;
//!   `\left` and `\right` are hidden, the delimiter after them stays.
//! - `^` or `_` before one character, or a braced group of them, is
//!   superscript or subscript when Unicode has every one of them (`x^2`,
//!   `a_{ij}`, `e^{-1}`); otherwise it stays as written.
//! - Anything else stays TeX as written: an unknown command, `\frac`,
//!   `\text{…}`, a group in a group.
//!
//! Display math over several lines (in a quote, a list item) has each
//! later line's leading blanks and `>`s hidden, as the parser strips them.

use std::ops::Range;

/// How a piece of TeX is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// As written.
    Text,
    /// Not at all.
    Hidden,
    /// This symbol in its place.
    Symbol(&'static str),
}

/// A range of the note's text and how it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub range: Range<usize>,
    pub out: Out,
}

/// The TeX commands drawn as a symbol, sorted by name.
const COMMANDS: &[(&str, &str)] = &[
    (" ", " "),
    (",", " "),
    (":", " "),
    (";", " "),
    ("Delta", "Δ"),
    ("Gamma", "Γ"),
    ("Im", "ℑ"),
    ("Lambda", "Λ"),
    ("Leftarrow", "⇐"),
    ("Leftrightarrow", "⇔"),
    ("Longleftarrow", "⟸"),
    ("Longleftrightarrow", "⟺"),
    ("Longrightarrow", "⟹"),
    ("Omega", "Ω"),
    ("Phi", "Φ"),
    ("Pi", "Π"),
    ("Psi", "Ψ"),
    ("Re", "ℜ"),
    ("Rightarrow", "⇒"),
    ("Sigma", "Σ"),
    ("Theta", "Θ"),
    ("Upsilon", "Υ"),
    ("Xi", "Ξ"),
    ("aleph", "ℵ"),
    ("alpha", "α"),
    ("amalg", "⨿"),
    ("angle", "∠"),
    ("approx", "≈"),
    ("ast", "∗"),
    ("beta", "β"),
    ("bigcap", "⋂"),
    ("bigcup", "⋃"),
    ("bigodot", "⨀"),
    ("bigoplus", "⨁"),
    ("bigotimes", "⨂"),
    ("bigvee", "⋁"),
    ("bigwedge", "⋀"),
    ("bot", "⊥"),
    ("bullet", "•"),
    ("cap", "∩"),
    ("cdot", "·"),
    ("cdots", "⋯"),
    ("checkmark", "✓"),
    ("chi", "χ"),
    ("circ", "∘"),
    ("clubsuit", "♣"),
    ("colon", ":"),
    ("complement", "∁"),
    ("cong", "≅"),
    ("coprod", "∐"),
    ("cup", "∪"),
    ("dagger", "†"),
    ("dashv", "⊣"),
    ("ddagger", "‡"),
    ("ddots", "⋱"),
    ("degree", "°"),
    ("delta", "δ"),
    ("diamond", "⋄"),
    ("diamondsuit", "♢"),
    ("div", "÷"),
    ("dots", "…"),
    ("downarrow", "↓"),
    ("ell", "ℓ"),
    ("emptyset", "∅"),
    ("epsilon", "ϵ"),
    ("equiv", "≡"),
    ("eta", "η"),
    ("exists", "∃"),
    ("flat", "♭"),
    ("forall", "∀"),
    ("gamma", "γ"),
    ("ge", "≥"),
    ("geq", "≥"),
    ("gets", "←"),
    ("gg", "≫"),
    ("hbar", "ℏ"),
    ("heartsuit", "♡"),
    ("hookleftarrow", "↩"),
    ("hookrightarrow", "↪"),
    ("iff", "⟺"),
    ("iiint", "∭"),
    ("iint", "∬"),
    ("implies", "⟹"),
    ("in", "∈"),
    ("infty", "∞"),
    ("int", "∫"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("lVert", "‖"),
    ("lambda", "λ"),
    ("land", "∧"),
    ("langle", "⟨"),
    ("lceil", "⌈"),
    ("ldots", "…"),
    ("le", "≤"),
    ("leftarrow", "←"),
    ("leftrightarrow", "↔"),
    ("leq", "≤"),
    ("lfloor", "⌊"),
    ("ll", "≪"),
    ("lnot", "¬"),
    ("longleftarrow", "⟵"),
    ("longleftrightarrow", "⟷"),
    ("longmapsto", "⟼"),
    ("longrightarrow", "⟶"),
    ("lor", "∨"),
    ("lvert", "|"),
    ("mapsto", "↦"),
    ("mid", "∣"),
    ("models", "⊨"),
    ("mp", "∓"),
    ("mu", "μ"),
    ("nabla", "∇"),
    ("ne", "≠"),
    ("nearrow", "↗"),
    ("neg", "¬"),
    ("neq", "≠"),
    ("nexists", "∄"),
    ("ngeq", "≱"),
    ("ni", "∋"),
    ("nleq", "≰"),
    ("notin", "∉"),
    ("nu", "ν"),
    ("nwarrow", "↖"),
    ("odot", "⊙"),
    ("oint", "∮"),
    ("omega", "ω"),
    ("ominus", "⊖"),
    ("oplus", "⊕"),
    ("oslash", "⊘"),
    ("otimes", "⊗"),
    ("parallel", "∥"),
    ("partial", "∂"),
    ("perp", "⊥"),
    ("phi", "ϕ"),
    ("pi", "π"),
    ("pm", "±"),
    ("prec", "≺"),
    ("preceq", "⪯"),
    ("prime", "′"),
    ("prod", "∏"),
    ("propto", "∝"),
    ("psi", "ψ"),
    ("qquad", "    "),
    ("quad", "  "),
    ("rVert", "‖"),
    ("rangle", "⟩"),
    ("rceil", "⌉"),
    ("rfloor", "⌋"),
    ("rho", "ρ"),
    ("rightarrow", "→"),
    ("rvert", "|"),
    ("searrow", "↘"),
    ("setminus", "∖"),
    ("sharp", "♯"),
    ("sigma", "σ"),
    ("sim", "∼"),
    ("simeq", "≃"),
    ("spadesuit", "♠"),
    ("sqcap", "⊓"),
    ("sqcup", "⊔"),
    ("sqrt", "√"),
    ("square", "□"),
    ("star", "⋆"),
    ("subset", "⊂"),
    ("subseteq", "⊆"),
    ("subsetneq", "⊊"),
    ("succ", "≻"),
    ("succeq", "⪰"),
    ("sum", "∑"),
    ("supset", "⊃"),
    ("supseteq", "⊇"),
    ("supsetneq", "⊋"),
    ("swarrow", "↙"),
    ("tau", "τ"),
    ("therefore", "∴"),
    ("theta", "θ"),
    ("times", "×"),
    ("to", "→"),
    ("top", "⊤"),
    ("triangle", "△"),
    ("triangleq", "≜"),
    ("uparrow", "↑"),
    ("updownarrow", "↕"),
    ("upsilon", "υ"),
    ("varepsilon", "ε"),
    ("varnothing", "∅"),
    ("varphi", "φ"),
    ("varpi", "ϖ"),
    ("varrho", "ϱ"),
    ("varsigma", "ς"),
    ("vartheta", "ϑ"),
    ("vdash", "⊢"),
    ("vdots", "⋮"),
    ("vee", "∨"),
    ("wedge", "∧"),
    ("wp", "℘"),
    ("xi", "ξ"),
    ("zeta", "ζ"),
    ("{", "{"),
    ("|", "‖"),
    ("}", "}"),
];

/// Commands hidden whole: sizing that draws nothing of its own.
const HIDDEN: &[&str] = &["big", "Big", "bigg", "Bigg", "left", "right"];

/// Superscript characters, sorted.
const SUPER: &[(char, &str)] = &[
    ('(', "⁽"),
    (')', "⁾"),
    ('+', "⁺"),
    ('-', "⁻"),
    ('0', "⁰"),
    ('1', "¹"),
    ('2', "²"),
    ('3', "³"),
    ('4', "⁴"),
    ('5', "⁵"),
    ('6', "⁶"),
    ('7', "⁷"),
    ('8', "⁸"),
    ('9', "⁹"),
    ('=', "⁼"),
    ('T', "ᵀ"),
    ('a', "ᵃ"),
    ('b', "ᵇ"),
    ('c', "ᶜ"),
    ('d', "ᵈ"),
    ('e', "ᵉ"),
    ('f', "ᶠ"),
    ('g', "ᵍ"),
    ('h', "ʰ"),
    ('i', "ⁱ"),
    ('j', "ʲ"),
    ('k', "ᵏ"),
    ('l', "ˡ"),
    ('m', "ᵐ"),
    ('n', "ⁿ"),
    ('o', "ᵒ"),
    ('p', "ᵖ"),
    ('r', "ʳ"),
    ('s', "ˢ"),
    ('t', "ᵗ"),
    ('u', "ᵘ"),
    ('v', "ᵛ"),
    ('w', "ʷ"),
    ('x', "ˣ"),
    ('y', "ʸ"),
    ('z', "ᶻ"),
];

/// Subscript characters, sorted.
const SUB: &[(char, &str)] = &[
    ('(', "₍"),
    (')', "₎"),
    ('+', "₊"),
    ('-', "₋"),
    ('0', "₀"),
    ('1', "₁"),
    ('2', "₂"),
    ('3', "₃"),
    ('4', "₄"),
    ('5', "₅"),
    ('6', "₆"),
    ('7', "₇"),
    ('8', "₈"),
    ('9', "₉"),
    ('=', "₌"),
    ('a', "ₐ"),
    ('e', "ₑ"),
    ('h', "ₕ"),
    ('i', "ᵢ"),
    ('j', "ⱼ"),
    ('k', "ₖ"),
    ('l', "ₗ"),
    ('m', "ₘ"),
    ('n', "ₙ"),
    ('o', "ₒ"),
    ('p', "ₚ"),
    ('r', "ᵣ"),
    ('s', "ₛ"),
    ('t', "ₜ"),
    ('u', "ᵤ"),
    ('v', "ᵥ"),
    ('x', "ₓ"),
];

fn symbol(name: &str) -> Option<&'static str> {
    let i = COMMANDS.binary_search_by(|(n, _)| (*n).cmp(name)).ok()?;
    COMMANDS.get(i).map(|c| c.1)
}

fn script(table: &[(char, &'static str)], c: char) -> Option<&'static str> {
    let i = table.binary_search_by(|(k, _)| k.cmp(&c)).ok()?;
    table.get(i).map(|t| t.1)
}

/// The pieces of the TeX at `range` in `text`, in order, covering it.
pub fn pieces(text: &str, range: Range<usize>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    // Text and hidden pieces next to their like are joined; each symbol
    // stands for its own range.
    let mut put = |range: Range<usize>, o: Out| {
        if range.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut()
            && last.range.end == range.start
            && last.out == o
            && matches!(o, Out::Text | Out::Hidden)
        {
            last.range.end = range.end;
        } else {
            out.push(Piece { range, out: o });
        }
    };
    let bytes = text.as_bytes();
    let end = range.end;
    let mut at = range.start;
    while at < end {
        let c = text[at..].chars().next().unwrap_or(' ');
        let next = at + c.len_utf8();
        match c {
            // A later line's leading blanks and `>`s.
            '\n' => {
                put(at..next, Out::Text);
                let lead = text[next..end]
                    .bytes()
                    .take_while(|b| matches!(b, b' ' | b'\t' | b'>'))
                    .count();
                put(next..next + lead, Out::Hidden);
                at = next + lead;
            }
            '\\' => {
                let letters = text[next..end]
                    .bytes()
                    .take_while(u8::is_ascii_alphabetic)
                    .count();
                let name_end = if letters > 0 {
                    next + letters
                } else {
                    text[next..end]
                        .chars()
                        .next()
                        .map_or(next, |c| next + c.len_utf8())
                };
                let name = &text[next..name_end];
                if HIDDEN.contains(&name) {
                    put(at..name_end, Out::Hidden);
                } else if let Some(s) = symbol(name) {
                    put(at..name_end, Out::Symbol(s));
                } else {
                    put(at..name_end.max(next), Out::Text);
                }
                at = name_end.max(next);
            }
            '^' | '_' => {
                let table = if c == '^' { SUPER } else { SUB };
                // One character, or a braced group with no group in it.
                let (inner, after) = if bytes.get(next) == Some(&b'{') {
                    match text[next + 1..end].find(['{', '}']) {
                        Some(i) if text.as_bytes().get(next + 1 + i) == Some(&b'}') => {
                            (next + 1..next + 1 + i, next + 2 + i)
                        }
                        _ => (next..next, next),
                    }
                } else {
                    let len = text[next..end].chars().next().map_or(0, char::len_utf8);
                    (next..next + len, next + len)
                };
                let scripted: Option<Vec<(Range<usize>, &'static str)>> = text[inner.clone()]
                    .char_indices()
                    .map(|(i, c)| {
                        let s = script(table, c)?;
                        Some((inner.start + i..inner.start + i + c.len_utf8(), s))
                    })
                    .collect();
                match scripted.filter(|s| !s.is_empty()) {
                    Some(chars) => {
                        put(at..inner.start, Out::Hidden);
                        for (r, s) in chars {
                            put(r, Out::Symbol(s));
                        }
                        put(inner.end..after, Out::Hidden);
                        at = after;
                    }
                    None => {
                        put(at..next, Out::Text);
                        at = next;
                    }
                }
            }
            _ => {
                put(at..next, Out::Text);
                at = next;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The TeX as drawn.
    fn drawn(tex: &str) -> String {
        pieces(tex, 0..tex.len())
            .into_iter()
            .map(|p| match p.out {
                Out::Text => tex[p.range].to_owned(),
                Out::Hidden => String::new(),
                Out::Symbol(s) => s.to_owned(),
            })
            .collect()
    }

    #[test]
    fn tables_are_sorted() {
        assert!(COMMANDS.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(SUPER.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(SUB.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(COMMANDS.len() >= 190, "{}", COMMANDS.len());
    }

    /// Every symbol is safe on screen: no control, BiDi or invisible
    /// character the grid would refuse (MD22).
    #[test]
    fn symbols_are_safe_to_draw() {
        let all = COMMANDS.iter().map(|c| c.1);
        let scripts = SUPER.iter().chain(SUB).map(|c| c.1);
        for symbol in all.chain(scripts) {
            assert!(!symbol.is_empty());
            assert!(
                !symbol.chars().any(crate::ui::grid::is_forbidden),
                "{symbol:?}"
            );
        }
    }

    #[test]
    fn common_tex_becomes_unicode() {
        for (tex, want) in [
            ("\\alpha + \\beta", "α + β"),
            ("x^2 + y_1", "x² + y₁"),
            ("e^{-i\\pi}", "e^{-iπ}"),
            ("e^{-1}", "e⁻¹"),
            ("a_{ij}", "aᵢⱼ"),
            ("\\sum_{i=0}^{n} x_i", "∑ᵢ₌₀ⁿ xᵢ"),
            ("\\int_0^\\infty f", "∫₀^∞ f"),
            ("A \\to B \\implies C", "A → B ⟹ C"),
            ("\\left( x \\right)", "( x )"),
            ("\\{a\\} \\| b", "{a} ‖ b"),
            ("\\frac{a}{b}", "\\frac{a}{b}"),
            ("\\alphax", "\\alphax"),
            ("x^q", "x^q"),
            ("x^{a{b}}", "x^{a{b}}"),
            ("x^", "x^"),
            ("\\", "\\"),
            ("a\n> > b", "a\nb"),
        ] {
            assert_eq!(drawn(tex), want, "{tex:?}");
        }
    }

    proptest::proptest! {
        /// The pieces cover the TeX in order; TeX with no `\`, `^` or `_`
        /// (on one line) comes out unchanged, as does any unknown command.
        #[test]
        fn unknown_input_comes_out_unchanged(
            tex in "([a-z0-9 +=(){}.,é]|\\\\Q[a-z]{0,4}|\\\\[A-Z][a-z]{3,6}x){0,30}"
        ) {
            let all = pieces(&tex, 0..tex.len());
            let mut at = 0;
            for p in &all {
                proptest::prop_assert_eq!(p.range.start, at);
                at = p.range.end;
            }
            proptest::prop_assert_eq!(at, tex.len());
            proptest::prop_assert_eq!(drawn(&tex), tex.clone());
        }
    }
}
