//! Drawing the three stages, and the layout that places them.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Wrap};

use crate::scan::Scan;
use crate::script::Run;

/// Copper `#c4a484`. Name, focus mark, and a refusal. Nothing else.
const COPPER: Color = Color::Rgb(0xc4, 0xa4, 0x84);

const INSET_X: u16 = 4;
const INSET_Y: u16 = 2;
const COLUMN: u16 = 72;
/// A full-width rule reads as a widget. This is ground under the name.
const RULE: u16 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Scan,
    Plan,
    Running,
}

pub struct Ui<'a> {
    pub scan: &'a Scan,
    pub stage: Stage,
    pub focus: usize,
    pub shell_only: bool,
    pub niri: bool,
    pub sddm: bool,
    pub login_niri: bool,
    pub optional: bool,
    pub run: Option<&'a Run>,
}

pub fn draw(frame: &mut Frame, ui: &Ui<'_>) {
    let area = frame.area();
    frame.render_widget(Clear, area);
    if area.width == 0 || area.height == 0 {
        return;
    }

    let width = column_width(area.width);
    let x = area.x.saturating_add(inset_x(area.width));
    let lines = header(ui, width);
    let header_pref = u16::try_from(lines.len()).unwrap_or(0);
    let keys = key_line(ui);
    let want_keys = keys.is_some();
    let body_natural = body_natural_rows(ui, width);
    let refusal = match ui.stage {
        Stage::Scan => refusal_rows(ui.scan, width),
        Stage::Plan | Stage::Running => 0,
    };
    let y_off = top_inset(
        area.height,
        header_pref
            .saturating_add(refusal)
            .saturating_add(u16::from(want_keys)),
    );
    let top = area.y.saturating_add(y_off);
    let avail = area.height.saturating_sub(y_off);
    let page = place_page(
        avail,
        header_pref,
        body_natural,
        refusal,
        want_keys,
        wants_lead_gap(ui.stage),
    );

    if page.header > 0 {
        let shown: Vec<_> = lines.into_iter().take(usize::from(page.header)).collect();
        frame.render_widget(Paragraph::new(shown), Rect::new(x, top, width, page.header));
    }
    let body_y = top
        .saturating_add(page.header)
        .saturating_add(page.lead_gap);
    if page.body > 0 {
        draw_body(frame, Rect::new(x, body_y, width, page.body), ui);
    }
    if let Some(keys) = keys {
        let keys_y = if page.keys_pinned {
            top.saturating_add(avail.saturating_sub(1))
        } else {
            body_y
                .saturating_add(page.body)
                .saturating_add(page.key_gap)
        };
        frame.render_widget(Paragraph::new(keys), Rect::new(x, keys_y, width, 1));
    }
}

/// Keys follow the last content line. They take the last visible row only when the page does not fit.
struct Page {
    header: u16,
    lead_gap: u16,
    body: u16,
    key_gap: u16,
    keys_pinned: bool,
}

fn place_page(
    avail: u16,
    header_pref: u16,
    body_natural: u16,
    refusal: u16,
    want_keys: bool,
    want_lead_gap: bool,
) -> Page {
    let keys = u16::from(want_keys);
    let lead = u16::from(want_lead_gap && body_natural > 0);
    let key_gap = keys;
    let needed = header_pref
        .saturating_add(lead)
        .saturating_add(body_natural)
        .saturating_add(key_gap)
        .saturating_add(keys);
    if needed <= avail {
        return Page {
            header: header_pref,
            lead_gap: lead,
            body: body_natural,
            key_gap,
            keys_pinned: false,
        };
    }
    let keys = keys.min(avail);
    let rest = avail.saturating_sub(keys);
    let refusal = refusal.min(rest);
    let header = header_pref.min(rest.saturating_sub(refusal));
    Page {
        header,
        lead_gap: 0,
        body: rest.saturating_sub(header),
        key_gap: 0,
        keys_pinned: keys > 0,
    }
}

fn wants_lead_gap(stage: Stage) -> bool {
    matches!(stage, Stage::Scan | Stage::Running)
}

fn inset_x(cols: u16) -> u16 {
    INSET_X.min(cols.saturating_sub(1))
}

