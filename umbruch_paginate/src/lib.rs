//! Pagination: the choice of page breaks.
//!
//! The crate does not know the ECS, fonts or Taffy. The content that is split across pages is
//! given as a flat flow of [`Item`]s. The [`Kernel`] knows the rules of fragmentation (which breaks
//! are legal, what is discarded at the edge of a page, how orphans and widows are counted) and
//! enumerates the pages that can start at a [`BreakToken`]. A [`Solver`] chooses among these
//! pages with the help of an [`Objective`]. A [`LayoutService`] answers the kernel's questions
//! about sizes. See `docs/pagination.md` for the design.
//!
//! [`paragraph`] holds the line breaker.

mod beside;
mod columns;
mod flow;
mod graph;
mod kernel;
mod lanes;
mod notes;
pub mod paragraph;
mod service;
mod solver;
mod store;
mod token;

pub use flow::{BoxRef, BreakKind, BreakLevel, FloatSide, FootnoteArea, Item, ItemId, NodeRef, PageKind, PageSpec, PageTable, ParId, Problem, Repeat, Variants};
pub use beside::{Beside, PlacedBox, PlacedFloat, Scope};
pub use columns::{plan_columns, ColumnFill, ColumnRoom, Columns, Content, FragmentPlan, Numbering};
pub use kernel::{Choice, ChoiceId, FloatList, Invalid, Kernel, PageFill, PageFragment, PageStart, Solution, WalkStats, Workspace};
pub use service::{ContainerFloat, FootnoteCall, FootnoteCost, FootnoteFragment, FootnotePart, FootnotePolicy, Fragment, GalleyFlow, GalleyService, LayoutService, Room};
pub use lanes::{fill_row, CutLists, LaneCut, Places, RowFill};
pub use graph::{shortest_path, shortest_path_in, Graph, Path, PathSearch, PageEdge, PageGraph, PageKey, PageRank, SearchOf};
pub use solver::{balance, balance_into, fill_in_turn, ColumnCost, CssCost, CssObjective, ExactSolver, FullestFirst, Objective, Solver, TallestColumn};
pub use service::{HyphenLimit, NoteLists, ParLine, PendingNote};
pub use token::{BreakToken, ContainerCut, Cut, CutList, NoteList, Position};
pub use store::Jagged;

#[cfg(test)]
mod tests;
