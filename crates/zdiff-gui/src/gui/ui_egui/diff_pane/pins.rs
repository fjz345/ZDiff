use super::*;

#[derive(Default)]
pub(super) struct PinInput {
    pub(super) left: String,
    pub(super) right: String,
    pub(super) error: Option<String>,
    pub(super) notice: Option<PinNotice>,
    pub(super) paths: [UniversalPath; 2],
    pub(super) strings_min_len: Option<usize>,
}

impl PinInput {
    pub(super) fn forget_on_lines_change(
        &mut self,
        paths: [&UniversalPath; 2],
        strings_min_len: Option<usize>,
    ) {
        if self.paths.each_ref() != paths || self.strings_min_len != strings_min_len {
            *self = Self {
                paths: paths.map(Clone::clone),
                strings_min_len,
                ..Self::default()
            };
        }
    }
}

pub(super) struct PinNotice {
    text: String,
    at: egui::Pos2,
    until: f64,
}

const NOTICE_SECONDS: f64 = 4.0;

pub(super) const PIN_MARKER: egui::Color32 = egui::Color32::from_rgb(90, 160, 255);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PinMark {
    Pinned,
    Pending,
}

pub(super) fn pending_pin(input: &PinInput) -> Option<(ActiveSide, usize)> {
    let line = |text: &str| text.trim().parse::<usize>().ok()?.checked_sub(1);
    match (line(&input.left), line(&input.right)) {
        (Some(left), None) if input.right.trim().is_empty() => Some((ActiveSide::Left, left)),
        (None, Some(right)) if input.left.trim().is_empty() => Some((ActiveSide::Right, right)),
        _ => None,
    }
}

pub(super) fn line_tag(side: ActiveSide, line: usize) -> String {
    format!("{} #{}", side_name(side), line + 1)
}

pub(super) fn shown_pins(diff_ctx: &MinimalDiffCtx) -> &[Pin] {
    if diff_ctx.ignored_pins.is_some() {
        &[]
    } else {
        &diff_ctx.input.pins
    }
}

pub(super) fn pin_mark(
    pins: &[Pin],
    pending: Option<(ActiveSide, usize)>,
    side: ActiveSide,
    content: &LineContent,
) -> Option<PinMark> {
    let LineContent::Code { line_num, .. } = content else {
        return None;
    };
    let line = usize::try_from(line_num - 1).ok()?;
    let pinned = pins.iter().any(|pin| match side {
        ActiveSide::Left => pin.source == line,
        ActiveSide::Right => pin.target == line,
    });
    if pinned {
        Some(PinMark::Pinned)
    } else if pending == Some((side, line)) {
        Some(PinMark::Pending)
    } else {
        None
    }
}

pub(super) fn paint_pin_marker(ui: &egui::Ui, mark: PinMark) {
    let rect = ui.max_rect();
    let bar = |width: f32| egui::Rect::from_min_size(rect.min, egui::vec2(width, rect.height()));
    let shape = match mark {
        PinMark::Pinned => egui::Shape::rect_filled(bar(3.0), 0.0, PIN_MARKER),
        PinMark::Pending => egui::Shape::rect_stroke(
            bar(5.0),
            0.0,
            egui::Stroke::new(1.5, PIN_MARKER),
            egui::StrokeKind::Inside,
        ),
    };
    ui.painter().add(shape);
}

pub(super) fn notice_at_pointer(input: &mut PinInput, ui: &egui::Ui) {
    let Some(text) = input.error.clone() else {
        return;
    };
    let (pointer, now) = ui.input(|i| (i.pointer.interact_pos(), i.time));
    input.notice = Some(PinNotice {
        text,
        at: pointer.unwrap_or_default() + egui::vec2(12.0, 12.0),
        until: now + NOTICE_SECONDS,
    });
}

