//! Auuki's design tokens: the palette and type scale copied from the web app's
//! `src/css/flux.css` and `src/index.html` so the Rune view matches the mobile web view.
//!
//! Colours are authored as sRGB hex in the web app and converted here to Rune's linear sRGB
//! `Color`, so a pixel painted by Rune lands on the same sRGB value a browser paints.

use rune::{Color, TextStyle};

// Colour tokens (linear sRGB; source hex in the comment).
pub const BG: Color = Color {
    r: 0.021219,
    g: 0.020289,
    b: 0.026241,
    a: 1.0,
}; // #28272D
pub const CHROME: Color = Color {
    r: 0.035601,
    g: 0.036889,
    b: 0.042311,
    a: 1.0,
}; // #35363A
pub const WHITE: Color = Color {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 1.0,
};
pub const BLACK: Color = Color {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};
pub const GRAY: Color = Color {
    r: 0.401978,
    g: 0.401978,
    b: 0.401978,
    a: 1.0,
}; // #AAAAAA
pub const RED: Color = Color {
    r: 1.0,
    g: 0.066626,
    b: 0.114435,
    a: 1.0,
}; // #FF495F
pub const YELLOW: Color = Color {
    r: 0.938686,
    g: 0.571125,
    b: 0.042311,
    a: 1.0,
}; // #F8C73A
pub const ZONE_BLUE: Color = Color {
    r: 0.031896,
    g: 0.254152,
    b: 1.0,
    a: 1.0,
}; // #328AFF
pub const ZONE_GRAY: Color = Color {
    r: 0.124772,
    g: 0.127438,
    b: 0.138432,
    a: 1.0,
}; // #636468
pub const ZONE_RED: Color = Color {
    r: 0.991102,
    g: 0.034340,
    b: 0.003347,
    a: 1.0,
}; // #FE340B
pub const ZONE_ORANGE: Color = Color {
    r: 1.0,
    g: 0.132868,
    b: 0.042311,
    a: 1.0,
}; // #FF663A

/// `rgba(255, 255, 255, 0.1)` composited over `--dark`: the web app's divider colour.
pub const BORDER: Color = Color {
    r: 0.046665,
    g: 0.046665,
    b: 0.054480,
    a: 1.0,
}; // #3D3D42

// Type scale, in points, from `flux.css` at the 420 px wide mobile breakpoint.
pub const HEADER_LABEL: TextStyle = TextStyle::new(11.0, 400.0).tracking(1.0);
pub const TILE_LABEL: TextStyle = TextStyle::new(12.0, 400.0).tracking(1.0);
pub const TILE_VALUE: TextStyle = TextStyle::new(38.4, 700.0).lh(38.4);
pub const TILE_VALUE_SMALL: TextStyle = TextStyle::new(31.2, 700.0).lh(31.2);
pub const GRAPH_HEADING: TextStyle = TextStyle::new(10.0, 700.0);
pub const MODE: TextStyle = TextStyle::new(10.0, 400.0);
pub const MODE_ACTIVE: TextStyle = TextStyle::new(10.0, 700.0);
pub const STEPPER_VALUE: TextStyle = TextStyle::new(14.0, 400.0);
pub const STEPPER_BUTTON: TextStyle = TextStyle::new(12.0, 400.0);
pub const BOTTOM_NAME: TextStyle = TextStyle::new(12.0, 700.0).tracking(1.0);
pub const NAV_LABEL: TextStyle = TextStyle::new(10.0, 400.0).tracking(1.0);
pub const PAGE_TAB: TextStyle = TextStyle::new(11.0, 400.0).tracking(1.0);
pub const SETTINGS_LABEL: TextStyle = TextStyle::new(12.0, 700.0);
pub const SETTINGS_NUMBER: TextStyle = TextStyle::new(30.0, 700.0);
pub const SETTINGS_ACTION: TextStyle = TextStyle::new(12.0, 700.0).tracking(1.0);
pub const SETTINGS_SWITCH: TextStyle = TextStyle::new(10.0, 700.0).tracking(1.0);
pub const CARD_HEADER: TextStyle = TextStyle::new(11.0, 400.0).tracking(1.0);
pub const DEVICE_LABEL: TextStyle = TextStyle::new(10.0, 400.0);
pub const DEVICE_VALUE: TextStyle = TextStyle::new(12.0, 700.0);
pub const WORKOUT_NAME: TextStyle = TextStyle::new(14.0, 400.0);
pub const WORKOUT_TYPE: TextStyle = TextStyle::new(14.0, 700.0);
pub const WORKOUT_DURATION: TextStyle = TextStyle::new(14.0, 400.0);
pub const WORKOUT_DESCRIPTION: TextStyle = TextStyle::new(14.0, 400.0).lh(19.6);
pub const SECTION_HEADING: TextStyle = TextStyle::new(12.0, 400.0);
pub const PLANNED_MESSAGE: TextStyle = TextStyle::new(14.0, 400.0);
