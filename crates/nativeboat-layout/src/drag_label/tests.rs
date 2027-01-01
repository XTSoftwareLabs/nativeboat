use super::*;
use crate::text::FontMetrics;

/// Half an em per character, ascent 0.75 em and descent 0.25 em.
struct Even;

impl TextMeasurer for Even {
    fn width(&self, text: &str, font: &Font) -> f32 {
        text.chars().count() as f32 * font.size / 2.0
    }
    fn metrics(&self, font: &Font) -> FontMetrics {
        FontMetrics {
            ascent: font.size * 0.75,
            descent: font.size * 0.25,
        }
    }
}

fn texts(tree: &NativeTree) -> Vec<(Rect, String, u16)> {
    tree.root
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text {
                rect, text, font, ..
            } => Some((*rect, text.clone(), font.weight)),
            _ => None,
        })
        .collect()
}

#[test]
fn links_show_their_text_over_their_url_on_a_gray_rounded_box() {
    let url = "https://example.com/";
    let (tree, size) = link_label(url, "  Docs ", &Even);
    // The URL, 100 wide, sets the width; 11 + 4 + 10 the height.
    assert_eq!(size, (108.0, 25.0));
    assert_eq!(
        tree.root.items[0],
        DisplayItem::Fill {
            rect: Rect::new(0.0, 0.0, 108.0, 25.0),
            color: Color::rgb(140, 140, 140),
            radii: [Corner { x: 5.0, y: 5.0 }; 4],
        }
    );
    assert_eq!(
        texts(&tree),
        vec![
            // The URL's baseline sits 2 above its descent from the bottom.
            (Rect::new(4.0, 13.0, 100.0, 10.0), url.to_owned(), 400),
            // The text's is 11 below the top border.
            (
                Rect::new(4.0, 4.75, 22.0, 11.0),
                "Docs".to_owned(),
                700
            ),
        ]
    );

    // Without text, the URL alone is the label, in bold.
    let (tree, size) = link_label(url, " ", &Even);
    assert_eq!(size, (118.0, 15.0));
    assert_eq!(texts(&tree).len(), 1);
    assert_eq!(texts(&tree)[0].1, url);
    assert_eq!(texts(&tree)[0].2, 700);
}

#[test]
fn long_link_text_is_cut_at_its_end_and_long_urls_in_their_middle() {
    let long = "a".repeat(100);
    let (tree, size) = link_label("https://e/", &long, &Even);
    assert_eq!(size.0, 300.0);
    let label = &texts(&tree)[1];
    assert!(label.1.ends_with('\u{2026}'), "{}", label.1);
    assert!(label.0.width <= 292.0);

    let url = format!("https://e/{}", "b".repeat(100));
    let (tree, size) = link_label(&url, "x", &Even);
    // A cut URL leaves the box only as wide as the text may run.
    assert_eq!(size.0, 292.0);
    let shown = &texts(&tree)[0];
    assert!(shown.1.starts_with("https://"), "{}", shown.1);
    assert!(shown.1.contains('\u{2026}'));
    assert!(shown.1.ends_with('b'));
    assert!(shown.0.width <= 284.0);

    // Nothing fits in no room but the ellipsis.
    let font = font(10.0, 400);
    assert_eq!(right_truncated("abc", 0.0, &font, &Even), "\u{2026}");
    assert_eq!(center_truncated("abc", 0.0, &font, &Even), "\u{2026}");
}
