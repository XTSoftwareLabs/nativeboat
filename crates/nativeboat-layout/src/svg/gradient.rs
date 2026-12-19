//! Paint servers: a `fill` of `url(#id)` naming a `<linearGradient>` or a
//! `<radialGradient>`, with the color after the reference as its fallback.
//!
//! A linear gradient fills its shape as a box gradient over the shape's
//! bounds, clipped to the shape: the gradient vector, its units and its
//! `gradientTransform` become the box gradient's angle and stops, exactly
//! where the shape's transform keeps axes aligned. Spread methods pad, and
//! radial gradients fill with their last stop.

use super::{Matrix, Numbers, multiply, transform_list};
use crate::prelude::*;
use nativeboat_css::color::{SpecifiedColor, parse_color};
use nativeboat_css::tokenizer::Token;
use nativeboat_css::values::{ComponentValue, parse_component_values};
use nativeboat_css::{Color, SystemColors};
use nativeboat_dom::{Dom, NodeId};
use nativeboat_ir::Rect;

#[cfg(test)]
mod tests;

/// How many `href` links a gradient follows for its stops and attributes,
/// which also stops reference cycles.
const MAX_LINKS: usize = 8;

/// What a `url()` paint names.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Server {
    /// The gradient, when the reference names one.
    pub gradient: Option<NodeId>,
    /// The color after the reference, used when it names nothing.
    pub fallback: Option<Color>,
}

/// A gradient as a box gradient: a CSS angle and stops between 0 and 1.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct BoxGradient {
    pub angle: f32,
    pub stops: Vec<(Color, f32)>,
}

/// A property as an element declares it: in its `style` attribute, else as
/// a presentation attribute.
fn declared(dom: &Dom, node: NodeId, name: &str) -> Option<String> {
    let inline = dom.get_attribute(node, "style").and_then(|style| {
        style.split(';').find_map(|declaration| {
            let (key, value) = declaration.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| {
                let value = value.trim();
                value
                    .strip_suffix("!important")
                    .unwrap_or(value)
                    .trim()
                    .to_owned()
            })
        })
    });
    inline.or_else(|| {
        dom.get_attribute(node, name)
            .map(|value| value.trim().to_owned())
    })
}

/// A color written as CSS text; `currentcolor` is `current`.
fn color_text(text: &str, current: Color) -> Option<Color> {
    let values = parse_component_values(text);
    let value = values
        .iter()
        .find(|value| !matches!(value, ComponentValue::Token(Token::Whitespace)))?;
    match parse_color(value, &SystemColors::default())? {
        SpecifiedColor::Color(color) => Some(color),
        SpecifiedColor::CurrentColor => Some(current),
    }
}

/// The element whose `fill` the element uses, as `fill` inherits, and the
/// paint server it names, when that `fill` is a `url()`.
pub(super) fn fill_server(dom: &Dom, node: NodeId, current: Color) -> Option<(NodeId, Server)> {
    let mut element = Some(node);
    while let Some(node) = element {
        if let Some(value) = declared(dom, node, "fill")
            && !value.eq_ignore_ascii_case("inherit")
        {
            return reference(dom, &value, current).map(|server| (node, server));
        }
        element = dom.parent_element(node);
    }
    None
}

/// The gradient and fallback a `url(#id) fallback` paint names.
fn reference(dom: &Dom, value: &str, current: Color) -> Option<Server> {
    let rest = value
        .get(..4)
        .filter(|start| start.eq_ignore_ascii_case("url("))
        .map(|_| &value[4..])?;
    let (inner, after) = rest.split_once(')')?;
    let id = inner
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .strip_prefix('#')?;
    let gradient = dom.get_element_by_id(dom.document(), id).filter(|node| {
        matches!(
            dom.local_name(*node),
            Some("linearGradient" | "radialGradient")
        )
    });
    Some(Server {
        gradient,
        fallback: color_text(after.trim(), current),
    })
}

/// The gradient a gradient's `href` names.
fn linked(dom: &Dom, node: NodeId) -> Option<NodeId> {
    dom.get_attribute(node, "href")
        .or_else(|| dom.get_attribute(node, "xlink:href"))
        .and_then(|href| href.trim().strip_prefix('#'))
        .and_then(|id| dom.get_element_by_id(dom.document(), id))
        .filter(|node| {
            matches!(
                dom.local_name(*node),
                Some("linearGradient" | "radialGradient")
            )
        })
}

/// The gradients a gradient takes its attributes and stops from: itself,
/// then those its `href` links to.
fn chain(dom: &Dom, gradient: NodeId) -> Vec<NodeId> {
    let mut chain = vec![gradient];
    while chain.len() <= MAX_LINKS {
        match linked(dom, *chain.last().unwrap()) {
            Some(next) if !chain.contains(&next) => chain.push(next),
            _ => break,
        }
    }
    chain
}

/// An attribute of the first gradient of the chain that has it; `same`
/// limits it to gradients of the first one's kind, as geometry is.
fn attribute<'a>(dom: &'a Dom, chain: &[NodeId], name: &str, same: bool) -> Option<&'a str> {
    let kind = dom.local_name(chain[0]);
    chain
        .iter()
        .filter(|node| !same || dom.local_name(**node) == kind)
        .find_map(|node| dom.get_attribute(*node, name))
}

/// A number or a percentage, as a fraction of `whole` for percentages.
fn coordinate(text: Option<&str>, whole: f32, default: f32) -> f32 {
    let Some(text) = text.map(str::trim) else {
        return default;
    };
    match text.strip_suffix('%') {
        Some(percent) => Numbers::all(percent)
            .first()
            .map_or(default, |value| value / 100.0 * whole),
        None => Numbers::all(text).first().copied().unwrap_or(default),
    }
}