fn show_notice(ctx: &egui::Context, input: &mut PinInput) {
    let Some(notice) = &input.notice else {
        return;
    };
    let left = notice.until - ctx.input(|i| i.time);
    if left <= 0.0 {
        input.notice = None;
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    egui::Area::new(egui::Id::new("pin_notice"))
        .order(egui::Order::Tooltip)
        .fixed_pos(notice.at)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.colored_label(ui.visuals().warn_fg_color, &notice.text);
            });
        });
}

pub(super) fn pins_ui(
    ui: &mut egui::Ui,
    input: &mut PinInput,
    pins: &[Pin],
    pins_stale: bool,
    dialog_open: bool,
    pins_request: &mut Option<Vec<Pin>>,
    diff_ctx: Option<&MinimalDiffCtx>,
) {
    show_notice(ui.ctx(), input);
    match pending_pin(input) {
        Some((side, line)) => ui.colored_label(
            PIN_MARKER,
            format!("Pin {} -> {} #?", line_tag(side, line), side_name(other(side))),
        ),
        None => ui.label("Pin"),
    };
    let left = ui.add(
        TextEdit::singleline(&mut input.left)
            .hint_text("left #")
            .desired_width(45.0),
    );
    let right = ui.add(
        TextEdit::singleline(&mut input.right)
            .hint_text("right #")
            .desired_width(45.0),
    );
    if left.changed() || right.changed() {
        input.error = None;
    }
    let entered =
        (left.lost_focus() || right.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if let Some((side, _)) = pending_pin(input) {
        if entered {
            [left, right][other(side) as usize].request_focus();
        }
        let escaped = !dialog_open
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.input(|i| i.key_pressed(egui::Key::Escape));
        if ui.button("Cancel").on_hover_text("Cancel the pin (Esc)").clicked() || escaped {
            *input = PinInput::default();
        }
    } else if ui.button("Add pin").clicked() || entered {
        add_pin(input, pins, pins_request, diff_ctx);
    }
    if !pins.is_empty() {
        ui.menu_button(format!("{} pinned", pins.len()), |ui| {
            for (i, pin) in pins.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} : {}",
                        line_tag(ActiveSide::Left, pin.source),
                        line_tag(ActiveSide::Right, pin.target)
                    ));
                    if zcommon_ui::common::icon_button(ui, "✖", "Remove pin").clicked() {
                        let mut kept = pins.to_vec();
                        kept.remove(i);
                        *pins_request = Some(kept);
                    }
                });
            }
            if ui.button("Clear all").clicked() {
                *pins_request = Some(Vec::new());
                ui.close();
            }
        });
    }
    let ignored = diff_ctx.and_then(|d| d.ignored_pins.as_ref());
    if let Some(reason) = &input.error {
        ui.colored_label(ui.visuals().warn_fg_color, reason);
    } else if let Some(err) = ignored {
        ui.colored_label(ui.visuals().warn_fg_color, format!("Pins ignored: {err}"));
    }
    if pins_stale && !pins.is_empty() {
        ui.colored_label(ui.visuals().warn_fg_color, "File changed, pins may be stale")
            .on_hover_text("Pins are line numbers set before the change. Changing the pins clears this.");
    }
}

pub(super) fn add_pin(
    input: &mut PinInput,
    pins: &[Pin],
    pins_request: &mut Option<Vec<Pin>>,
    diff_ctx: Option<&MinimalDiffCtx>,
) {
    let added = parse_pin(&input.left, &input.right).and_then(|pin| {
        let counts = diff_ctx
            .and_then(|d| pin_line_counts(&d.input))
            .ok_or("pins need both files loaded")?;
        insert_pin(pins, pin, counts).map_err(|err| err.to_string())
    });
    match added {
        Ok(pins) => {
            *pins_request = Some(pins);
            *input = PinInput::default();
        }
        Err(reason) => input.error = Some(reason),
    }
}

/// The 1-based line fields as a 0-based pin.
pub(super) fn parse_pin(left: &str, right: &str) -> Result<Pin, String> {
    let line = |text: &str| match text.trim().parse::<usize>() {
        Ok(line) if line > 0 => Ok(line - 1),
        _ => Err(format!("\"{}\" is not a line number", text.trim())),
    };
    Ok(Pin {
        source: line(left)?,
        target: line(right)?,
    })
}

