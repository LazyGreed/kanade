use std::fmt::Write;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use kanade_runtime::{Bitmap, Image, clock, draw_svg, request_frame};

use super::controls::save_number;
use super::transitions::{Easing, Leg};
use super::*;
use crate::atomic;
use crate::config::{self, Choices};
use crate::island::motion::Mode;

const MODES: Choices = Choices::labeled(&["spring", "bezier"], &[("bezier", "Cubic Bézier")]);
const DEFAULT: [f32; 4] = [0.25, 0.1, 0.25, 1.0];
const PAD: f32 = 14.0;
const HEIGHT: f32 = 164.0;

const NAME: &str = "studio preset name";
const MAX_PRESETS: usize = 8;
const MAX_BYTES: u64 = 4096;
type Curves = Vec<(String, Easing)>;

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && name.chars().count() <= 16
        && !name.chars().any(char::is_control)
}

fn valid_curve(curve: Easing) -> bool {
    match curve {
        Easing::Spring(d) => (0.2..=1.0).contains(&d),
        Easing::Bezier(points) => points.into_iter().all(|v| (0.0..=1.0).contains(&v)),
    }
}

fn preset_path() -> io::Result<PathBuf> {
    let home = std::env::var("HOME").ok();
    config::base("XDG_STATE_HOME", ".local/state", home.as_deref())
        .map(|dir| dir.join("kanade/studio.json"))
        .ok_or(io::ErrorKind::NotFound.into())
}

fn load_presets(path: &Path) -> io::Result<Curves> {
    let file = match std::fs::File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let curves: Curves = serde_json::from_slice(&bytes)?;
    if curves.len() > MAX_PRESETS
        || curves.iter().enumerate().any(|(i, (name, curve))| {
            !valid_name(name) || !valid_curve(*curve) || curves[..i].iter().any(|(n, _)| n == name)
        })
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(curves)
}

fn write_presets(path: &Path, curves: &Curves) -> io::Result<()> {
    atomic::write(path, &serde_json::to_vec(curves)?, atomic::Mode::Private)
}

fn change_preset(
    curves: &mut Curves,
    name: &str,
    curve: Option<Easing>,
) -> Result<(), &'static str> {
    if !valid_name(name) {
        return Err("Use 1 to 16 characters for the preset name.");
    }
    let existing = curves.iter().position(|(n, _)| n == name);
    match (existing, curve) {
        (_, Some(value)) if !valid_curve(value) => {
            return Err("Curve is outside the supported range.");
        }
        (Some(i), Some(value)) => curves[i].1 = value,
        (Some(i), None) => {
            curves.remove(i);
        }
        (None, None) => return Err("Enter the name of a saved preset to delete it."),
        (None, Some(_)) if curves.len() >= MAX_PRESETS => {
            return Err("Eight presets saved. Replace or delete one first.");
        }
        (None, Some(value)) => curves.push((name.to_owned(), value)),
    }
    Ok(())
}

struct Presets {
    curves: Option<Curves>,
    busy: bool,
    message: &'static str,
}

impl Service for Presets {
    const LISTENS: bool = !cfg!(test);

    fn new() -> Self {
        Self {
            curves: None,
            busy: true,
            message: "Loading presets…",
        }
    }

    fn listen() {
        let result = preset_path().and_then(|path| load_presets(&path));
        let mut state = Self::write();
        state.busy = false;
        state.message = if result.is_ok() {
            ""
        } else {
            "Could not read studio.json. Check the file and restart Kanade."
        };
        state.curves = result.ok();
    }
}

fn edit_preset(name: String, curve: Option<Easing>) {
    let mut state = Presets::write();
    if state.busy {
        return;
    }
    let Some(mut next) = state.curves.clone() else {
        return;
    };
    if let Err(message) = change_preset(&mut next, name.trim(), curve) {
        state.message = message;
        return;
    }
    state.busy = true;
    state.message = "Saving presets…";
    let worker = std::thread::Builder::new()
        .name("studio-save".into())
        .spawn(move || {
            let saved = preset_path().and_then(|path| write_presets(&path, &next));
            let mut state = Presets::write();
            state.busy = false;
            if saved.is_ok() {
                state.curves = Some(next);
                state.message = if curve.is_some() {
                    "Preset saved."
                } else {
                    "Preset deleted."
                };
            } else {
                state.message = "Could not save presets. Your library is unchanged.";
            }
        });
    if worker.is_err() {
        state.busy = false;
        state.message = "Could not start saving presets.";
    }
}

