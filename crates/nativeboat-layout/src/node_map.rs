//! Maps keyed by node, for what styling keeps of every element: a restyle
//! looks up and inserts each element's entries in several of them, which an
//! ordered map serves with a search through its nodes each time. These are
//! open-addressing tables with linear probing over a power-of-two slot
//! array, hashed by a multiplication (node ids are small and dense), and
//! removal by backward shifting instead of tombstones. They iterate in no
//! particular order.

use crate::prelude::*;
use nativeboat_dom::NodeId;

/// The key of an empty slot: no document has this many nodes.
const EMPTY: NodeId = NodeId(u32::MAX);

/// A map from nodes to values.
#[derive(Clone)]
pub(crate) struct NodeMap<V> {
    keys: Vec<NodeId>,
    values: Vec<Option<V>>,
    len: usize,
    /// `64 - log2(keys.len())`, while there are slots.
    shift: u32,
}

impl<V> Default for NodeMap<V> {
    fn default() -> Self {
        NodeMap {
            keys: Vec::new(),
            values: Vec::new(),
            len: 0,
            shift: 64,
        }
    }
}

impl<V: core::fmt::Debug> core::fmt::Debug for NodeMap<V> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}

impl<V> NodeMap<V> {
    /// An empty map.
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// How many entries it holds.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    fn home(&self, node: NodeId) -> usize {
        (u64::from(node.0).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> self.shift) as usize
    }

    /// The slot holding `node`, if any.
    fn find(&self, node: NodeId) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        let mask = self.keys.len() - 1;
        let mut slot = self.home(node);
        loop {
            let key = self.keys[slot];
            if key == node {
                return Some(slot);
            }
            if key == EMPTY {
                return None;
            }
            slot = (slot + 1) & mask;
        }
    }

    /// The value of `node`.
    pub(crate) fn get(&self, node: &NodeId) -> Option<&V> {
        let slot = self.find(*node)?;
        self.values[slot].as_ref()
    }

    /// Whether it holds `node`.
    #[cfg(test)]
    pub(crate) fn contains_key(&self, node: &NodeId) -> bool {
        self.find(*node).is_some()
    }

    /// Sets the value of `node`, returning the one it replaced.
    pub(crate) fn insert(&mut self, node: NodeId, value: V) -> Option<V> {
        debug_assert!(node != EMPTY);
        // At most half full, probes stay short.
        if (self.len + 1) * 2 > self.keys.len() {
            self.grow();
        }
        let mask = self.keys.len() - 1;
        let mut slot = self.home(node);
        loop {
            let key = self.keys[slot];
            if key == node {
                return self.values[slot].replace(value);
            }
            if key == EMPTY {
                self.keys[slot] = node;
                self.values[slot] = Some(value);
                self.len += 1;
                return None;
            }
            slot = (slot + 1) & mask;
        }
    }

    /// Takes out the value of `node`.
    pub(crate) fn remove(&mut self, node: &NodeId) -> Option<V> {
        let mut hole = self.find(*node)?;
        let value = self.values[hole].take();
        self.keys[hole] = EMPTY;
        self.len -= 1;
        // Entries after the hole that probed past it move back into it.
        let mask = self.keys.len() - 1;
        let mut slot = (hole + 1) & mask;
        while self.keys[slot] != EMPTY {
            let home = self.home(self.keys[slot]);
            // Whether `home` lies cyclically in (hole, slot]: the entry
            // then probed from there and need not move.
            let stays = if hole <= slot {
                hole < home && home <= slot
            } else {
                hole < home || home <= slot
            };
            if !stays {
                self.keys[hole] = self.keys[slot];
                self.values[hole] = self.values[slot].take();
                self.keys[slot] = EMPTY;
                hole = slot;
            }
            slot = (slot + 1) & mask;
        }
        value
    }

    /// Removes every entry, keeping the slots.
    pub(crate) fn clear(&mut self) {
        if self.len == 0 {
            return;
        }
        self.keys.fill(EMPTY);
        for value in &mut self.values {
            *value = None;
        }
        self.len = 0;
    }

    /// The entries.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&NodeId, &V)> {
        self.keys
            .iter()
            .zip(&self.values)
            .filter_map(|(key, value)| Some((key, value.as_ref()?)))
    }

    fn grow(&mut self) {
        let slots = (self.keys.len() * 2).max(16);
        let keys = core::mem::replace(&mut self.keys, vec![EMPTY; slots]);
        let mut values = core::mem::take(&mut self.values);
        self.values.resize_with(slots, || None);
        self.shift = 64 - slots.trailing_zeros();
        self.len = 0;
        for (key, value) in keys.into_iter().zip(values.iter_mut()) {
            if let Some(value) = value.take() {
                self.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
impl<V> core::ops::Index<&NodeId> for NodeMap<V> {
    type Output = V;

    fn index(&self, node: &NodeId) -> &V {
        self.get(node).expect("the map holds the node")
    }
}

impl<'a, V> IntoIterator for &'a NodeMap<V> {
    type Item = (&'a NodeId, &'a V);
    type IntoIter = alloc::boxed::Box<dyn Iterator<Item = (&'a NodeId, &'a V)> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        alloc::boxed::Box::new(self.iter())
    }
}

#[cfg(test)]
mod tests;