fn top_inset(rows: u16, min_page: u16) -> u16 {
    if rows <= 1 {
        return 0;
    }
    let preferred = INSET_Y.min(rows.saturating_sub(1));
    preferred.min(rows.saturating_sub(min_page))
}

pub fn column_width(cols: u16) -> u16 {
    cols.saturating_sub(inset_x(cols)).clamp(1, COLUMN)
}

pub fn body_rows(rows: u16) -> u16 {
    let head = u16::try_from(header_lines(Stage::Running, 1, "running").len()).unwrap_or(1);
    let inset = top_inset(rows, head);
    let avail = rows.saturating_sub(inset);
    avail.saturating_sub(head.min(avail)).max(1)
}

fn header(ui: &Ui<'_>, width: u16) -> Vec<Line<'static>> {
    let status = match ui.run.and_then(Run::exit_code) {
        Some(code) => format!("exited {code}"),
        None => "running".to_string(),
    };
    header_lines(ui.stage, width, &status)
}

fn header_lines(stage: Stage, width: u16, status: &str) -> Vec<Line<'static>> {
    let name = Line::from(Span::styled(
        "Kanade",
        copper().add_modifier(Modifier::BOLD),
    ));
    let rule_len = usize::from(RULE.min(width.max(1)));
    let rule = Line::from(Span::styled("\u{2500}".repeat(rule_len), dim()));
    match stage {
        Stage::Scan => vec![name, rule, Line::from("A shell for niri.")],
        Stage::Plan => vec![name, rule],
        Stage::Running => vec![name, rule, Line::from(status.to_string())],
    }
}

fn copper() -> Style {
    Style::default().fg(COPPER)
}

fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

fn draw_body(frame: &mut Frame, area: Rect, ui: &Ui<'_>) {
    match ui.stage {
        Stage::Scan => draw_scan(frame, area, ui.scan),
        Stage::Plan => {
            frame.render_widget(Paragraph::new(plan_lines(ui, area.width)), area);
        }
        Stage::Running => {
            let lines = running_lines(ui.run, area.height, area.width);
            frame.render_widget(Paragraph::new(lines), area);
        }
    }
}

fn draw_scan(frame: &mut Frame, area: Rect, scan: &Scan) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let pairs: Vec<(&str, &str)> = scan.lines.iter().map(|line| split_fact(line)).collect();
    let label_width = pairs
        .iter()
        .map(|(label, _)| label.chars().count())
        .max()
        .unwrap_or(0);
    let label_w = u16::try_from(label_width)
        .unwrap_or(u16::MAX)
        .min(area.width);
    let value_x = label_w.saturating_add(3);
    let value_w = area.width.saturating_sub(value_x);

    let refusal_rows = refusal_rows(scan, area.width);
    let reserve = if refusal_rows == 0 {
        0
    } else {
        refusal_rows.saturating_add(1)
    };
    let facts_room = area.height.saturating_sub(reserve);

    let mut y = 0u16;
    for (label, value) in pairs {
        if y >= facts_room {
            break;
        }
        let rows = text_rows(value, value_w).min(facts_room - y);
        frame.render_widget(
            Paragraph::new(Span::styled(label.to_string(), dim())),
            Rect::new(area.x, area.y + y, label_w, 1),
        );
        if value_w > 0 && rows > 0 {
            frame.render_widget(
                Paragraph::new(value.to_string()).wrap(Wrap { trim: false }),
                Rect::new(area.x + value_x, area.y + y, value_w, rows),
            );
        }
        y = y.saturating_add(rows);
    }

    if scan.refusal.is_empty() || area.height == 0 {
        return;
    }
    let start = if y == 0 {
        0
    } else {
        y.saturating_add(1).min(area.height)
    };
    if start >= area.height {
        return;
    }
    let lines: Vec<Line> = scan
        .refusal
        .iter()
        .flat_map(|line| wrap_text(line, area.width))
        .map(|line| Line::from(Span::styled(line, copper())))
        .collect();
    frame.render_widget(
        Paragraph::new(lines),
        Rect::new(area.x, area.y + start, area.width, area.height - start),
    );
}

