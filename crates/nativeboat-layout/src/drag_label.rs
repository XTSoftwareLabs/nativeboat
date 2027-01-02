//! The label a dragged link shows by the pointer, as Chromium draws it
//! (`DragImage::Create` for a URL in Blink's drag_image.cc): the link's
//! text in bold over its URL, in the system font, on a gray rounded box.

#[allow(unused_imports)]
use crate::prelude::*;
use crate::text::TextMeasurer;
use nativeboat_css::Color;
use nativeboat_ir::{Corner, DisplayItem, Font, NativeTree, Rect, Surface};

/// Room around the text.
const BORDER_X: f32 = 4.0;
const BORDER_Y: f32 = 2.0;
/// Room between the URL's descent and the box's bottom.
const URL_BOTTOM: f32 = 2.0;
/// The widest the text runs.
const MAX_TEXT_WIDTH: f32 = 300.0 - 2.0 * BORDER_X;
const RADIUS: f32 = 5.0;
const LABEL_SIZE: f32 = 11.0;
const URL_SIZE: f32 = 10.0;

fn font(size: f32, weight: u16) -> Font {
    Font {
        families: vec!["system-ui".to_owned()],
        size,
        weight,
        ..Font::default()
    }
}

/// Text cut at its end to fit `width`, with an ellipsis.
fn right_truncated(text: &str, width: f32, font: &Font, measurer: &dyn TextMeasurer) -> String {
    let mut kept: Vec<char> = text.chars().collect();
    while !kept.is_empty() {
        let candidate: String = kept.iter().chain(['\u{2026}'].iter()).collect();
        if measurer.width(&candidate, font) <= width {
            return candidate;
        }
        kept.pop();
    }
    "\u{2026}".to_owned()
}

/// Text cut in its middle to fit `width`, with an ellipsis.
fn center_truncated(text: &str, width: f32, font: &Font, measurer: &dyn TextMeasurer) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut keep = chars.len();
    while keep > 0 {
        let (head, tail) = (keep.div_ceil(2), keep / 2);
        let candidate: String = chars[..head]
            .iter()
            .chain(['\u{2026}'].iter())
            .chain(chars[chars.len() - tail..].iter())
            .collect();
        if measurer.width(&candidate, font) <= width {
            return candidate;
        }
        keep -= 1;
    }
    "\u{2026}".to_owned()
}

/// A text run whose baseline is at `baseline`, starting at `x`.
fn text(
    x: f32,
    baseline: f32,
    text: String,
    font: Font,
    measurer: &dyn TextMeasurer,
) -> DisplayItem {
    let metrics = measurer.metrics(&font);
    DisplayItem::Text {
        rect: Rect::new(
            x,
            baseline - metrics.ascent,
            measurer.width(&text, &font),
            metrics.ascent + metrics.descent,
        ),
        text,
        font,
        color: Color::BLACK,
        underline: false,
        line_through: false,
        letter_spacing: 0.0,
        rtl: false,
        // Drawn over nothing, glyphs are smoothed in grayscale.
        grayscale: true,
        underline_offset: None,
        decorations: Vec::new(),
    }
}

/// The label of a link to `url` whose text is `label`, and its size in CSS
/// pixels. Without text, the URL stands alone as the label.
pub fn link_label(url: &str, label: &str, measurer: &dyn TextMeasurer) -> (NativeTree, (f32, f32)) {
    let label_font = font(LABEL_SIZE, 700);
    let url_font = font(URL_SIZE, 400);
    let trimmed = label.trim();
    let (label, with_url) = if trimmed.is_empty() {
        (url, false)
    } else {
        (trimmed, true)
    };
    // Sizes are whole pixels, cut down, as Chromium's integer sizes are.
    let whole = |value: f32| value as i32 as f32;
    let label_metrics = measurer.metrics(&label_font);
    let mut label_width = whole(measurer.width(label, &label_font));
    let clip_label = label_width > MAX_TEXT_WIDTH;
    if clip_label {
        label_width = MAX_TEXT_WIDTH;
    }
    let label_height = whole(label_metrics.ascent + label_metrics.descent);
    let mut width = label_width + 2.0 * BORDER_X;
    let mut height = label_height + 2.0 * BORDER_Y;
    let url_metrics = measurer.metrics(&url_font);
    let mut clip_url = false;
    if with_url {
        let url_width = whole(measurer.width(url, &url_font));
        height += whole(url_metrics.ascent + url_metrics.descent);
        clip_url = url_width > MAX_TEXT_WIDTH;
        // A cut URL leaves the box as wide as the text may run, as in
        // Chromium.
        width = if clip_url {
            MAX_TEXT_WIDTH
        } else {
            label_width.max(url_width) + 2.0 * BORDER_X
        };
    }
    let room = width - 2.0 * BORDER_X;
    let mut items = vec![DisplayItem::Fill {
        rect: Rect::new(0.0, 0.0, width, height),
        color: Color::rgb(140, 140, 140),
        radii: [Corner {
            x: RADIUS,
            y: RADIUS,
        }; 4],
    }];
    if with_url {
        let shown = if clip_url {
            center_truncated(url, room, &url_font, measurer)
        } else {
            url.to_owned()
        };
        let baseline = height - (URL_BOTTOM + url_metrics.descent);
        items.push(text(BORDER_X, baseline, shown, url_font, measurer));
    }
    let shown = if clip_label {
        right_truncated(label, room, &label_font, measurer)
    } else {
        label.to_owned()
    };
    items.push(text(
        BORDER_X,
        BORDER_Y + LABEL_SIZE,
        shown,
        label_font,
        measurer,
    ));
    let tree = NativeTree {
        root: Surface {
            rect: Rect::new(0.0, 0.0, width, height),
            content_width: width,
            content_height: height,
            items,
            ..Surface::default()
        },
    };
    (tree, (width, height))
}

#[cfg(test)]
mod tests;
