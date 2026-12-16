//! Form widgets for fields that may be empty ("not known").

use eframe::egui::{self, Id, RichText, TextEdit};
use railcraft_ui::theme;

pub const FIELD_WIDTH: f32 = 230.0;

pub fn weak(s: impl Into<String>) -> RichText {
    RichText::new(s.into()).color(theme::text_weak())
}

/// A labelled row in a two-column grid.
pub fn row(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    let r = ui.label(weak(label));
    if !hint.is_empty() {
        r.on_hover_text(hint);
    }
    add(ui);
    ui.end_row();
}

/// A form: two columns, labels on the left.
pub fn form(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([10.0, 6.0])
        .min_col_width(110.0)
        .show(ui, add);
}

pub fn text(ui: &mut egui::Ui, value: &mut Option<String>) {
    let mut s = value.clone().unwrap_or_default();
    if ui
        .add(TextEdit::singleline(&mut s).desired_width(FIELD_WIDTH))
        .changed()
    {
        *value = (!s.trim().is_empty()).then_some(s);
    }
}

pub fn text_with_hint(ui: &mut egui::Ui, value: &mut Option<String>, hint: &str) {
    let mut s = value.clone().unwrap_or_default();
    if ui
        .add(
            TextEdit::singleline(&mut s)
                .hint_text(hint)
                .desired_width(FIELD_WIDTH),
        )
        .changed()
    {
        *value = (!s.trim().is_empty()).then_some(s);
    }
}

pub fn multiline(ui: &mut egui::Ui, value: &mut Option<String>) {
    let mut s = value.clone().unwrap_or_default();
    if ui
        .add(
            TextEdit::multiline(&mut s)
                .desired_width(FIELD_WIDTH)
                .desired_rows(3),
        )
        .changed()
    {
        *value = (!s.trim().is_empty()).then_some(s);
    }
}

fn format_number(v: Option<f64>) -> String {
    v.map(|x| format!("{x}")).unwrap_or_default()
}

/// A number that may be empty. Typing keeps what is typed; the field
/// shows the stored value again when it loses focus.
pub fn number(ui: &mut egui::Ui, id: Id, value: &mut Option<f64>, unit: &str) {
    ui.horizontal(|ui| {
        let mut buf = ui
            .data(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| format_number(*value));
        let r = ui.add(TextEdit::singleline(&mut buf).id(id).desired_width(90.0));
        if r.changed() {
            let t = buf.trim().replace(',', ".");
            if t.is_empty() {
                *value = None;
            } else if let Ok(x) = t.parse::<f64>()
                && x.is_finite()
            {
                *value = Some(x);
            }
        }
        if !r.has_focus() {
            buf = format_number(*value);
        }
        ui.data_mut(|d| d.insert_temp(id, buf));
        if !unit.is_empty() {
            ui.label(weak(unit));
        }
    });
}

pub fn integer(ui: &mut egui::Ui, id: Id, value: &mut Option<i64>, unit: &str) {
    let mut f = value.map(|v| v as f64);
    number(ui, id, &mut f, unit);
    *value = f.map(|v| v.round() as i64);
}

/// Yes, no, or not known.
pub fn yes_no(ui: &mut egui::Ui, id: Id, value: &mut Option<bool>) {
    let text = match value {
        Some(true) => "Yes",
        Some(false) => "No",
        None => "—",
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .width(90.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "—");
            ui.selectable_value(value, Some(true), "Yes");
            ui.selectable_value(value, Some(false), "No");
        });
}

/// One of a fixed set of choices, or not known.
pub fn choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: Id,
    value: &mut Option<T>,
    all: &[T],
    label: fn(T) -> &'static str,
    width: f32,
) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(value.map_or("—", label))
        .width(width)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "—");
            for &c in all {
                ui.selectable_value(value, Some(c), label(c));
            }
        });
}

/// A text field with suggestions to pick from.
pub fn suggest(ui: &mut egui::Ui, id: Id, value: &mut Option<String>, suggestions: &[&str]) {
    ui.horizontal(|ui| {
        let mut s = value.clone().unwrap_or_default();
        if ui
            .add(TextEdit::singleline(&mut s).desired_width(FIELD_WIDTH - 30.0))
            .changed()
        {
            *value = (!s.trim().is_empty()).then_some(s);
        }
        egui::ComboBox::from_id_salt(id)
            .selected_text("")
            .width(14.0)
            .show_ui(ui, |ui| {
                for &option in suggestions {
                    if ui
                        .selectable_label(value.as_deref() == Some(option), option)
                        .clicked()
                    {
                        *value = Some(option.to_owned());
                    }
                }
            });
    });
}

/// "1 234.50 EUR".
pub fn money(value: f64, currency: &str) -> String {
    let whole = value.trunc() as i64;
    let cents = ((value - value.trunc()) * 100.0).round() as i64;
    let digits = whole.abs().to_string();
    let mut grouped = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push('\u{2009}');
        }
        grouped.push(ch);
    }
    let sign = if whole < 0 { "-" } else { "" };
    format!("{sign}{grouped}.{cents:02} {currency}")
        .trim_end()
        .to_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn money_is_grouped() {
        assert_eq!(super::money(1234.5, "EUR"), "1\u{2009}234.50 EUR");
        assert_eq!(super::money(60.0, ""), "60.00");
    }
}
