//! The editor screen widgets.

use super::{
    Editor, EditorInterval, add_interval, adjust_duration, adjust_end_target, adjust_target,
    cycle_kind, cycle_mode, end_value, is_ramp, kind_label, mode_label, new_workout,
    remove_interval, save, target_value,
};
use crate::State;
use crate::design::{
    BORDER, GRAY, SETTINGS_ACTION, SETTINGS_NUMBER, WHITE, WORKOUT_NAME, WORKOUT_TYPE,
};
use rune::{El, TextStyle, col, el, row, text, text_input};

/// The editor screen, below the page tabs.
pub fn view(s: &State) -> El {
    let editor = &s.workouts.editor;
    let mut page = col()
        .w_full()
        .min_h(0.0)
        .gap(8.0)
        .pt(8.0)
        .child(metadata(editor))
        .child(
            row()
                .w_full()
                .h(30.0)
                .items_center()
                .gap(8.0)
                .pl(10.0)
                .child(action_button(
                    "editor-new",
                    "New workout",
                    "NEW",
                    new_workout,
                ))
                .child(action_button("editor-save", "Save workout", "SAVE", save)),
        );
    for (index, interval) in editor.intervals.iter().enumerate() {
        page = page.child(interval_row(interval, index));
    }
    page.child(row().w_full().h(36.0).center().child(action_button(
        "editor-add",
        "Add interval",
        "+ INTERVAL",
        |s: &mut State| {
            add_interval(&mut s.workouts.editor);
        },
    )))
    .child(
        row().w_full().h(24.0).center().child(
            text(editor.status.clone().unwrap_or_default())
                .key("editor-status")
                .font(WORKOUT_TYPE)
                .color(if editor.status.as_deref() == Some("SAVING") {
                    GRAY
                } else {
                    WHITE
                }),
        ),
    )
}

fn metadata(editor: &Editor) -> El {
    col()
        .w_full()
        .gap(4.0)
        .px(10.0)
        .child(
            text_input(&editor.name, WORKOUT_NAME)
                .key("editor-name")
                .label("Workout name")
                .single_line()
                .w_full()
                .on_edit(|s: &mut State| &mut s.workouts.editor.name),
        )
        .child(
            text_input(&editor.description, TextStyle::new(11.0, 400.0))
                .key("editor-description")
                .label("Workout description")
                .w_full()
                .on_edit(|s: &mut State| &mut s.workouts.editor.description),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    text_input(&editor.category, WORKOUT_TYPE)
                        .key("editor-category")
                        .label("Workout category")
                        .single_line()
                        .w(160.0)
                        .on_edit(|s: &mut State| &mut s.workouts.editor.category),
                )
                .child(
                    text_input(&editor.author, WORKOUT_TYPE)
                        .key("editor-author")
                        .label("Workout author")
                        .single_line()
                        .grow(1.0)
                        .on_edit(|s: &mut State| &mut s.workouts.editor.author),
                ),
        )
}

fn interval_row(interval: &EditorInterval, index: usize) -> El {
    col()
        .key(format!("editor-interval-{index}"))
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(
            row()
                .w_full()
                .h(34.0)
                .items_center()
                .gap(6.0)
                .px(10.0)
                .child(
                    row()
                        .key(format!("editor-kind-{index}"))
                        .role("button")
                        .label(format!("Interval {} kind", index + 1))
                        .focusable(true)
                        .w(88.0)
                        .h(24.0)
                        .radius(3.0)
                        .border(1.0, BORDER)
                        .border_layout()
                        .center()
                        .on_press(move |s: &mut State| cycle_kind(&mut s.workouts.editor, index))
                        .child(
                            text(kind_label(interval.kind))
                                .font(WORKOUT_TYPE)
                                .color(WHITE),
                        ),
                )
                .child(step_control(
                    format!("editor-duration-{index}"),
                    format!("{}S", interval.duration_s as u32),
                    index,
                    adjust_duration,
                ))
                .child(
                    row()
                        .key(format!("editor-mode-{index}"))
                        .role("button")
                        .label(format!("Interval {} target mode", index + 1))
                        .focusable(true)
                        .w(52.0)
                        .h(24.0)
                        .radius(3.0)
                        .border(1.0, BORDER)
                        .border_layout()
                        .center()
                        .on_press(move |s: &mut State| cycle_mode(&mut s.workouts.editor, index))
                        .child(
                            text(mode_label(interval.mode))
                                .font(WORKOUT_TYPE)
                                .color(WHITE),
                        ),
                )
                .child(match target_value(interval) {
                    Some(value) => step_control(
                        format!("editor-target-{index}"),
                        value,
                        index,
                        adjust_target,
                    ),
                    None => text("--").font(WORKOUT_TYPE).color(GRAY).w(40.0),
                })
                .child(if is_ramp(interval.kind) {
                    match end_value(interval) {
                        Some(value) => step_control(
                            format!("editor-end-{index}"),
                            value,
                            index,
                            adjust_end_target,
                        ),
                        None => el().h(0.0),
                    }
                } else {
                    el().h(0.0)
                })
                .child(
                    row()
                        .key(format!("editor-remove-{index}"))
                        .role("button")
                        .label(format!("Remove interval {}", index + 1))
                        .focusable(true)
                        .w(24.0)
                        .h(24.0)
                        .center()
                        .on_press(move |s: &mut State| {
                            remove_interval(&mut s.workouts.editor, index)
                        })
                        .child(text("X").font(SETTINGS_ACTION).color(WHITE)),
                ),
        )
        .child(
            row().w_full().px(10.0).pb(6.0).child(
                text_input(&interval.message, TextStyle::new(11.0, 400.0))
                    .key(format!("editor-message-{index}"))
                    .label(format!("Coach message {}", index + 1))
                    .single_line()
                    .w_full()
                    .on_edit(move |s: &mut State| &mut s.workouts.editor.intervals[index].message),
            ),
        )
}

fn step_control(
    key: String,
    value: String,
    index: usize,
    adjust: fn(&mut Editor, usize, bool),
) -> El {
    row()
        .items_center()
        .h(24.0)
        .child(
            row()
                .key(format!("{key}-dec"))
                .role("button")
                .label(format!("Decrease {key}"))
                .focusable(true)
                .w(20.0)
                .center()
                .on_press(move |s: &mut State| adjust(&mut s.workouts.editor, index, false))
                .child(text("-").font(SETTINGS_ACTION).color(WHITE)),
        )
        .child(text(value).font(SETTINGS_NUMBER).color(WHITE).px(4.0))
        .child(
            row()
                .key(format!("{key}-inc"))
                .role("button")
                .label(format!("Increase {key}"))
                .focusable(true)
                .w(20.0)
                .center()
                .on_press(move |s: &mut State| adjust(&mut s.workouts.editor, index, true))
                .child(text("+").font(SETTINGS_ACTION).color(WHITE)),
        )
}

fn action_button(
    key: &'static str,
    label: &'static str,
    caption: &'static str,
    action: fn(&mut State),
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(30.0)
        .px(10.0)
        .radius(3.0)
        .border(1.0, BORDER)
        .border_layout()
        .center()
        .on_press(action)
        .child(text(caption).font(SETTINGS_ACTION).color(WHITE))
}
