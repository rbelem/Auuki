//! The Dijon workout chart, transcribed from the live web app's DOM.
//!
//! The web app renders the chart as 45 `graph--bar-group` rows of 85 absolutely-sized divs.
//! Rune draws the same rectangles from this table so the silhouette and zone colours match;
//! heights are the live 420 px values and widths sum to 420.

use crate::design::{YELLOW, ZONE_BLUE, ZONE_GRAY, ZONE_ORANGE, ZONE_RED};
use rune::{Color, El, el, row};

const BASE_WIDTH: f32 = 420.0;

/// Zone palette: one (gray), two (blue), four (green), five (yellow), six (orange),
/// seven (red). Indices the table does not use fall back to gray.
const ZONES: [Color; 7] = [
    ZONE_GRAY,
    ZONE_BLUE,
    ZONE_GRAY,
    ZONE_GRAY,
    YELLOW,
    ZONE_ORANGE,
    ZONE_RED,
];

/// A bottom-aligned bar chart at `width` points. `height_scale` shrinks the live home
/// heights for a smaller card. `playhead` is the fraction of the workout that has
/// elapsed, so the marker follows the current interval instead of a fixed origin.
pub fn chart(width: f32, height_scale: f32, playhead: Option<f64>) -> El {
    let k = width / BASE_WIDTH;
    let mut bars = row().w_full().h_full().items_end();
    if let Some(progress) = playhead {
        let x = (progress.clamp(0.0, 1.0) as f32 * width).clamp(0.0, width);
        bars = bars
            .child(
                el().absolute(0.0, 0.0)
                    .w(x)
                    .h_full()
                    .fill(YELLOW.alpha(0.06)),
            )
            .child(
                el().key("chart-playhead")
                    .absolute((x - 0.5).max(0.0), 0.0)
                    .w(1.0)
                    .h_full()
                    .fill(ZONE_ORANGE),
            );
    }
    for (w, h, zone) in CHART_BARS {
        bars = bars.child(
            el().w(w * k)
                .h(h * height_scale)
                .fill(ZONES[*zone as usize]),
        );
    }
    bars
}

/// `(width, height, zone)` for every bar, left to right.
const CHART_BARS: &[(f32, f32, u8)] = &[
    (1.228, 26.080, 0),
    (1.228, 26.895, 0),
    (1.228, 26.895, 0),
    (1.228, 27.710, 0),
    (1.228, 28.525, 0),
    (1.228, 28.525, 0),
    (1.228, 29.340, 0),
    (1.228, 29.340, 0),
    (1.228, 30.155, 0),
    (1.228, 30.970, 0),
    (1.228, 30.970, 0),
    (1.228, 31.785, 0),
    (7.368, 31.785, 0),
    (7.368, 38.305, 0),
    (7.368, 44.826, 1),
    (7.368, 51.346, 1),
    (3.684, 79.871, 4),
    (3.684, 51.346, 1),
    (3.684, 79.871, 4),
    (3.684, 51.346, 1),
    (14.737, 40.750, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (36.842, 32.600, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (7.368, 98.616, 6),
    (7.368, 35.860, 0),
    (36.842, 32.600, 0),
    (1.228, 31.785, 0),
    (1.228, 31.785, 0),
    (1.228, 31.785, 0),
    (1.228, 30.970, 0),
    (1.228, 30.970, 0),
    (1.228, 30.970, 0),
    (1.228, 30.970, 0),
    (1.228, 30.155, 0),
    (1.228, 30.155, 0),
    (1.228, 30.155, 0),
    (1.228, 30.155, 0),
    (1.228, 29.340, 0),
    (1.228, 29.340, 0),
    (1.228, 29.340, 0),
    (1.228, 29.340, 0),
    (1.228, 28.525, 0),
    (1.228, 28.525, 0),
    (1.228, 28.525, 0),
    (1.228, 28.525, 0),
    (1.228, 27.710, 0),
    (1.228, 27.710, 0),
    (1.228, 27.710, 0),
    (1.228, 27.710, 0),
    (1.228, 26.895, 0),
    (1.228, 26.895, 0),
    (1.228, 26.895, 0),
    (1.228, 26.895, 0),
    (1.228, 26.080, 0),
    (1.228, 26.080, 0),
    (1.228, 26.080, 0),
];
