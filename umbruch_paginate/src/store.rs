//! Storage that the crate fills but does not allocate: the layout service makes it, with the room
//! that it is asked for (see [`Jagged::reserve`]), and the crate only ever writes into that room.

/// Lists of `T`, one after the other in one buffer: a list is a range of it. This is what the
/// crate has instead of a `Vec` of `Vec`s.
#[derive(Debug, Clone)]
pub struct Jagged<T> {
    items: Vec<T>,
    /// The end of every list in `items`; a list starts where the one before it ends.
    ends: Vec<u32>,
}

impl<T> Default for Jagged<T> {
    fn default() -> Self {
        Jagged { items: Vec::new(), ends: Vec::new() }
    }
}

impl<T> Jagged<T> {
    /// Removes the lists, and keeps the room.
    pub fn clear(&mut self) {
        self.items.clear();
        self.ends.clear();
    }

    /// Makes room for `lists` lists of `items` items in all, if there is less. This allocates: it
    /// is for the service, not for the crate.
    pub fn reserve(&mut self, lists: usize, items: usize) {
        self.ends.reserve(lists.saturating_sub(self.ends.len()));
        self.items.reserve(items.saturating_sub(self.items.len()));
    }

    /// Whether the room holds `lists` lists of `items` items in all.
    pub fn holds(&self, lists: usize, items: usize) -> bool {
        self.ends.capacity() >= lists && self.items.capacity() >= items
    }

    /// The number of lists.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// The list `index`.
    pub fn get(&self, index: usize) -> &[T] {
        let start = if index == 0 { 0 } else { self.ends[index - 1] as usize };
        &self.items[start..self.ends[index] as usize]
    }

    pub fn iter(&self) -> impl Iterator<Item = &[T]> + '_ {
        (0..self.len()).map(|index| self.get(index))
    }

    /// The items that were pushed since the last list was ended: the list that is being made.
    pub(crate) fn open_list(&mut self) -> &mut [T] {
        let start = self.ends.last().map_or(0, |&end| end as usize);
        &mut self.items[start..]
    }

    /// Adds an item to the list that is being made. The room must have been checked
    /// ([`holds`](Self::holds)): the crate does not allocate.
    pub(crate) fn push(&mut self, item: T) {
        assert!(self.items.len() < self.items.capacity(), "no room was reserved for the item");
        self.items.push(item);
    }

    /// Ends the list that is being made.
    pub(crate) fn end_list(&mut self) {
        assert!(self.ends.len() < self.ends.capacity(), "no room was reserved for the list");
        self.ends.push(self.items.len() as u32);
    }
}

/// Makes `buffer` `len` long, filled with `value`, in the room that it has. `None` if the room is
/// too small; the buffer is then empty.
pub(crate) fn fill<T: Clone>(buffer: &mut Vec<T>, len: usize, value: T) -> Option<()> {
    buffer.clear();
    if buffer.capacity() < len {
        return None;
    }
    buffer.resize(len, value);
    Some(())
}

/// Makes room for `len` items in `buffer`, if it has less. This allocates: it is for the service.
pub(crate) fn reserve<T>(buffer: &mut Vec<T>, len: usize) {
    buffer.clear();
    buffer.reserve_exact(len);
}
