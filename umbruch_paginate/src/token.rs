use rustc_hash::FxHashMap as HashMap;
use std::num::NonZeroU32;

/// Where a page starts, as a handle that is cheap to copy, compare and store.
///
/// A token is opaque. Only the kernel creates tokens. Two tokens are equal if and only if they
/// stand for the same [`Position`]. Tokens have no order; the order of the places in the flow is
/// the order of their positions ([`Position::order`]).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct BreakToken(pub(crate) u32);

/// A cut of a paragraph: where the next page continues it, as the index of a place where the
/// paragraph can be broken. What a cut means is up to the layout service; the kernel only
/// stores it and compares cuts of one paragraph. The cuts of a paragraph are in the order of the
/// paragraph.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Cut(pub u32);

/// The number of a list of cuts: how far the contents of a row have come that are beside each other
/// ([`CutLists`](crate::CutLists)).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CutList(pub(crate) NonZeroU32);

/// The number of a list of footnotes that wait at a cut ([`NoteLists`](crate::NoteLists)).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NoteList(pub(crate) NonZeroU32);

/// A cut of a container: where the next fragment of it continues, in the content of the container.
/// It is the place inside the content where the fragment starts: in front of an item (`cut` is
/// `None`) or inside an item, in front of the part of it that starts at the cut. What the items
/// and the cuts inside them are is up to the layout service. Cuts are in the order of the content.
///
/// The content of a container can have containers in it, which are split as well, and so on. The
/// items of all of these flows are numbered through, in the order of the document: the items in a
/// container come behind the container and in front of the item that follows it (see
/// [`Numbering`](crate::Numbering)). The innermost item that a cut is at says which containers
/// the cut is in, so a cut is two numbers however deep it is.
///
/// The contents of a row are beside each other, and each has a cut of its own. A row counts as one item, and
/// a cut in it has the number of the list of these cuts (`lanes`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContainerCut {
    pub item: u32,
    pub cut: Option<Cut>,
    /// The item of the first float in the content that is called for in front of the cut and
    /// waits for a column to be placed in, if there is one. The floats that wait are the floats of
    /// the content from this item to the cut: floats keep their order, so the ones that were
    /// placed are the first ones. It makes a fragment that ends with floats that wait another
    /// place than one that ends where none does. The number says which container the floats are the ones of:
    /// the container itself, or one in it that the cut is in. There is one number, so of the containers
    /// that are split together only one may have floats for its columns.
    pub waiting: Option<u32>,
    /// The cuts of the contents of the row that the cut is in, if the innermost container that it is in is
    /// a row. `cut` is then a number that grows with every one of these cuts, for the order of the cuts of the row
    /// ([`Places`](crate::Places)). Two lists can have the same number.
    pub lanes: Option<CutList>,
    /// The footnotes that are called for in front of the cut and wait for a column, or go on in one, if there are any:
    /// the ones of the container and of the containers in it that the cut is in, in one list. The layout service knows
    /// which container a note is for ([`LayoutService::take_notes`](crate::LayoutService::take_notes)).
    pub notes: Option<NoteList>,
}

impl ContainerCut {
    /// In front of an item of the content.
    pub fn at_item(item: usize) -> Self {
        ContainerCut { item: item as u32, cut: None, waiting: None, lanes: None, notes: None }
    }

    /// Inside of a container that has no items, but can be cut at offsets from its start (a row of a
    /// table): it counts as one item.
    pub fn at_offset(offset: u32) -> Self {
        ContainerCut { item: 0, cut: Some(Cut(offset)), waiting: None, lanes: None, notes: None }
    }

    /// The offset of a cut that was made with [`at_offset`](Self::at_offset).
    pub fn offset(self) -> u32 {
        self.cut.map_or(0, |cut| cut.0)
    }

    /// The same place, with the floats that wait from the item `waiting` on.
    pub fn with_waiting(self, waiting: Option<u32>) -> Self {
        ContainerCut { waiting, ..self }
    }

    /// The same place, with these footnotes that wait.
    pub fn with_notes(self, notes: Option<NoteList>) -> Self {
        ContainerCut { notes, ..self }
    }

    fn order(self) -> u64 {
        (u64::from(self.item) << 32) | self.cut.map_or(0, |cut| u64::from(cut.0) + 1)
    }
}

/// A position in the flow, which a [`BreakToken`] stands for. Equal positions have equal tokens.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Position {
    /// In front of an item of the flow. The position behind the last item is the end of the
    /// document.
    Item(usize),
    /// Inside a paragraph of the flow, in front of the part of it that starts at the cut.
    InParagraph { item: usize, cut: Cut },
    /// Inside a container that is split, in front of the fragment of it that starts at the cut.
    InContainer { item: usize, cut: ContainerCut },
}

impl Position {
    /// The place of the position in the flow: positions that come first in the document compare
    /// less. The start of a paragraph or of a container item is in front of the cuts inside it.
    pub fn order(self) -> (usize, u64) {
        match self {
            Position::Item(item) => (item, 0),
            Position::InParagraph { item, cut } => (item, u64::from(cut.0) + 1),
            Position::InContainer { item, cut } => (item, cut.order() + 1),
        }
    }

    /// The item the position is in front of or inside of.
    pub fn item(self) -> usize {
        match self {
            Position::Item(item) | Position::InParagraph { item, .. } | Position::InContainer { item, .. } => item,
        }
    }
}

/// Hash-consing of positions.
#[derive(Debug, Default)]
pub(crate) struct Interner {
    positions: Vec<Position>,
    tokens: HashMap<Position, BreakToken>,
}

impl Interner {
    pub(crate) fn intern(&mut self, position: Position) -> BreakToken {
        if let Some(&token) = self.tokens.get(&position) {
            return token;
        }
        let token = BreakToken(self.positions.len() as u32);
        self.positions.push(position);
        self.tokens.insert(position, token);
        token
    }

    /// Forgets the positions, and keeps the room.
    pub(crate) fn clear(&mut self) {
        self.positions.clear();
        self.tokens.clear();
    }

    pub(crate) fn position(&self, token: BreakToken) -> Position {
        self.positions[token.0 as usize]
    }

    pub(crate) fn token(&self, position: Position) -> Option<BreakToken> {
        self.tokens.get(&position).copied()
    }

    pub(crate) fn len(&self) -> usize {
        self.positions.len()
    }
}