fn text_rows(text: &str, width: u16) -> u16 {
    let width = usize::from(width.max(1));
    let len = text.chars().count().max(1);
    u16::try_from(len.div_ceil(width))
        .unwrap_or(u16::MAX)
        .max(1)
}

fn split_fact(line: &str) -> (&str, &str) {
    line.split_once(": ").unwrap_or((line, ""))
}

fn plan_lines(ui: &Ui<'_>, width: u16) -> Vec<Line<'static>> {
    let lead = "Installs the shell, the unit, and the icon.";
    let mut lines: Vec<Line<'static>> =
        wrap_text(lead, width).into_iter().map(Line::from).collect();
    let mut push_choice = |focused, label: &str, state: &str| {
        lines.extend(choice_lines(focused, label, state, width));
    };
    push_choice(ui.focus == 0, "shell-only", on_off(ui.shell_only));
    push_choice(ui.focus == 1, "niri", on_off(ui.niri));
    push_choice(ui.focus == 2, "sddm", on_off(ui.sddm));
    let mut optional_at = 3;
    if ui.sddm {
        push_choice(
            ui.focus == 3,
            "login screen",
            if ui.login_niri { "niri" } else { "keep" },
        );
        optional_at = 4;
    }
    push_choice(
        ui.focus == optional_at,
        "optional packages",
        on_off(ui.optional),
    );
    lines.push(Line::from(""));
    let installed = if ui.niri {
        "niri is installed"
    } else {
        "niri is not installed"
    };
    lines.extend(wrap_text(installed, width).into_iter().map(dim_line));
    if ui.shell_only {
        lines.extend(
            wrap_text("Shell-only skips desktop packages and niri config; enabling niri or SDDM still installs niri.", width)
                .into_iter()
                .map(dim_line),
        );
    } else if ui.niri {
        let path = ui.scan.config.display();
        let niri =
            format!("niri config is installed only when {path} is missing, and never replaced");
        lines.extend(wrap_text(&niri, width).into_iter().map(dim_line));
    }
    if ui.sddm {
        lines.extend(
            wrap_text(
                "SDDM installs with niri, sets up the Kanade theme, and enables SDDM for the next boot only.",
                width,
            )
            .into_iter()
            .map(dim_line),
        );
    }
    lines.push(Line::from(""));
    lines.extend(
        wrap_text(&format!("helper: {}", ui.scan.helper), width)
            .into_iter()
            .map(dim_line),
    );
    if ui.scan.helper == "none" {
        lines.extend(
            wrap_text(
                "No AUR helper (paru or yay) found; install paru or yay before running the script.",
                width,
            )
            .into_iter()
            .map(dim_line),
        );
    }
    lines
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn choice_lines(focused: bool, label: &str, state: &str, width: u16) -> Vec<Line<'static>> {
    let style = if focused { Style::default() } else { dim() };
    let marker = if focused { ">" } else { " " };
    let prefix = format!("{marker}  ");
    let available = usize::from(width.max(1));
    let label_width = label.chars().count();
    let state_width = state.chars().count();
    if prefix.chars().count() + label_width + state_width + 3 <= available {
        return vec![Line::from(vec![
            Span::styled(marker, if focused { copper() } else { Style::default() }),
            Span::styled("  ", style),
            Span::styled(label.to_string(), style),
            Span::styled(" ".repeat(3), style),
            Span::styled(state.to_string(), style),
        ])];
    }
    let mut lines: Vec<Line<'static>> = wrap_text(label, width.saturating_sub(3).max(1))
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            Line::from(vec![
                Span::styled(
                    if index == 0 { marker } else { " " },
                    if index == 0 && focused {
                        copper()
                    } else {
                        Style::default()
                    },
                ),
                Span::styled("  ", style),
                Span::styled(text, style),
            ])
        })
        .collect();
    if let Some(last) = lines.last_mut() {
        let used = last.width();
        if used + state_width < available {
            last.spans.push(Span::styled(" ", style));
            last.spans.push(Span::styled(state.to_string(), style));
            return lines;
        }
    }
    lines.push(Line::from(vec![
        Span::styled("   ", style),
        Span::styled(state.to_string(), style),
    ]));
    lines
}

fn dim_line(text: impl Into<String>) -> Line<'static> {
    Line::from(Span::styled(text.into(), dim()))
}

