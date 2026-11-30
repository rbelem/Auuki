//! Icon catalogue copied from the web app's inline SVG sprite (`src/index.html`).
//!
//! Rune's `icon()` draws these in the element's colour; bodies that name their own colours
//! (the intervals badge) keep them.

use rune::Icon;

pub static GEAR: Icon = Icon {
    name: "settings",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M19.44 12.99l-.01.02c.04-.33.08-.67.08-1.01 0-.34-.03-.66-.07-.99l.01.02 2.44-1.92-2.43-4.22-2.87 1.16.01.01c-.52-.4-1.09-.74-1.71-1h.01L14.44 2H9.57l-.44 3.07h.01c-.62.26-1.19.6-1.71 1l.01-.01-2.88-1.17-2.44 4.22 2.44 1.92.01-.02c-.04.33-.07.65-.07.99 0 .34.03.68.08 1.01l-.01-.02-2.1 1.65-.33.26 2.43 4.2 2.88-1.15-.02-.04c.53.41 1.1.75 1.73 1.01h-.03L9.58 22h4.85s.03-.18.06-.42l.38-2.65h-.01c.62-.26 1.2-.6 1.73-1.01l-.02.04 2.88 1.15 2.43-4.2s-.14-.12-.33-.26l-2.11-1.66zM12 15.5c-1.93 0-3.5-1.57-3.5-3.5s1.57-3.5 3.5-3.5 3.5 1.57 3.5 3.5-1.57 3.5-3.5 3.5z"/>"#,
};

pub static HOME: Icon = Icon {
    name: "home",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M10 20v-6h4v6h5v-8h3L12 3 2 12h3v8h5z"/>"#,
};

pub static LIST: Icon = Icon {
    name: "list",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M4 10h12v2H4zm0-4h12v2H4zm0 8h8v2H4zm10 0v6l5-3z"/>"#,
};

pub static PLAY: Icon = Icon {
    name: "play",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M8 5v14l11-7L8 5z"/>"#,
};

pub static PAUSE: Icon = Icon {
    name: "pause",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M6 19h4V5H6v14zm8-14v14h4V5h-4z"/>"#,
};

pub static STOP: Icon = Icon {
    name: "stop",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M6 6h12v12H6z"/>"#,
};

pub static RADIO_OFF: Icon = Icon {
    name: "radio-off",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 18c-4.42 0-8-3.58-8-8s3.58-8 8-8 8 3.58 8 8-3.58 8-8 8z"/>"#,
};

pub static RADIO_ON: Icon = Icon {
    name: "radio-on",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 18c-4.42 0-8-3.58-8-8s3.58-8 8-8 8 3.58 8 8-3.58 8-8 8z"/><circle cx="12" cy="12" r="5"/>"#,
};

pub static OPTIONS: Icon = Icon::svg(
    "options",
    r#"<svg viewBox="0 -960 960 960"><path d="M480-160q-33 0-56.5-23.5T400-240q0-33 23.5-56.5T480-320q33 0 56.5 23.5T560-240q0 33-23.5 56.5T480-160Zm0-240q-33 0-56.5-23.5T400-480q0-33 23.5-56.5T480-560q33 0 56.5 23.5T560-480q0 33-23.5 56.5T480-400Zm0-240q-33 0-56.5-23.5T400-720q0-33 23.5-56.5T480-800q33 0 56.5 23.5T560-720q0 33-23.5 56.5T480-640Z"/></svg>"#,
);

pub static BLUETOOTH: Icon = Icon {
    name: "bluetooth",
    view: 24.0,
    body: r#"<path d="M0 0h24v24H0V0z" fill="none"/><path d="M17.71 7.71L12 2h-1v7.59L6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 11 14.41V22h1l5.71-5.71-4.3-4.29 4.3-4.29zM13 5.83l1.88 1.88L13 9.59V5.83zm1.88 10.46L13 18.17v-3.76l1.88 1.88z"/>"#,
};

