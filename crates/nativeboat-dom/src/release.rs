//! Emptying unreachable nodes. The arena keeps every node it made, as ids
//! are never reused; the nodes of a tree no script can reach again give up
//! their names, attributes, text and listeners and keep an empty slot.

use crate::prelude::*;
use crate::{Dom, NodeId, NodeKind};

impl Dom {
    /// Empties the nodes of the trees outside the shown documents of which
    /// no node is `wrapped`, as a script holds the nodes it was given, and
    /// that nothing else names: live ranges, mutation observers, edit
    /// journals, the focused, hovered and pressed elements, or an inline
    /// event handler that loads or errors may still run on. Returns how
    /// many nodes it emptied.
    ///
    /// Run it only while no script runs: one may hold the id of a node it
    /// has not wrapped yet.
    pub fn release_unreachable(&mut self, wrapped: impl Fn(NodeId) -> bool) -> usize {
        // Journals name the nodes their edits removed, for undo to put back.
        if alloc::rc::Rc::strong_count(&self.journals) > 1 {
            return 0;
        }
        let roots = self.composed_roots();
        let mut held = vec![false; self.nodes.len()];
        for root in [Dom::DOCUMENT].iter().chain(&self.shown) {
            held[root.0 as usize] = true;
        }
        for (node, data) in self.nodes.iter().enumerate() {
            let root = roots[node] as usize;
            if held[root] || data.released {
                continue;
            }
            let keeps = match &data.kind {
                NodeKind::Element(element) => element
                    .attributes
                    .iter()
                    .any(|(name, _)| name.len() > 2 && name.starts_with("on")),
                NodeKind::Document | NodeKind::Window | NodeKind::EventTarget => true,
                _ => false,
            };
            if keeps || !data.listeners.is_empty() || wrapped(NodeId(node as u32)) {
                held[root] = true;
            }
        }
        for node in self.named_nodes() {
            if let Some(root) = roots.get(node.0 as usize) {
                held[*root as usize] = true;
            }
        }
        let mut released = 0;
        for (node, data) in self.nodes.iter_mut().enumerate() {
            if held[roots[node] as usize] || data.released {
                continue;
            }
            data.kind = NodeKind::Comment(String::new());
            data.listeners = Vec::new();
            data.parent = None;
            data.first_child = None;
            data.last_child = None;
            data.previous_sibling = None;
            data.next_sibling = None;
            data.child_count = 0;
            data.element_child_count = 0;
            data.released = true;
            released += 1;
        }
        if released > 0 {
            let nodes = &self.nodes;
            let gone = |node: &NodeId| nodes[node.0 as usize].released;
            self.ids.retain(|_, elements| {
                elements.retain(|element| !gone(element));
                !elements.is_empty()
            });
            self.shadow_roots.retain(|host, _| !gone(host));
            self.shadow_data.retain(|root, _| !gone(root));
        }
        released
    }

    /// The shadow-including root of every node, by index.
    fn composed_roots(&self) -> Vec<u32> {
        const UNKNOWN: u32 = u32::MAX;
        let mut roots = vec![UNKNOWN; self.nodes.len()];
        let mut path = Vec::new();
        for start in 0..self.nodes.len() {
            let mut current = NodeId(start as u32);
            let root = loop {
                let known = roots[current.0 as usize];
                if known != UNKNOWN {
                    break known;
                }
                path.push(current.0);
                match self.parent_or_host(current) {
                    Some(next) => current = next,
                    None => break current.0,
                }
            };
            for node in path.drain(..) {
                roots[node as usize] = root;
            }
        }
        roots
    }

    /// The nodes the tree's state names besides its structure.
    fn named_nodes(&self) -> Vec<NodeId> {
        let mut named: Vec<NodeId> = [self.focused, self.hovered, self.active]
            .into_iter()
            .chain(
                [self.scrollbar_parts.0, self.scrollbar_parts.1]
                    .map(|part| part.map(|(node, _)| node)),
            )
            .flatten()
            .collect();
        for state in self.documents.values() {
            named.extend(
                [state.focused, state.hovered, state.active]
                    .into_iter()
                    .chain(
                        [state.scrollbar_parts.0, state.scrollbar_parts.1]
                            .map(|part| part.map(|(node, _)| node)),
                    )
                    .flatten(),
            );
        }
        named.extend(self.details_toggles.iter().map(|(node, _, _)| *node));
        named.extend(self.scrolled.iter().copied());
        named.extend(self.named_open_details.iter().copied());
        named.extend(self.canvases.keys().copied());
        named.extend(self.custom_validity.keys().copied());
        named.extend(self.custom_defined.iter().copied());
        named.extend(self.watched_hosts.iter().map(|(host, _)| *host));
        named.extend(self.ranges.nodes());
        for observer in &self.observers {
            named.extend(observer.nodes());
        }
        named
    }
}