#[cfg(test)]
mod tests {
    
    

    
    
    use zdiff::diff_builder::{LineContent, RowBg};

    
    #[test]
    fn pin_fields_are_one_based_line_numbers() {
        use zdiff::myers::Pin;
        assert_eq!(
            super::parse_pin("1", " 12 "),
            Ok(Pin {
                source: 0,
                target: 11
            })
        );
        assert!(super::parse_pin("0", "3").is_err());
        assert!(super::parse_pin("2", "").is_err());
        assert!(super::parse_pin("x", "3").is_err());
    }

    #[test]
    fn pinned_and_pending_lines_are_marked_on_their_own_side() {
        use super::PinMark::{Pending, Pinned};
        use crate::ui_egui::active_side::ActiveSide::{Left, Right};
        use zdiff::myers::Pin;
        let code = |line_num| LineContent::Code {
            tokens: Vec::new(),
            line_num,
            bg: RowBg::None,
            changed_chars: Vec::new(),
        };
        let pins = [Pin {
            source: 2,
            target: 6,
        }];
        let mark = |side, content: LineContent| super::pin_mark(&pins, Some((Left, 4)), side, &content);
        assert_eq!(mark(Left, code(3)), Some(Pinned));
        assert_eq!(mark(Right, code(7)), Some(Pinned));
        assert_eq!(mark(Right, code(3)), None);
        assert_eq!(mark(Left, code(7)), None);
        assert_eq!(mark(Left, code(5)), Some(Pending));
        assert_eq!(mark(Right, code(5)), None);
        assert_eq!(mark(Left, code(-1)), None);
        assert_eq!(mark(Left, LineContent::Void), None);
    }

    #[test]
    fn a_pin_is_pending_while_one_field_holds_a_line_and_the_other_is_empty() {
        use crate::ui_egui::active_side::ActiveSide::{Left, Right};
        let input = |left: &str, right: &str| super::PinInput {
            left: left.to_owned(),
            right: right.to_owned(),
            ..super::PinInput::default()
        };
        assert_eq!(super::pending_pin(&input("12", "")), Some((Left, 11)));
        assert_eq!(super::pending_pin(&input(" ", " 7 ")), Some((Right, 6)));
        assert_eq!(super::pending_pin(&input("12", "7")), None);
        assert_eq!(super::pending_pin(&input("12", "x")), None);
        assert_eq!(super::pending_pin(&input("0", "")), None);
        assert_eq!(super::pending_pin(&input("", "")), None);
    }

    #[test]
    fn line_tags_name_the_side_and_the_one_based_line() {
        use crate::ui_egui::active_side::ActiveSide::{Left, Right};
        assert_eq!(super::line_tag(Left, 11), "left #12");
        assert_eq!(super::line_tag(Right, 6), "right #7");
    }

    #[test]
    fn a_pending_pin_is_forgotten_when_the_strings_view_or_its_minimum_length_changes() {
        use crate::ui_egui::active_side::ActiveSide::Left;
        use zdiff::universal_path::UniversalPath;
        let paths = ["a.bin", "b.bin"].map(|p| UniversalPath::from(std::path::PathBuf::from(p)));
        let mut input = super::PinInput::default();
        let mut pending_after = |from: Option<usize>, to: Option<usize>| {
            input.forget_on_lines_change(paths.each_ref(), from);
            input.left = "3".to_owned();
            input.forget_on_lines_change(paths.each_ref(), to);
            super::pending_pin(&input)
        };
        assert_eq!(pending_after(None, None), Some((Left, 2)));
        assert_eq!(pending_after(Some(4), Some(4)), Some((Left, 2)));
        assert_eq!(pending_after(None, Some(4)), None);
        assert_eq!(pending_after(Some(4), None), None);
        assert_eq!(pending_after(Some(4), Some(5)), None);
    }

}
