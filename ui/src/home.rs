//! Home screen: connection header, ten metric tiles, the empty instant graph, the workout
//! chart, the mode selector and the target stepper.

use crate::chart;
use crate::design::{
    BLACK, BORDER, CHROME, GRAPH_HEADING, MODE, MODE_ACTIVE, STEPPER_BUTTON, STEPPER_VALUE,
    TILE_LABEL, TILE_VALUE, TILE_VALUE_SMALL, WHITE, GRAY,
};
use crate::icons;
use crate::widgets;
use crate::{Screen, State};
use rune::{Align, El, col, el, icon, row, text};

pub fn view(_s: &State) -> El {
    col()
        .w_full()
        .h_full()
        .child(header())
        .child(tiles().grow(2.5).min_h(0.0))
        .child(graph_card("Graph", el().w_full().grow(1.0)).grow(1.0).min_h(0.0))
        .child(graph_card("Dijon", chart::chart(420.0, 1.0, true)).grow(1.0).min_h(0.0))
        .child(targets())
        .child(widgets::bottom_bar(Screen::Home))
}

fn header() -> El {
    row()
        .w_full()
        .h(50.0)
        .fill(CHROME)
        .justify_evenly()
        .items_center()
        .child(widgets::connection_switch("CONTROLLABLE"))
        .child(widgets::connection_switch("HRM"))
}

fn tiles() -> El {
    col()
        .w_full()
        .h_full()
        .child(metric_row(&[
            ("POWER", "179"),
            ("INTERVAL TIME", "05:48"),
            ("HEART RATE", "115"),
        ]))
        .child(metric_row(&[
            ("TARGET", "181"),
            ("ELAPSED TIME", "00:44:12"),
            ("CADENCE", "82"),
        ]))
        .child(small_row(&[
            ("SPEED", "18.8"),
            ("DISTANCE", "13.78"),
            ("SLOPE", "2.1"),
            ("POWER LAP", "190"),
        ]))
        .child(switch_row())
}

fn metric_row(items: &[(&'static str, &'static str)]) -> El {
    let mut r = row().w_full().grow(1.0).min_h(0.0);
    for (label, value) in items {
        r = r.child(
            col()
                .grow(1.0)
                .h_full()
                .items_center()
                .justify_center()
                .gap(4.0)
                .child(text(*label).font(TILE_LABEL).color(WHITE))
                .child(text(*value).font(TILE_VALUE).color(WHITE)),
        );
    }
    r
}

fn small_row(items: &[(&'static str, &'static str)]) -> El {
    let mut r = row().w_full().grow(1.0).min_h(0.0);
    for (label, value) in items {
        r = r.child(
            col()
                .grow(1.0)
                .h_full()
                .items_center()
                .justify_center()
                .gap(4.0)
                .child(text(*label).font(TILE_LABEL).color(WHITE))
                .child(text(*value).font(TILE_VALUE_SMALL).color(WHITE)),
        );
    }
    r
}

fn switch_row() -> El {
    row()
        .w_full()
        .h(20.0)
        .justify_center()
        .items_center()
        .child(
            row()
                .w(60.0)
                .h_full()
                .center()
                .child(el().size(10.0, 10.0).radius(5.0).fill(WHITE)),
        )
        .child(
            row()
                .w(60.0)
                .h_full()
                .center()
                .child(el().size(10.0, 10.0).radius(5.0).border(1.0, WHITE)),
        )
}

fn graph_card(heading: &'static str, body: El) -> El {
    col()
        .w_full()
        .h_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], BORDER)
        .border_layout()
        .child(
            row()
                .w_full()
                .h(14.0)
                .center()
                .child(text(heading).font(GRAPH_HEADING).color(WHITE)),
        )
        .child(col().w_full().grow(1.0).min_h(0.0).child(body))
}

fn targets() -> El {
    col()
        .w_full()
        .h(98.0)
        .pt(8.0)
        .gap(8.0)
        .items_center()
        .child(mode_row())
        .child(stepper())
        .child(icon(&icons::LOCK_OPEN, 24.0).absolute(360.0, 8.0).color(WHITE))
}

fn mode_row() -> El {
    row()
        .w(300.0)
        .h(30.0)
        .child(mode_cell("mode-erg", "ERG", true))
        .child(mode_cell("mode-resistance", "RESISTANCE", false))
        .child(mode_cell("mode-slope", "SLOPE", false))
}

fn mode_cell(key: &'static str, label: &'static str, active: bool) -> El {
    let (font, tint) = if active {
        (MODE_ACTIVE, WHITE)
    } else {
        (MODE, GRAY)
    };
    row()
        .key(key)
        .role("tab")
        .label(label)
        .grow(1.0)
        .h_full()
        .center()
        .child(text(label).font(font).color(tint).align(Align::Center))
}

fn stepper() -> El {
    row()
        .w(300.0)
        .h(30.0)
        .child(
            row()
                .key("target-dec")
                .role("button")
                .label("Decrease target")
                .focusable(true)
                .w(90.0)
                .h(30.0)
                .radius(3.0)
                .fill(CHROME)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .child(text("-").font(STEPPER_BUTTON).color(WHITE)),
        )
        .child(
            row()
                .key("target-value")
                .w(120.0)
                .h(30.0)
                .fill(WHITE)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .child(text("181").font(STEPPER_VALUE).color(BLACK)),
        )
        .child(
            row()
                .key("target-inc")
                .role("button")
                .label("Increase target")
                .focusable(true)
                .w(90.0)
                .h(30.0)
                .radius(3.0)
                .fill(CHROME)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .child(text("+").font(STEPPER_BUTTON).color(WHITE)),
        )
}