fn restore(name: &str, curve: Easing) {
    TextInput::set_text(NAME, name);
    update(|s| {
        s.drag = None;
        s.damping = None;
        s.cubic = matches!(curve, Easing::Bezier(_));
        if let Easing::Bezier(handles) = curve {
            s.handles = handles;
        }
    });
    if let Easing::Spring(damping) = curve {
        save_number("animation.damping", (damping * 100.0).round() as u64);
    }
}

fn preset_rows(curve: Easing, settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let state = Presets::read();
    let mut items = Vec::new();
    if let Some(curves) = &state.curves {
        items.push(readonly(
            "Preset name · Saving an existing name replaces it".into(),
            roles,
        ));
        let mut edits = vec![text_field(NAME, 168.0, "Preset name", roles, move |name| {
            edit_preset(name, Some(curve))
        })];
        edits.push(text_button(
            "studio save".into(),
            "Save preset",
            "Save preset",
            settings,
            roles,
            move || edit_preset(TextInput::text(NAME), Some(curve)),
        ));
        if !curves.is_empty() {
            edits.push(text_button(
                "studio delete".into(),
                "Delete preset",
                "Delete preset",
                settings,
                roles,
                || edit_preset(TextInput::text(NAME), None),
            ));
        }
        items.push(Box::new(flow(edits, content(), 6.0)));
        if !curves.is_empty() {
            let buttons = curves
                .iter()
                .enumerate()
                .map(|(index, (name, curve))| {
                    let curve = *curve;
                    let name = name.clone();
                    let kind = match curve {
                        Easing::Spring(_) => "Spring",
                        Easing::Bezier(_) => "Bézier",
                    };
                    let label = Text::new(format!("{name} · {kind}"))
                        .size(theme::text::BODY)
                        .weight(theme::text::SEMIBOLD)
                        .color(roles.ink);
                    let width = (fixed(Widget::width(&label)) + 16.0).min(content());
                    button(
                        Rectangle::new()
                            .width(width)
                            .height(30.0)
                            .align_child(Center, Center)
                            .semantics(|| {
                                Semantics::new(
                                    Role::Button,
                                    format!("Restore {kind} preset {name}"),
                                )
                            })
                            .padding(sides(8.0))
                            .child(label.elide()),
                        format!("studio restore {index}"),
                        move || restore(&name, curve),
                        Some(roles.graphite),
                        settings,
                        roles,
                    )
                })
                .collect();
            items.push(Box::new(flow(buttons, content(), 6.0)));
        }
    }
    if !state.message.is_empty() {
        items.push(readonly(state.message.into(), roles));
    }
    items
}

#[derive(Default)]
struct Studio {
    cubic: bool,
    handles: [f32; 4],
    drag: Option<(usize, [f32; 4])>,
    damping: Option<u32>,
    start: Option<Instant>,
    graph: Option<(Graph, Arc<Bitmap>)>,
}

thread_local! {
    static STUDIO: RefCell<Studio> = RefCell::new(Studio { handles: DEFAULT, ..Studio::default() });
}

pub(super) fn clear() {
    TextInput::set_text(NAME, "");
    STUDIO.replace(Studio {
        handles: DEFAULT,
        ..Studio::default()
    });
}

pub(super) fn easing(damping: f32) -> Easing {
    STUDIO.with_borrow(|s| {
        if s.cubic {
            Easing::Bezier(s.handles)
        } else {
            Easing::Spring(damping)
        }
    })
}

fn update(edit: impl FnOnce(&mut Studio)) {
    STUDIO.with_borrow_mut(|s| {
        edit(s);
        s.start = Some(clock::now());
    });
    request_frame();
}

#[derive(Clone, Copy, PartialEq)]
struct Graph {
    width: f32,
    easing: Easing,
    duration: Duration,
    ink: Color,
    guide: Color,
}

