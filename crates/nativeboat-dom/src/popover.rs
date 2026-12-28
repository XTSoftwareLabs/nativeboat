//! The popovers showing: the top layer, which renders over the page.

use crate::prelude::*;

use crate::{Dom, NodeId};

/// The state a `popover` attribute value gives an element: `auto` for an
/// empty value or `auto`, `hint`, and `manual` for any other value.
pub fn popover_state(value: Option<&str>) -> Option<&'static str> {
    let value = value?;
    Some(if value.is_empty() || value.eq_ignore_ascii_case("auto") {
        "auto"
    } else if value.eq_ignore_ascii_case("hint") {
        "hint"
    } else {
        "manual"
    })
}

impl Dom {
    /// The popovers showing, in the order they opened: the top layer, which
    /// paints over the page in that order.
    pub fn popovers(&self) -> &[NodeId] {
        &self.popovers
    }

    /// Whether a popover is showing.
    pub fn popover_showing(&self, node: NodeId) -> bool {
        self.popovers.contains(&node)
    }

    /// Shows a popover, which enters the top layer last, or hides it.
    pub fn set_popover_showing(&mut self, node: NodeId, showing: bool) {
        let was = self.popover_showing(node);
        if !was && !showing {
            return;
        }
        self.popovers.retain(|popover| *popover != node);
        if showing {
            self.popovers.push(node);
        }
        self.touch();
    }

    /// A popover leaves the top layer when its attribute goes or changes
    /// its state.
    pub(crate) fn popover_attribute_changed(
        &mut self,
        node: NodeId,
        name: &str,
        old: Option<&str>,
        new: Option<&str>,
    ) {
        if name == "popover" && popover_state(old) != popover_state(new) {
            self.popovers.retain(|popover| *popover != node);
        }
    }

    /// The popovers in a removed subtree leave the top layer.
    pub(crate) fn popovers_removed(&mut self, root: NodeId) {
        if self.popovers.is_empty() {
            return;
        }
        let popovers = core::mem::take(&mut self.popovers);
        self.popovers = popovers
            .into_iter()
            .filter(|popover| !self.shadow_including_contains(root, *popover))
            .collect();
    }
}

#[cfg(test)]
mod tests;