pub static TOGGLE_ON: Icon = Icon {
    name: "toggle-on",
    view: 33.0,
    body: r#"<rect x="1.5" y="1.5" width="30" height="17" rx="8.5" stroke="currentColor" stroke-width="3" fill="none"/><circle cx="23" cy="10" r="5" fill="currentColor"/>"#,
};

pub static TOGGLE_OFF: Icon = Icon {
    name: "toggle-off",
    view: 33.0,
    body: r#"<rect x="1.5" y="1.5" width="30" height="17" rx="8.5" stroke="currentColor" stroke-width="3" fill="none"/><circle cx="10" cy="10" r="5" fill="currentColor"/>"#,
};

pub static LOCK_OPEN: Icon = Icon::svg(
    "lock-open",
    r#"<svg viewBox="0 -960 960 960"><path d="M240-160h480v-400H240v400Zm240-120q33 0 56.5-23.5T560-360q0-33-23.5-56.5T480-440q-33 0-56.5 23.5T400-360q0 33 23.5 56.5T480-280ZM240-160v-400 400Zm0 80q-33 0-56.5-23.5T160-160v-400q0-33 23.5-56.5T240-640h280v-80q0-83 58.5-141.5T720-920q83 0 141.5 58.5T920-720h-80q0-50-35-85t-85-35q-50 0-85 35t-35 85v80h120q33 0 56.5 23.5T800-560v400q0 33-23.5 56.5T720-80H240Z"/></svg>"#,
);

pub static LOCK_CLOSED: Icon = Icon::svg(
    "lock-closed",
    r#"<svg viewBox="0 -960 960 960"><path d="M240-80q-33 0-56.5-23.5T160-160v-400q0-33 23.5-56.5T240-640h40v-80q0-83 58.5-141.5T480-920q83 0 141.5 58.5T680-720v80h40q33 0 56.5 23.5T800-560v400q0 33-23.5 56.5T720-80H240Zm0-80h480v-400H240v400Zm240-120q33 0 56.5-23.5T560-360q0-33-23.5-56.5T480-440q-33 0-56.5 23.5T400-360q0 33 23.5 56.5T480-280ZM360-640h240v-80q0-50-35-85t-85-35q-50 0-85 35t-35 85v80ZM240-160v-400 400Z"/></svg>"#,
);

pub static INTERVALS: Icon = Icon::svg(
    "intervals",
    r##"<svg viewBox="0 0 163.28571 163.28572"><rect width="163.28571" height="163.28572" fill="#dd0447"/><g transform="matrix(1.504571,0,0,1.504571,6.462733,5.414828)" fill="currentColor"><path d="M 98.569,57.02 77.278,54.093 69.022,17.449 69.01,17.389 C 68.621,15.678 67.296,14.25 65.473,13.817 62.921,13.212 60.361,14.79 59.756,17.342 L 48.048,66.696 37.007,32.288 36.992,32.24 c -0.437,-1.327 -1.514,-2.415 -2.965,-2.803 -2.286,-0.612 -4.636,0.746 -5.247,3.032 L 22.842,54.662 1.464,57.02 c -0.633,0.07 -1.156,0.57 -1.229,1.229 -0.084,0.763 0.466,1.449 1.229,1.534 l 24.618,2.715 c 1.702,0.189 3.342,-0.871 3.825,-2.573 l 0.123,-0.434 3.177,-11.179 11.488,35.134 c 0.433,1.292 1.5,2.371 2.918,2.735 2.224,0.571 4.491,-0.769 5.062,-2.993 l 0.007,-0.026 11.338,-44.156 4.502,20.453 0.132,0.603 c 0.465,2.084 2.459,3.497 4.611,3.201 l 25.302,-3.479 c 0.604,-0.083 1.104,-0.558 1.191,-1.191 0.108,-0.765 -0.426,-1.468 -1.189,-1.573 z"/></g></svg>"##,
);