impl Graph {
    fn point(self, t: f32, value: f32) -> (f32, f32) {
        let span = match self.easing {
            Easing::Spring(_) => 1.6,
            Easing::Bezier(_) => 1.0,
        };
        (
            PAD + t * (self.width - 2.0 * PAD),
            HEIGHT - PAD - value * (HEIGHT - 2.0 * PAD) / span,
        )
    }

    fn drag(self, state: &mut Studio, x: f32, y: f32) {
        let [a, b, c, d] = state.handles;
        let distance = |t, value| {
            let (px, py) = self.point(t, value);
            (px - x).hypot(py - y)
        };
        let first = if distance(a, b) <= distance(c, d) {
            0
        } else {
            2
        };
        let (index, _) = *state.drag.get_or_insert((first, state.handles));
        state.handles[index] = ((x - PAD) / (self.width - 2.0 * PAD)).clamp(0.0, 1.0);
        state.handles[index + 1] = ((HEIGHT - PAD - y) / (HEIGHT - 2.0 * PAD)).clamp(0.0, 1.0);
    }

    fn end_drag(state: &mut Studio, released: bool) {
        if let Some((_, original)) = state.drag.take()
            && !released
        {
            state.handles = original;
        }
    }

    fn span(self) -> Duration {
        match self.easing {
            Easing::Spring(damping) => self.duration.div_f32(damping.max(0.2)),
            Easing::Bezier(_) => self.duration,
        }
    }

    fn bitmap(self, leg: Leg, start: Instant) -> Option<Arc<Bitmap>> {
        STUDIO.with_borrow_mut(|s| {
            if let Some((key, bitmap)) = &s.graph && *key == self { return Some(bitmap.clone()); }
            let width = self.width;
            let (left, bottom) = self.point(0.0,0.0);
            let (right, top) = self.point(1.0,1.0);
            let mut path = format!("M{left} {bottom}");
            let span = self.span();
            for i in 1..=128 {
                let t = i as f32/128.0;
                let (x,y) = self.point(t, leg.at(start + span.mul_f32(t)));
                write!(path, "L{x} {y}").unwrap();
            }
            let mut guides = format!("M{left} {top}H{right}");
            if let Easing::Bezier([a,b,c,d]) = self.easing {
                let (x,y) = self.point(a,b);
                let (u,v) = self.point(c,d);
                write!(guides,"M{left} {bottom}L{x} {y}M{right} {top}L{u} {v}").unwrap();
            }
            let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{HEIGHT}" fill="none"><path d="{guides}" stroke="{}"/><path d="{path}" stroke="{}" stroke-width="2"/></svg>"#, self.guide.hex(), self.ink.hex());
            let (w,h,rgba) = draw_svg(svg.as_bytes(), width*2.0)?;
            let bitmap = Arc::new(Bitmap::from_rgba(w,h,rgba));
            s.graph = Some((self,bitmap.clone()));
            Some(bitmap)
        })
    }

    fn view(self, roles: &Palette, reduced: bool) -> Stack {
        let now = clock::now();
        let span = self.span();
        let start = STUDIO.with_borrow(|s| s.start.unwrap_or(now));
        let leg = Leg::preview(self.easing, self.duration, start);
        let mut plot = Rectangle::new().width(self.width).height(HEIGHT);
        if let Some(bitmap) = self.bitmap(leg, start) {
            plot = plot.fill(Image::contain_bitmap(bitmap));
        }
        let mut layers = children![plot];
        if let Easing::Bezier([a, b, c, d]) = self.easing {
            for (x, y) in [self.point(a, b), self.point(c, d)] {
                layers.push(Box::new(
                    Rectangle::new()
                        .width(14.0)
                        .height(14.0)
                        .radius(7.0)
                        .fill(roles.paper)
                        .border(2.0, roles.ink)
                        .translate(x - 7.0, y - 7.0),
                ));
            }
            layers.push(Box::new(
                Rectangle::new()
                    .width(self.width)
                    .height(HEIGHT)
                    .identity("bezier handles")
                    .cursor(Cursor::Grab)
                    .semantics(|| Semantics::new(Role::Item, "Bézier handles"))
                    .on_drag(move |p| update(|s| self.drag(s, p.x, p.y)))
                    .on_drag_end(|released| update(|s| Self::end_drag(s, released))),
            ));
        }
        let elapsed = now.saturating_duration_since(start);
        if !reduced && elapsed < span && STUDIO.with_borrow(|s| s.start.is_some()) {
            let (x, y) = self.point(elapsed.as_secs_f32() / span.as_secs_f32(), leg.at(now));
            layers.push(Box::new(
                Rectangle::new()
                    .width(10.0)
                    .height(10.0)
                    .radius(5.0)
                    .fill(roles.cobalt)
                    .translate(x - 5.0, y - 5.0),
            ));
            request_frame();
        }
        Stack::new(layers).width(self.width).height(HEIGHT)
    }
}

