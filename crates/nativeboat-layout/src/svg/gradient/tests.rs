use super::*;

fn document(source: &str) -> Dom {
    Dom::from_document(&nativeboat_html::parse_document(source))
}

fn id(dom: &Dom, id: &str) -> NodeId {
    dom.get_element_by_id(dom.document(), id).unwrap()
}

const RED: Color = Color {
    r: 255,
    g: 0,
    b: 0,
    a: 1.0,
};
const BLUE: Color = Color {
    r: 0,
    g: 0,
    b: 255,
    a: 1.0,
};

#[test]
fn fills_name_servers_as_fill_inherits() {
    let dom = document(
        r##"<svg><linearGradient id=g></linearGradient><radialGradient id=r></radialGradient><rect id=other />
        <g id=outer fill="url(#g)"><g id=inner fill="inherit"><rect id=a /></g>
        <rect id=b style="color: blue; fill: url('#r') !important"/><rect id=c fill="red"/>
        <rect id=d fill="url(#missing) currentcolor"/><rect id=e fill="URL(&quot;#other&quot;) #00f"/>
        <rect id=f fill="url(#g"/><rect id=h fill="url(g)"/><rect id=i style="stroke: red"/></g><rect id=j /></svg>"##,
    );
    let server = |name: &str| fill_server(&dom, id(&dom, name), RED);
    let named = |name: &str| Server {
        gradient: Some(id(&dom, name)),
        fallback: None,
    };
    assert_eq!(server("a"), Some((id(&dom, "outer"), named("g"))));
    assert_eq!(server("b"), Some((id(&dom, "b"), named("r"))));
    assert_eq!(server("c"), None);
    // A missing reference, or one to another element, falls back.
    assert_eq!(
        server("d"),
        Some((
            id(&dom, "d"),
            Server {
                gradient: None,
                fallback: Some(RED),
            }
        ))
    );
    assert_eq!(
        server("e"),
        Some((
            id(&dom, "e"),
            Server {
                gradient: None,
                fallback: Some(BLUE),
            }
        ))
    );
    assert_eq!(server("f"), None);
    assert_eq!(server("h"), None);
    // A style without a fill leaves the attribute's or the parent's.
    assert_eq!(server("i"), Some((id(&dom, "outer"), named("g"))));
    assert_eq!(server("j"), None);
    assert_eq!(color_text("  ", RED), None);
    assert_eq!(color_text("nonsense", RED), None);
}

#[test]
fn stops_come_in_order_from_the_first_linked_gradient_with_any() {
    let dom = document(
        r##"<svg><linearGradient id=base><stop offset="20%" stop-color="red"/><desc/>
        <stop offset=".1" style="stop-color: blue; stop-opacity: .5"/><stop offset="2" stop-color="oops" stop-opacity="50%"/></linearGradient>
        <linearGradient id=link xlink:href="#base"/><radialGradient id=far href="#link"/>
        <linearGradient id=loop href="#loop"/><linearGradient id=none href="#nothing"/>
        <linearGradient id=current><stop stop-color="currentcolor"/></linearGradient></svg>"##,
    );
    let expected = vec![
        (RED, 0.2),
        (Color { a: 0.5, ..BLUE }, 0.2),
        (
            Color {
                r: 0,
                g: 0,
                b: 0,
                a: 0.5,
            },
            1.0,
        ),
    ];
    assert_eq!(stops(&dom, id(&dom, "base"), RED), expected);
    assert_eq!(stops(&dom, id(&dom, "far"), RED), expected);
    assert_eq!(chain(&dom, id(&dom, "far")).len(), 3);
    assert_eq!(chain(&dom, id(&dom, "loop")).len(), 1);
    assert!(stops(&dom, id(&dom, "none"), RED).is_empty());
    assert_eq!(stops(&dom, id(&dom, "current"), BLUE), [(BLUE, 0.0)]);
    // Geometry comes from gradients of the same kind only.
    let far = chain(&dom, id(&dom, "far"));
    assert_eq!(attribute(&dom, &far, "href", false), Some("#link"));
    assert_eq!(attribute(&dom, &far, "xlink:href", true), None);
}

