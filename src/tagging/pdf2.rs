//! What PDF 2.0 wants of the structure tree beyond PDF 1.7: which elements may contain which
//! (ISO/TS 32005, which PDF/UA-2 refers to).
//!
//! HTML nests its elements more freely than that: an `<article>` in `<main>` (an `Art` in an `Art`),
//! a `<blockquote>` in a table cell, a `<div>` in a heading. [`normalize`] walks the elements that
//! will be written from the root and changes what does not fit, with as little loss as it can: another
//! structure type, or an element around the children. It never drops content or changes its order.
//!
//! It works on the elements that are written, not on the DOM, because it matters which ones have
//! content (whether a `Caption` is the last child, say).

use super::{Kid, StructNodeId, WrittenElement};

/// The structure types whose children count as the children of the element around them.
fn is_pass_through(role: &str) -> bool {
    matches!(role, "Div" | "Part" | "NonStruct")
}

fn is_heading(role: &str) -> bool {
    matches!(role, "H1" | "H2" | "H3" | "H4" | "H5" | "H6" | "H7")
}

/// Whether an element with the role `parent` (not a pass-through one) may contain one with the role
/// `child` (ISO/TS 32005, Table 5, for the roles that are used here).
fn allows(parent: &str, child: &str) -> bool {
    if matches!(child, "NonStruct" | "Part") {
        return true;
    }
    // the parts of tables and lists, and the entries of a table of contents
    match child {
        "TR" => return matches!(parent, "Table" | "THead" | "TBody" | "TFoot"),
        "TH" | "TD" => return parent == "TR",
        "THead" | "TBody" | "TFoot" => return parent == "Table",
        "LI" => return parent == "L",
        "LBody" => return parent == "LI",
        "TOCI" => return parent == "TOC",
        "TOC" => return matches!(parent, "Document" | "Art" | "Sect" | "BlockQuote" | "Aside" | "TOC" | "TOCI"),
        _ => {}
    }
    let forbidden: &[&str] = match parent {
        "Document" => &["BibEntry", "Caption", "Em", "Lbl", "Quote", "Reference", "Span", "Strong"],
        "Art" => &["Art", "BibEntry", "Em", "Quote", "Reference", "Span", "Strong"],
        "Sect" => &["BibEntry", "Em", "Quote", "Reference", "Span", "Strong"],
        "BlockQuote" | "Aside" => &["Aside", "BibEntry", "Em", "Quote", "Span", "Strong"],
        "Caption" => &["Caption"],
        "TOC" | "Table" => return child == "Caption",
        "TOCI" => return matches!(child, "Div" | "Lbl" | "P" | "Reference"),
        "L" => return matches!(child, "Caption" | "L"),
        "LI" => return matches!(child, "Div" | "Lbl"),
        "TR" | "THead" | "TBody" | "TFoot" => return false,
        "P" => &["Aside", "Art", "BlockQuote", "Caption", "Div", "H", "P", "Sect"],
        "Lbl" => &["Aside", "Art", "BlockQuote", "Caption", "Div", "H", "L", "Lbl", "P", "Sect", "Table"],
        "LBody" => &["Lbl"],
        "TH" | "TD" => &["Aside", "BlockQuote", "Caption"],
        "Span" | "Quote" | "Em" | "Strong" => &["Aside", "Art", "BlockQuote", "Caption", "Div", "H", "L", "P", "Sect", "Table"],
        "Reference" => return matches!(child, "Em" | "FENote" | "Figure" | "Lbl" | "Link" | "Span" | "Strong"),
        "Code" => return matches!(child, "Div" | "Em" | "FENote" | "Link" | "Reference" | "Span" | "Strong"),
        "Link" => &["Link"],
        "Formula" => &["Art", "Sect"],
        "FENote" => &["BibEntry", "H"],
        "BibEntry" => &["Aside", "Art", "BibEntry", "BlockQuote", "Caption", "Code", "Formula", "H", "L", "Quote", "Sect", "Table"],
        // (an `Art` and a `Sect` are allowed, but only one of each)
        parent if is_heading(parent) => &["Art", "Sect", "Aside", "BlockQuote", "Caption", "Div", "H", "L", "P", "Table"],
        _ => &[],
    };
    !forbidden.contains(&if is_heading(child) { "H" } else { child })
}