fn damping_slider(percent: u32, roles: &Palette) -> Box<dyn Widget> {
    let width = content();
    let travel = width - 2.0 * PAD;
    let x = PAD + travel * (percent as f32 - 20.0) / 80.0;
    let slider = Rectangle::new()
        .width(width)
        .height(36.0)
        .identity("studio damping")
        .cursor(Cursor::Grab)
        .semantics(|| Semantics::new(Role::Item, "Spring damping").content(format!("{percent}%")))
        .on_drag(move |p| {
            update(|s| {
                s.damping = Some(
                    (20.0 + 80.0 * (p.x - PAD) / travel)
                        .round()
                        .clamp(20.0, 100.0) as u32,
                )
            })
        })
        .on_drag_end(|released| {
            let value = STUDIO.with_borrow_mut(|s| s.damping.take());
            if released && let Some(value) = value {
                save_number("animation.damping", value.into());
            }
            update(|_| {});
        })
        .child(
            Stack::new(children![
                Rectangle::new()
                    .width(travel)
                    .height(2.0)
                    .translate(PAD, 17.0)
                    .fill(roles.graphite),
                Rectangle::new()
                    .width(16.0)
                    .height(16.0)
                    .radius(8.0)
                    .translate(x - 8.0, 10.0)
                    .fill(roles.cobalt)
            ])
            .width(width)
            .height(36.0),
        );
    let token = ring::register(Stop::new("studio damping").step(move |step| {
        save_number(
            "animation.damping",
            (percent as i32 + step).clamp(20, 100) as u64,
        );
        update(|_| {});
    }));
    outlined(slider, token, None, roles)
}

