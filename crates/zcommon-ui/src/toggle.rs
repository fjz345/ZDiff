use eframe::egui;

pub const TOGGLE_BUTTON_SIZE: egui::Vec2 = egui::vec2(24.0, 24.0);

pub fn toggle_button(
    ui: &mut egui::Ui,
    value: &mut bool,
    label: impl Into<egui::WidgetText>,
    tooltip: &str,
) -> bool {
    if add_toggle(ui, *value, label).on_hover_text(tooltip).clicked() {
        *value = !*value;
        return true;
    }
    false
}

pub fn toggle_button_with_default(
    ui: &mut egui::Ui,
    value: &mut bool,
    default: bool,
    label: impl Into<egui::WidgetText>,
    tooltip: &str,
) -> bool {
    let response =
        add_toggle(ui, *value, label).on_hover_text(toggle_reset_tooltip(tooltip, default));
    toggle_or_reset(&response, value, default)
}

fn add_toggle(
    ui: &mut egui::Ui,
    selected: bool,
    label: impl Into<egui::WidgetText>,
) -> egui::Response {
    let label = label.into().into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let width = label.size().x + 2.0 * ui.spacing().button_padding.x;
    let size = egui::vec2(width.max(TOGGLE_BUTTON_SIZE.x), TOGGLE_BUTTON_SIZE.y);
    let btn = egui::Button::new(egui::WidgetText::from(label)).selected(selected);
    ui.add_sized(size, btn)
}

pub fn toggle_or_reset(response: &egui::Response, value: &mut bool, default: bool) -> bool {
    if response.clicked() {
        *value = !*value;
        return true;
    }
    reset_on_right_click(response, value, default)
}

pub fn reset_on_right_click<T: PartialEq>(
    response: &egui::Response,
    value: &mut T,
    default: T,
) -> bool {
    if !response.secondary_clicked() || *value == default {
        return false;
    }
    *value = default;
    true
}

pub fn reset_tooltip(tooltip: &str, default: &str) -> String {
    format!("{tooltip}\nRight-click: reset to {default}")
}

pub fn toggle_reset_tooltip(tooltip: &str, default: bool) -> String {
    reset_tooltip(tooltip, if default { "on" } else { "off" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(start: bool, default: bool, button: egui::PointerButton) -> (bool, bool) {
        let ctx = egui::Context::default();
        let mut value = start;
        let mut changed = false;
        let mut rect = egui::Rect::NOTHING;
        for step in 0..4 {
            let pos = rect.center();
            let events = match step {
                0 => vec![],
                1 => vec![egui::Event::PointerMoved(pos)],
                _ => vec![egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: step == 2,
                    modifiers: egui::Modifiers::NONE,
                }],
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(200.0, 100.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    rect = ui
                        .horizontal(|ui| {
                            changed |=
                                toggle_button_with_default(ui, &mut value, default, "x", "tip");
                        })
                        .response
                        .rect;
                });
            });
        }
        (value, changed)
    }

    #[test]
    fn a_left_click_toggles_and_a_right_click_resets_to_the_default() {
        use egui::PointerButton::{Primary, Secondary};
        for (start, default, button, expected) in [
            (false, true, Primary, (true, true)),
            (true, true, Primary, (false, true)),
            (false, true, Secondary, (true, true)),
            (true, false, Secondary, (false, true)),
            (true, true, Secondary, (true, false)),
            (false, false, Secondary, (false, false)),
        ] {
            assert_eq!(
                click(start, default, button),
                expected,
                "{button:?} on {start} with default {default}"
            );
        }
    }
}