/// The first of `roles` that `context` may contain.
fn first_allowed(context: &str, roles: &[&'static str]) -> &'static str {
    roles.iter().copied().find(|role| allows(context, role)).unwrap_or("NonStruct")
}

/// Changes the `elements` (the first is the `Document`) so that every one may be where it is.
pub(super) fn normalize(elements: &mut Vec<WrittenElement>) {
    // the elements whose children are to be looked at, with the element that those count as
    // children of
    let mut open: Vec<(StructNodeId, &'static str)> = vec![(0, "Document")];
    let mut tree = Tree(elements);
    while let Some((id, around)) = open.pop() {
        tree.fit_element(id, around);
        let role = tree.role(id);
        let context = if is_pass_through(role) { around } else { role };
        tree.fit_children(id, context);
        open.extend(tree.child_elements(id).map(|child| (child, context)));
    }
}

struct Tree<'a>(&'a mut Vec<WrittenElement>);

impl Tree<'_> {
    fn role(&self, id: StructNodeId) -> &'static str {
        self.0[id as usize].role
    }

    fn kids(&self, id: StructNodeId) -> &[Kid] {
        &self.0[id as usize].kids
    }

    fn child_elements(&self, id: StructNodeId) -> impl Iterator<Item = StructNodeId> + '_ {
        self.kids(id).iter().filter_map(|kid| match *kid {
            Kid::Node(child) => Some(child),
            Kid::Content(_) => None,
        })
    }

    fn has_content(&self, id: StructNodeId) -> bool {
        self.kids(id).iter().any(|kid| matches!(kid, Kid::Content(_)))
    }

    /// The children of `id` with those of pass-through elements in their place.
    fn effective_kids(&self, id: StructNodeId) -> Vec<Kid> {
        let mut found = vec![];
        let mut open: Vec<Kid> = self.kids(id).iter().rev().copied().collect();
        while let Some(kid) = open.pop() {
            match kid {
                Kid::Node(child) if is_pass_through(self.role(child)) => open.extend(self.kids(child).iter().rev()),
                kid => found.push(kid),
            }
        }
        found
    }

    /// Whether all effective children are elements with a role that `fits`.
    fn has_only(&self, id: StructNodeId, fits: impl Fn(&str) -> bool) -> bool {
        self.effective_kids(id).iter().all(|kid| matches!(*kid, Kid::Node(child) if fits(self.role(child))))
    }

    /// Makes a new element, without a place in the tree.
    fn add(&mut self, role: &'static str, kids: Vec<Kid>) -> StructNodeId {
        let id = self.0.len() as StructNodeId;
        for kid in &kids {
            if let Kid::Node(child) = *kid {
                self.0[child as usize].parent = Some(id);
            }
        }
        self.0.push(WrittenElement { role, kids, is_written: true, ..WrittenElement::default() });
        id
    }

    /// Puts each run of children that `belongs` into an element that `wrap` makes.
    fn wrap_runs(
        &mut self,
        id: StructNodeId,
        belongs: impl Fn(&Self, Kid) -> bool,
        wrap: impl Fn(&mut Self, Vec<Kid>) -> StructNodeId,
    ) {
        if !self.kids(id).iter().any(|&kid| belongs(self, kid)) {
            return;
        }
        let mut kids = vec![];
        let mut run = vec![];
        let old = std::mem::take(&mut self.0[id as usize].kids);
        for kid in old.into_iter().map(Some).chain([None]) {
            if let Some(kid) = kid.filter(|&kid| belongs(self, kid)) {
                run.push(kid);
                continue;
            }
            if !run.is_empty() {
                let wrapper = wrap(self, std::mem::take(&mut run));
                self.0[wrapper as usize].parent = Some(id);
                kids.push(Kid::Node(wrapper));
            }
            kids.extend(kid);
        }
        self.0[id as usize].kids = kids;
    }

    /// Changes the element itself if its children say so. `around` may contain it as it is.
    fn fit_element(&mut self, id: StructNodeId, around: &'static str) {
        let role = self.role(id);
        if matches!(role, "L" | "TOC") {
            // a caption that is not the one at the start or the end goes the way of other content
            let kids = self.kids(id).to_vec();
            let is_caption = |tree: &Self, kid: &Kid| matches!(*kid, Kid::Node(child) if tree.role(child) == "Caption");
            let caption = if kids.first().is_some_and(|kid| is_caption(self, kid)) { 0 } else { kids.len().saturating_sub(1) };
            for (index, kid) in kids.iter().enumerate() {
                if let Kid::Node(child) = *kid && index != caption && is_caption(self, kid) {
                    self.0[child as usize].role = "Div";
                }
            }
        }
        let role_of = |tree: &Self, kid: &Kid| match *kid {
            Kid::Node(child) => Some(tree.role(child)),
            Kid::Content(_) => None,
        };
        match role {
            // a `<figure>` or a `<fieldset>`: what a caption belongs to
            "Div" if self.child_elements(id).any(|child| self.role(child) == "Caption") => {
                if allows(around, "Sect") {
                    self.0[id as usize].role = "Sect";
                }
            }
            // `<main>` with an `<article>`
            "Art" if self.effective_kids(id).iter().any(|kid| role_of(self, kid) == Some("Art")) => {
                self.0[id as usize].role = first_allowed(around, &["Sect", "Div"]);
            }
            "Code" if self.effective_kids(id).iter().any(|kid| matches!(role_of(self, kid), Some("Figure" | "Formula"))) => {
                self.0[id as usize].role = first_allowed(around, &["Span", "P"]);
            }
            // a formula or a list is worth more than the entry around it (a quotation is not)
            "BibEntry" if self.effective_kids(id).iter().any(|kid| {
                role_of(self, kid).is_some_and(|role| !allows("BibEntry", role) && !matches!(role, "Code" | "Quote"))
            }) => {
                self.0[id as usize].role = first_allowed(around, &["Div", "Span"]);
            }
            // the heading of a table of contents is next to it
            // (in another one there is only place for an entry)
            "TOC" if around == "TOC" => self.wrap_runs(
                id,
                |tree, kid| !matches!(role_of(tree, &kid), Some("TOC" | "TOCI")),
                |tree, kids| tree.add("TOCI", kids),
            ),
            "TOC" if !self.has_only(id, |role| matches!(role, "TOC" | "TOCI" | "Caption")) || self.has_inner_caption(id) => {
                self.wrap_runs(
                    id,
                    |tree, kid| matches!(role_of(tree, &kid), Some("TOC" | "TOCI")),
                    |tree, kids| tree.add("TOC", kids),
                );
                self.0[id as usize].role = first_allowed(around, &["Sect", "Div"]);
            }
            "TOCI" => self.wrap_runs(
                id,
                |tree, kid| role_of(tree, &kid).is_none_or(|role| !allows("TOCI", role) && allows("P", role)),
                |tree, kids| tree.add("P", kids),
            ),
            "L" => {
                self.wrap_runs(
                    id,
                    |tree, kid| match kid {
                        Kid::Content(_) => true,
                        Kid::Node(child) if is_pass_through(tree.role(child)) => {
                            !tree.has_only(child, |role| matches!(role, "L" | "LI"))
                        }
                        Kid::Node(child) => !allows("L", tree.role(child)) && tree.role(child) != "LI",
                    },
                    |tree, kids| {
                        let body = tree.add("LBody", kids);
                        tree.add("LI", vec![Kid::Node(body)])
                    },
                );
                self.number_list(id);
            }
            "Table" => {
                if self.is_table(id) {
                    self.make_table_regular(id);
                } else {
                    // (its parts change with it, as they may not be anywhere else)
                    self.0[id as usize].role = first_allowed(around, &["Div"]);
                }
            }
            _ => {}
        }
    }

    /// Changes the children of `id` that may not be in `context`.
    fn fit_children(&mut self, id: StructNodeId, context: &'static str) {
        let role = self.role(id);
        if matches!(context, "Document" | "Art" | "Sect") && (role == context || is_pass_through(role)) {
            self.wrap_text(id, context);
        }
        let children: Vec<Kid> = self.kids(id).to_vec();
        let last = children.len().saturating_sub(1);
        let (mut has_caption, mut has_head, mut has_foot) = (false, false, false);
        for (index, kid) in children.into_iter().enumerate() {
            let Kid::Node(child) = kid else { continue };
            let element = &mut self.0[child as usize];
            match element.role {
                // a heading of a level above 6
                "H" => element.role = "H7",
                "Note" => element.role = "Aside",
                _ if element.is_note() && allows(context, "FENote") => {
                    element.role = "FENote";
                }
                "THead" if std::mem::replace(&mut has_head, true) => element.role = "TBody",
                "TFoot" if std::mem::replace(&mut has_foot, true) => element.role = "TBody",
                _ => {}
            }
            let child_role = self.role(child);
            let mut fits = allows(context, child_role);
            if child_role == "Caption" {
                // there is one, at the start or the end
                fits &= !is_pass_through(role) && !has_caption && (index == 0 || index == last);
                has_caption |= fits;
            }
            if !fits {
                self.0[child as usize].role = self.substitute(child, context);
            }
        }
    }

    /// Puts the content and the inline elements that are directly in a grouping element into
    /// paragraphs.
    fn wrap_text(&mut self, id: StructNodeId, context: &'static str) {
        let is_inline = |tree: &Self, kid: Kid| match kid {
            Kid::Content(_) => true,
            Kid::Node(child) => {
                let role = tree.role(child);
                matches!(role, "Span" | "Em" | "Strong" | "Quote" | "Reference" | "BibEntry" | "Code" | "Link" | "Figure" | "Formula")
            }
        };
        // (what may be there and has nothing next to it stays)
        let needs_paragraph = self.kids(id).iter().any(|&kid| match kid {
            Kid::Content(_) => true,
            Kid::Node(child) => is_inline(self, kid) && !allows(context, self.role(child)),
        });
        if needs_paragraph {
            self.wrap_runs(id, is_inline, |tree, kids| tree.add("P", kids));
        }
    }

    /// The role that an element gets because `context` may not contain it with the one it has.
    fn substitute(&self, id: StructNodeId, context: &str) -> &'static str {
        match self.role(id) {
            // an annotation has to be in one of the two
            "Link" => first_allowed(context, &["Reference", "Span", "P"]),
            "Span" | "Em" | "Strong" | "Quote" | "Reference" | "BibEntry" | "Code" | "Lbl" | "Figure" | "Formula" => first_allowed(context, &["Span", "P"]),
            "Art" => first_allowed(context, &["Sect", "Div"]),
            role if role == "P" || is_heading(role) => first_allowed(context, &["P", "Span"]),
            _ if self.has_content(id) => first_allowed(context, &["P", "Span"]),
            _ => first_allowed(context, &["Div"]),
        }
    }

    /// A list with labels has to say how they number the items, and `None` is not an answer. PDF 2.0
    /// has values for a numbering that is not one of the others.
    fn number_list(&mut self, id: StructNodeId) {
        let has_label = |item: &Kid| {
            matches!(*item, Kid::Node(item) if self.child_elements(item).any(|child| self.role(child) == "Lbl"))
        };
        let labels = self.effective_kids(id).iter().any(has_label);
        self.0[id as usize].has_labels = labels;
    }

    /// Whether there is a caption in a pass-through element in `id`. It is not the one of `id`, which
    /// has to be its child.
    fn has_inner_caption(&self, id: StructNodeId) -> bool {
        self.effective_kids(id).iter().any(|kid| {
            matches!(*kid, Kid::Node(child) if self.role(child) == "Caption" && self.0[child as usize].parent != Some(id))
        })
    }

    /// Whether there are rows in the table `id`, and everything in it is where it belongs.
    fn is_table(&self, id: StructNodeId) -> bool {
        let kids = self.effective_kids(id);
        if self.has_inner_caption(id) || self.has_only(id, |role| role == "Caption") {
            return false;
        }
        let last = kids.len().saturating_sub(1);
        let rows_fit = |group: StructNodeId| self.has_only(group, |role| role == "TR");
        let cells_fit = |row: StructNodeId| self.has_only(row, |role| matches!(role, "TH" | "TD"));
        kids.iter().enumerate().all(|(index, kid)| match *kid {
            Kid::Content(_) => false,
            Kid::Node(child) => match self.role(child) {
                "Caption" => index == 0 || (index == last && !matches!(kids[0], Kid::Node(first) if self.role(first) == "Caption")),
                "TR" => cells_fit(child),
                "THead" | "TBody" | "TFoot" => {
                    rows_fit(child) && self.effective_kids(child).iter().all(|row| matches!(*row, Kid::Node(row) if cells_fit(row)))
                }
                _ => false,
            },
        })
    }

    /// Makes all rows of the table equally long, with empty cells at the end where HTML has none, and cuts the spans at the edges of the table and of its row groups.
    fn make_table_regular(&mut self, id: StructNodeId) {
        let elements = |tree: &Self, id| -> Vec<StructNodeId> {
            let kids = tree.effective_kids(id).into_iter();
            kids.filter_map(|kid| match kid { Kid::Node(child) => Some(child), Kid::Content(_) => None }).collect()
        };
        // the rows of each group; rows without a group are one
        let mut groups: Vec<Vec<StructNodeId>> = vec![vec![]];
        for child in elements(self, id) {
            match self.role(child) {
                "TR" => groups.last_mut().unwrap().push(child),
                "Caption" => {}
                _ => groups.extend([elements(self, child), vec![]]),
            }
        }

        // the cells with their columns, as HTML places them
        let mut placed: Vec<(StructNodeId, usize)> = vec![];
        let mut filled: Vec<(StructNodeId, Vec<bool>)> = vec![];
        for rows in &groups {
            // for every column, the number of rows that a cell above still covers
            let mut covered: Vec<usize> = vec![];
            for (index, &row) in rows.iter().enumerate() {
                let mut column = 0;
                let mut here = vec![];
                let mut columns_filled: Vec<bool> = covered.iter().map(|&rows| rows > 0).collect();
                for cell in elements(self, row) {
                    while covered.get(column).is_some_and(|&rows| rows > 0) {
                        column += 1;
                    }
                    let (columns, rows_down) = self.0[cell as usize].spans;
                    // (up to the end of the group, and not over a cell that comes from above)
                    let rows_down = rows_down.min(rows.len() - index);
                    let free = (column..column + columns).take_while(|&at| covered.get(at).is_none_or(|&rows| rows == 0)).count();
                    self.0[cell as usize].spans = (free, rows_down);
                    placed.push((cell, column));
                    here.push((column, free, rows_down));
                    column += free;
                }
                for rows in &mut covered {
                    *rows = rows.saturating_sub(1);
                }
                for (column, columns, rows_down) in here {
                    if covered.len() < column + columns {
                        covered.resize(column + columns, 0);
                    }
                    covered[column..column + columns].fill(rows_down - 1);
                    columns_filled.resize(covered.len(), false);
                    columns_filled[column..column + columns].fill(true);
                }
                filled.push((row, columns_filled));
            }
        }

        // columns that no cell begins in are only there because of a span that is too long
        let width = placed.iter().map(|&(_, column)| column + 1).max().unwrap_or(0);
        for (cell, column) in placed {
            let spans = &mut self.0[cell as usize].spans;
            spans.0 = spans.0.min(width - column);
        }
        for (row, columns) in filled {
            for _ in (0..width).filter(|&column| !columns.get(column).copied().unwrap_or(false)) {
                let cell = self.add("TD", vec![]);
                self.0[cell as usize].parent = Some(row);
                self.0[row as usize].kids.push(Kid::Node(cell));
            }
        }
    }
}