pub(super) fn rows(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let reduced = config::get().island.motion == Mode::Reduced;
    let damping = STUDIO.with_borrow(|s| {
        s.damping
            .map_or(settings.read.island.damping, |d| d as f32 / 100.0)
    });
    let curve = easing(damping);
    let graph = Graph {
        width: content(),
        easing: curve,
        duration: settings.read.animation_timings().surface_change,
        ink: roles.cobalt,
        guide: roles.graphite,
    };
    let mode = if matches!(curve, Easing::Spring(_)) {
        "spring"
    } else {
        "bezier"
    };
    let mut actions = vec![segmented(
        "studio easing".into(),
        &MODES,
        mode,
        settings,
        roles,
        true,
        |choice| update(|s| s.cubic = choice == "bezier"),
    )];
    if !reduced {
        actions.push(text_button(
            "studio replay".into(),
            "Replay",
            "Replay",
            settings,
            roles,
            || update(|_| {}),
        ));
    }
    let mut items = children![
        section_heading("Animation Studio", roles),
        flow(actions, content(), 8.0),
        graph.view(roles, reduced)
    ];
    if reduced {
        items.push(readonly(
            "Reduced motion is on. Replay and Settings transitions are off.".into(),
            roles,
        ));
    }
    match curve {
        Easing::Spring(_) => {
            let percent = (damping * 100.0).round() as u32;
            items.push(readonly(
                format!("Damping {percent}% · Release to save a custom shell spring"),
                roles,
            ));
            items.push(damping_slider(percent, roles));
        }
        Easing::Bezier(handles) => {
            items.push(readonly(
                "Drag either handle. This curve applies to Settings until you close the window."
                    .into(),
                roles,
            ));
            let mut fields = Vec::new();
            for (index, label) in ["X1", "Y1", "X2", "Y2"].into_iter().enumerate() {
                let token =
                    ring::register(Stop::new(format!("studio {label}")).step(move |step| {
                        update(|s| {
                            s.handles[index] =
                                (s.handles[index] + step as f32 * 0.01).clamp(0.0, 1.0);
                        })
                    }));
                let field = Rectangle::new()
                    .width(78.0)
                    .height(32.0)
                    .align_child(Center, Center)
                    .semantics(|| {
                        Semantics::new(Role::Item, label).content(format!("{:.2}", handles[index]))
                    })
                    .child(
                        Text::new(format!("{label} {:.2}", handles[index]))
                            .size(theme::text::LABEL)
                            .color(roles.ink),
                    );
                fields.push(outlined(field, token, Some(roles.graphite), roles));
            }
            fields.push(text_button(
                "studio reset".into(),
                "Reset curve",
                "Reset curve",
                settings,
                roles,
                || update(|s| s.handles = DEFAULT),
            ));
            items.push(Box::new(flow(fields, content(), 6.0)));
        }
    }
    items.extend(preset_rows(curve, settings, roles));
    children![
        Column::new(items)
            .width(content())
            .gap(theme::space::scaled(6.0))
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_round_trip_and_reject_damaged_state() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("kanade-studio-presets-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("studio.json");
        assert!(load_presets(&path).unwrap().is_empty());
        let curves = vec![
            ("Quiet".into(), Easing::Spring(0.95)),
            ("Déclic".into(), Easing::Bezier(DEFAULT)),
        ];
        write_presets(&path, &curves).unwrap();
        assert_eq!(load_presets(&path).unwrap(), curves);
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        for bad in [
            r#"[["x",{"Spring":0.19}]]"#,
            r#"[["x",{"Bezier":[0,0,1,1.1]}]]"#,
            r#"[["x",{"Spring":1}],["x",{"Spring":0.5}]]"#,
            r#"[[" ",{"Spring":1}]]"#,
            "[",
            &format!("[]{}", " ".repeat(MAX_BYTES as usize)),
        ] {
            std::fs::write(&path, bad).unwrap();
            assert!(load_presets(&path).is_err());
        }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn full_library_allows_replacement_and_deletion() {
        let mut curves = Vec::new();
        let spring = Some(Easing::Spring(0.2));
        for bad in ["", "two\nlines", "longer than sixteen"] {
            assert!(change_preset(&mut curves, bad, spring).is_err());
        }
        assert!(change_preset(&mut curves, "bad", Some(Easing::Spring(f32::NAN))).is_err());
        for i in 0..MAX_PRESETS {
            change_preset(&mut curves, &i.to_string(), spring).unwrap();
        }
        assert!(change_preset(&mut curves, "extra", spring).is_err());
        change_preset(&mut curves, "0", Some(Easing::Bezier(DEFAULT))).unwrap();
        assert_eq!(curves[0].1, Easing::Bezier(DEFAULT));
        change_preset(&mut curves, "0", None).unwrap();
        assert_eq!(curves.len(), MAX_PRESETS - 1);
    }

    #[test]
    fn handle_drag_stays_on_one_control_and_cancel_restores_the_curve() {
        let graph = Graph {
            width: 400.0,
            easing: Easing::Bezier(DEFAULT),
            duration: Duration::from_millis(180),
            ink: Color::BLACK,
            guide: Color::TRANSPARENT,
        };
        let mut state = Studio {
            handles: DEFAULT,
            ..Studio::default()
        };
        let (x, y) = graph.point(DEFAULT[2], DEFAULT[3]);
        graph.drag(&mut state, x, y);
        graph.drag(&mut state, -10.0, HEIGHT + 10.0);
        assert_eq!(state.handles, [DEFAULT[0], DEFAULT[1], 0.0, 0.0]);
        Graph::end_drag(&mut state, false);
        assert_eq!(state.handles, DEFAULT);
        graph.drag(&mut state, graph.width, HEIGHT);
        Graph::end_drag(&mut state, true);
        assert_eq!(state.handles, [1.0, 0.0, DEFAULT[2], DEFAULT[3]]);
        assert!(state.drag.is_none());
    }
}