/// The stops of the first gradient of the chain that has any, with their
/// offsets clamped and in order, and their opacity applied.
pub(super) fn stops(dom: &Dom, gradient: NodeId, current: Color) -> Vec<(Color, f32)> {
    let chain = chain(dom, gradient);
    let Some(owner) = chain.iter().copied().find(|node| {
        dom.child_elements(*node)
            .into_iter()
            .any(|child| dom.local_name(child) == Some("stop"))
    }) else {
        return Vec::new();
    };
    let mut last = 0.0_f32;
    let mut stops = Vec::new();
    for stop in dom.child_elements(owner) {
        if dom.local_name(stop) != Some("stop") {
            continue;
        }
        let offset = coordinate(dom.get_attribute(stop, "offset"), 1.0, 0.0).clamp(0.0, 1.0);
        last = last.max(offset);
        let mut color = declared(dom, stop, "stop-color")
            .and_then(|text| color_text(&text, current))
            .unwrap_or(Color::rgb(0, 0, 0));
        let opacity = declared(dom, stop, "stop-opacity")
            .map_or(1.0, |text| coordinate(Some(&text), 1.0, 1.0));
        color.a *= opacity.clamp(0.0, 1.0);
        stops.push((color, last));
    }
    stops
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let channel =
        |a: u8, b: u8| crate::math::round(f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8;
    Color {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: a.a + (b.a - a.a) * t,
    }
}

/// The color of stops in order at `at`, padded past the ends.
pub(super) fn color_at(stops: &[(Color, f32)], at: f32) -> Color {
    let Some(&(first, start)) = stops.first() else {
        return Color::TRANSPARENT;
    };
    if at <= start {
        return first;
    }
    for pair in stops.windows(2) {
        let ((a, from), (b, to)) = (pair[0], pair[1]);
        // Earlier pairs took offsets up to `from`, so `to` is past it.
        if at <= to {
            return mix(a, b, (at - from) / (to - from));
        }
    }
    stops[stops.len() - 1].0
}

/// Stops at positions in order cut to `0..=1`, with the colors at the
/// ends where stops lie beyond them.
fn fit(stops: &[(Color, f32)]) -> Vec<(Color, f32)> {
    let mut fitted = vec![(color_at(stops, 0.0), 0.0)];
    fitted.extend(
        stops
            .iter()
            .filter(|(_, at)| *at > 0.0 && *at < 1.0)
            .copied(),
    );
    fitted.push((color_at(stops, 1.0), 1.0));
    fitted
}

/// A linear gradient's box gradient over `bounds`, the bounds of a shape
/// whose user space `transform` maps into the same space as `bounds`, its
/// bounding box `bbox` in user space and `viewport` the size percentages of
/// `userSpaceOnUse` gradients refer to. `None` when nothing is painted.
pub(super) fn linear(
    dom: &Dom,
    gradient: NodeId,
    stops: &[(Color, f32)],
    (bbox, bounds): (Rect, Rect),
    transform: Matrix,
    viewport: (f32, f32),
) -> Option<BoxGradient> {
    let chain = chain(dom, gradient);
    let user = attribute(dom, &chain, "gradientUnits", false) == Some("userSpaceOnUse");
    if !user && (bbox.width <= 0.0 || bbox.height <= 0.0) {
        return None;
    }
    let (width, height) = if user { viewport } else { (1.0, 1.0) };
    let point = |name: &str, whole: f32, default: f32| {
        coordinate(attribute(dom, &chain, name, true), whole, default)
    };
    let start = (point("x1", width, 0.0), point("y1", height, 0.0));
    let end = (point("x2", width, width), point("y2", height, 0.0));
    let units = if user {
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
    } else {
        [bbox.width, 0.0, 0.0, bbox.height, bbox.x, bbox.y]
    };
    let own = transform_list(attribute(dom, &chain, "gradientTransform", false).unwrap_or(""));
    let [a, b, c, d, e, f] = multiply(transform, multiply(units, own));
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let length = dx * dx + dy * dy;
    let determinant = a * d - b * c;
    // A vector without length paints its last stop, as a degenerate map
    // paints nothing.
    if length <= 0.0 || determinant.abs() <= f32::EPSILON {
        let last = stops.last()?.0;
        return Some(BoxGradient {
            angle: 180.0,
            stops: vec![(last, 0.0), (last, 1.0)],
        });
    }
    // The offset along the vector grows along `grad` in the shape's space:
    // the inverse transpose of the map times the vector.
    let grad = (
        (d * dx - b * dy) / determinant / length,
        (-c * dx + a * dy) / determinant / length,
    );
    let size = crate::math::sqrt(grad.0 * grad.0 + grad.1 * grad.1);
    let unit = (grad.0 / size, grad.1 / size);
    let angle = crate::math::atan2(unit.0, -unit.1);
    // The box gradient's line runs through the center, long enough to reach
    // the corners: `unit` is its direction, `(sin, -cos)` of its angle.
    let line = (bounds.width * unit.0).abs() + (bounds.height * unit.1).abs();
    if line <= 0.0 {
        return None;
    }
    let origin = (a * start.0 + c * start.1 + e, b * start.0 + d * start.1 + f);
    let center = (
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height / 2.0,
    );
    let middle = grad.0 * (center.0 - origin.0) + grad.1 * (center.1 - origin.1);
    let placed: Vec<_> = stops
        .iter()
        .map(|(color, offset)| (*color, 0.5 + (offset - middle) / (line * size)))
        .collect();
    let degrees = angle.to_degrees();
    Some(BoxGradient {
        angle: if degrees < 0.0 {
            degrees + 360.0
        } else {
            degrees
        },
        stops: fit(&placed),
    })
}