fn running_lines(run: Option<&Run>, rows: u16, width: u16) -> Vec<Line<'static>> {
    let Some(run) = run else {
        return Vec::new();
    };
    let visual = visual_lines(&run.output_lines(), width);
    let start = visual.len().saturating_sub(usize::from(rows));
    visual.into_iter().skip(start).map(Line::from).collect()
}

fn visual_lines(lines: &[String], width: u16) -> Vec<String> {
    lines
        .iter()
        .flat_map(|line| wrap_text(line, width))
        .collect()
}

fn body_natural_rows(ui: &Ui<'_>, width: u16) -> u16 {
    match ui.stage {
        Stage::Scan => scan_body_rows(ui.scan, width),
        Stage::Plan => u16::try_from(plan_lines(ui, width).len()).unwrap_or(u16::MAX),
        Stage::Running => {
            let lines = ui.run.map(Run::output_lines).unwrap_or_default();
            u16::try_from(visual_lines(&lines, width).len()).unwrap_or(u16::MAX)
        }
    }
}

fn scan_body_rows(scan: &Scan, width: u16) -> u16 {
    let facts = fact_rows(scan, width);
    let refusal = refusal_rows(scan, width);
    if refusal == 0 {
        facts
    } else if facts == 0 {
        refusal
    } else {
        facts.saturating_add(1).saturating_add(refusal)
    }
}

fn fact_rows(scan: &Scan, width: u16) -> u16 {
    let pairs: Vec<(&str, &str)> = scan.lines.iter().map(|line| split_fact(line)).collect();
    let label_width = pairs
        .iter()
        .map(|(label, _)| label.chars().count())
        .max()
        .unwrap_or(0);
    let label_w = u16::try_from(label_width).unwrap_or(u16::MAX).min(width);
    let value_w = width.saturating_sub(label_w.saturating_add(3));
    pairs.iter().fold(0u16, |rows, (_, value)| {
        rows.saturating_add(text_rows(value, value_w))
    })
}

fn refusal_rows(scan: &Scan, width: u16) -> u16 {
    if scan.refusal.is_empty() || width == 0 {
        return 0;
    }
    scan.refusal.iter().fold(0u16, |rows, line| {
        rows.saturating_add(wrap_len(line, width))
    })
}

fn wrap_len(text: &str, width: u16) -> u16 {
    u16::try_from(wrap_text(text, width).len())
        .unwrap_or(u16::MAX)
        .max(1)
}

/// Break on a space when one fits. The column is the measure, not the terminal.
fn wrap_text(text: &str, width: u16) -> Vec<String> {
    let width = usize::from(width);
    if width == 0 {
        return Vec::new();
    }
    if text.is_empty() {
        return vec![String::new()];
    }
    let chars: Vec<char> = text.chars().collect();
    let mut rows = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars.len() - index <= width {
            rows.push(chars[index..].iter().collect());
            break;
        }
        let end = index + width;
        let break_at = chars[index..end].iter().rposition(|ch| *ch == ' ');
        if let Some(rel) = break_at.filter(|rel| *rel > 0) {
            rows.push(chars[index..index + rel].iter().collect());
            index += rel + 1;
        } else {
            rows.push(chars[index..end].iter().collect());
            index = end;
        }
    }
    rows
}

fn key_line(ui: &Ui<'_>) -> Option<Line<'static>> {
    match ui.stage {
        Stage::Scan if ui.scan.refusal.is_empty() => {
            Some(keys(&[("enter: plan", true), ("q: quit", false)]))
        }
        Stage::Scan => Some(keys(&[("q: quit", true)])),
        Stage::Plan => Some(keys(&[
            ("space: toggle", false),
            ("enter: run the script", true),
            ("q: quit", false),
        ])),
        Stage::Running if ui.run.is_some_and(Run::finished) => Some(keys(&[("q: close", true)])),
        Stage::Running => None,
    }
}

fn keys(items: &[(&str, bool)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, (text, primary)) in items.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled("    ", dim()));
        }
        let style = if *primary { Style::default() } else { dim() };
        spans.push(Span::styled((*text).to_string(), style));
    }
    Line::from(spans)
}
