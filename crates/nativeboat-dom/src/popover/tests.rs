use super::*;
use crate::tests::page;
use nativeboat_css::selector::state;

fn popover(dom: &mut Dom, parent: NodeId, value: &str) -> NodeId {
    let node = dom.create_element("div").unwrap();
    dom.set_attribute(node, "popover", value).unwrap();
    dom.append_child(parent, node).unwrap();
    node
}

#[test]
fn attribute_values_have_their_states() {
    assert_eq!(popover_state(None), None);
    assert_eq!(popover_state(Some("")), Some("auto"));
    assert_eq!(popover_state(Some("AUTO")), Some("auto"));
    assert_eq!(popover_state(Some("Hint")), Some("hint"));
    assert_eq!(popover_state(Some("manual")), Some("manual"));
    assert_eq!(popover_state(Some("other")), Some("manual"));
}

#[test]
fn showing_popovers_are_the_top_layer_in_the_order_they_opened() {
    let (mut dom, body) = page();
    let a = popover(&mut dom, body, "manual");
    let b = popover(&mut dom, body, "");
    dom.set_popover_showing(a, false);
    assert!(dom.popovers().is_empty());
    dom.set_popover_showing(a, true);
    dom.set_popover_showing(b, true);
    assert_eq!(dom.popovers(), [a, b]);
    assert!(dom.element_state(a) & state::POPOVER_OPEN != 0);
    // Showing again moves it to the top.
    dom.set_popover_showing(a, true);
    assert_eq!(dom.popovers(), [b, a]);
    dom.set_popover_showing(b, false);
    assert_eq!(dom.popovers(), [a]);
    assert!(dom.element_state(b) & state::POPOVER_OPEN == 0);
    assert!(dom.popover_showing(a) && !dom.popover_showing(b));
}

#[test]
fn popovers_leave_the_top_layer_with_their_attribute_or_their_document() {
    let (mut dom, body) = page();
    let a = popover(&mut dom, body, "manual");
    let b = popover(&mut dom, body, "auto");
    let holder = dom.create_element("section").unwrap();
    dom.append_child(body, holder).unwrap();
    let c = popover(&mut dom, holder, "");
    let other = popover(&mut dom, body, "auto");
    for node in [a, b, c, other] {
        dom.set_popover_showing(node, true);
    }
    // A value in the same state keeps it showing; another state hides it.
    dom.set_attribute(a, "popover", "something").unwrap();
    dom.set_attribute(b, "popover", "").unwrap();
    assert_eq!(dom.popovers(), [a, b, c, other]);
    dom.set_attribute(b, "popover", "hint").unwrap();
    dom.remove_attribute(a, "popover");
    dom.remove_attribute(a, "title");
    assert_eq!(dom.popovers(), [c, other]);
    dom.remove(holder);
    assert_eq!(dom.popovers(), [other]);
    dom.remove(holder);
    dom.remove(other);
    assert!(dom.popovers().is_empty());
    let text = dom.create_text("x");
    dom.append_child(body, text).unwrap();
    dom.remove(text);
}