#[test]
fn colors_between_stops_mix_and_pad() {
    let stops = [(RED, 0.25), (BLUE, 0.75), (Color::TRANSPARENT, 0.75)];
    assert_eq!(color_at(&[], 0.5), Color::TRANSPARENT);
    assert_eq!(color_at(&stops, 0.0), RED);
    assert_eq!(
        color_at(&stops, 0.5),
        Color {
            r: 128,
            g: 0,
            b: 128,
            a: 1.0
        }
    );
    assert_eq!(color_at(&stops, 0.75), BLUE);
    assert_eq!(color_at(&stops[1..], 0.75), BLUE);
    assert_eq!(color_at(&stops, 1.0), Color::TRANSPARENT);
    assert_eq!(
        fit(&[(RED, -1.0), (BLUE, 0.5), (RED, 2.0)]),
        [
            (color_at(&[(RED, -1.0), (BLUE, 0.5)], 0.0), 0.0),
            (BLUE, 0.5),
            (color_at(&[(BLUE, 0.5), (RED, 2.0)], 1.0), 1.0)
        ]
    );
}

#[test]
fn linear_gradients_become_box_gradients() {
    let dom = document(
        r##"<svg><linearGradient id=across /><linearGradient id=down x1="50%" x2="50%" y2="100%"/>
        <linearGradient id=half y2="0.5" x2="0"/><linearGradient id=turned gradientTransform="rotate(90 .5 .5)"/>
        <linearGradient id=back x1="1" x2="0"/><linearGradient id=user gradientUnits="userSpaceOnUse" x1="10" x2="50%"/>
        <linearGradient id=point x2="0"/><linearGradient id=flat gradientTransform="scale(0)"/></svg>"##,
    );
    let stops = [(RED, 0.0), (BLUE, 1.0)];
    let bbox = Rect::new(10.0, 0.0, 40.0, 20.0);
    let gradient = |name: &str, bbox: Rect, transform: Matrix| {
        let bounds = super::super::outline_bounds(&[nativeboat_ir::DisplayItem::Path {
            segments: vec![
                nativeboat_ir::PathSegment::Move(bbox.x, bbox.y),
                nativeboat_ir::PathSegment::Line(bbox.x + bbox.width, bbox.y + bbox.height),
            ],
            transform,
            fill: None,
            fill_rule: nativeboat_css::types::FillRule::NonZero,
            stroke: None,
        }])
        .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        linear(
            &dom,
            id(&dom, name),
            &stops,
            (bbox, bounds),
            transform,
            (100.0, 50.0),
        )
    };
    let identity = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let round = |found: Option<BoxGradient>| {
        found.map(|found| {
            (
                crate::math::round(found.angle),
                found
                    .stops
                    .iter()
                    .map(|(color, at)| (*color, crate::math::round(at * 100.0) / 100.0))
                    .collect::<Vec<_>>(),
            )
        })
    };
    let whole = vec![(RED, 0.0), (BLUE, 1.0)];
    assert_eq!(
        round(gradient("across", bbox, identity)),
        Some((90.0, whole.clone()))
    );
    assert_eq!(
        round(gradient("down", bbox, identity)),
        Some((180.0, whole.clone()))
    );
    // A vector over half the box reaches its last color halfway.
    assert_eq!(
        round(gradient("half", bbox, identity)),
        Some((180.0, vec![(RED, 0.0), (BLUE, 0.5), (BLUE, 1.0)]))
    );
    assert_eq!(
        round(gradient("turned", bbox, identity)),
        Some((180.0, whole.clone()))
    );
    assert_eq!(
        round(gradient("back", bbox, identity)),
        Some((270.0, whole.clone()))
    );
    // User space vectors: from 10 to half the viewport's 100 across a box
    // from 10 to 50.
    assert_eq!(
        round(gradient("user", bbox, identity)),
        Some((90.0, whole.clone()))
    );
    // The shape's own transform turns the gradient with it.
    assert_eq!(
        round(gradient("across", bbox, [0.0, 1.0, -1.0, 0.0, 0.0, 0.0])),
        Some((180.0, whole.clone()))
    );
    // No vector, or no map, paints the last stop.
    let last = Some((180.0, vec![(BLUE, 0.0), (BLUE, 1.0)]));
    assert_eq!(round(gradient("point", bbox, identity)), last);
    assert_eq!(round(gradient("flat", bbox, identity)), last);
    // Bounding box units need a box with area; user units a line to run.
    let empty = Rect::new(5.0, 5.0, 0.0, 0.0);
    assert_eq!(gradient("across", empty, identity), None);
    assert_eq!(gradient("user", empty, identity), None);
    assert_eq!(coordinate(Some("x%"), 1.0, 0.25), 0.25);
    assert_eq!(coordinate(Some("x"), 1.0, 0.25), 0.25);
}
