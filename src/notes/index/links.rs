//! Following links (decision 0034, LK2): where a `[[link]]` or a
//! Markdown link to a note leads (a note, and a heading or block in it),
//! which links lead nowhere and why (`Broken`), and the links between notes
//! both ways (backlinks).

use super::*;

impl Notes {
    /// Where `target`, a link in note `from`, leads: a note and, if
    /// given, a heading or block that exists in it.
    pub fn resolve<'t>(
        &self,
        from: usize,
        target: &'t str,
    ) -> Result<(usize, Option<Fragment<'t>>), Broken> {
        let (name, fragment) = split_target(target);
        let note = if name.is_empty() {
            from
        } else {
            match self.find(name) {
                Found::One(index) => index,
                Found::None => return Err(Broken::NoNote),
                Found::Ambiguous(_) => return Err(Broken::Ambiguous),
            }
        };
        self.fragment_in(note, fragment)
    }

    /// `note` and `fragment`, if it names a heading or block `note` has.
    fn fragment_in<'t>(
        &self,
        note: usize,
        fragment: Option<Fragment<'t>>,
    ) -> Result<(usize, Option<Fragment<'t>>), Broken> {
        match &fragment {
            Some(Fragment::Heading(h)) if !self.headings[note].iter().any(|x| eq_ci(x, h)) => {
                Err(Broken::NoHeading)
            }
            Some(Fragment::Block(id)) if !self.blocks[note].iter().any(|x| x.as_str() == *id) => {
                Err(Broken::NoBlock)
            }
            _ => Ok((note, fragment)),
        }
    }

    /// The notes with a link that leads to `note`, in note order.
    pub fn backlinks(&self, note: usize) -> Vec<usize> {
        (0..self.len())
            .filter(|&from| {
                from != note
                    && self.links[from]
                        .iter()
                        .any(|l| matches!(self.resolve_link(from, l), Ok((to, _)) if to == note))
            })
            .collect()
    }

    /// The notes `note` links to, once each, in note order: the other
    /// direction of `backlinks` (`search --linked`). A link to itself or
    /// one that leads nowhere is left out.
    pub fn links_from(&self, note: usize) -> Vec<usize> {
        let mut to: Vec<usize> = self.links[note]
            .iter()
            .filter_map(|l| self.resolve_link(note, l).ok())
            .map(|(to, _)| to)
            .filter(|&to| to != note)
            .collect();
        to.sort_unstable();
        to.dedup();
        to
    }

    /// Every link that leads nowhere: (note, link, why).
    pub fn broken_links(&self) -> Vec<(usize, &Link, Broken)> {
        let mut broken = Vec::new();
        for from in 0..self.len() {
            for link in &self.links[from] {
                if let Err(why) = self.resolve_link(from, link) {
                    broken.push((from, link, why));
                }
            }
        }
        broken
    }

    /// A note's links, in order (the pager and `links` go through
    /// `resolve`, `backlinks` and `broken_links`).
    #[cfg(test)]
    pub fn links(&self, index: usize) -> &[Link] {
        &self.links[index]
    }

    /// Where `link`, in note `from`, leads: a `[[link]]` as `resolve`
    /// finds it, a Markdown link by its path (`find_path`).
    pub fn resolve_link<'t>(
        &self,
        from: usize,
        link: &'t Link,
    ) -> Result<(usize, Option<Fragment<'t>>), Broken> {
        self.resolve_as(from, &link.target, link.form)
    }

    /// `resolve_link` for a target written in `form` (the pager's links).
    pub fn resolve_as<'t>(
        &self,
        from: usize,
        target: &'t str,
        form: Form,
    ) -> Result<(usize, Option<Fragment<'t>>), Broken> {
        match form {
            Form::Wiki => self.resolve(from, target),
            Form::Markdown => {
                let (path, fragment) = split_target(target);
                let note = if path.is_empty() {
                    from
                } else {
                    match self.find_path(from, path) {
                        Found::One(index) => index,
                        Found::None => return Err(Broken::NoNote),
                        Found::Ambiguous(_) => return Err(Broken::Ambiguous),
                    }
                };
                self.fragment_in(note, fragment)
            }
        }
    }
}
