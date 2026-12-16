use std::fmt::Write;
use std::sync::Arc;
use std::time::Instant;

use kanade_runtime::{Bitmap, Image, clock, draw_svg, request_frame};

use super::controls::save_number;
use super::transitions::{Easing, Leg};
use super::*;
use crate::config::{self, Choices};
use crate::island::motion::Mode;

const MODES: Choices = Choices::labeled(&["spring", "bezier"], &[("bezier", "Cubic Bézier")]);
const DEFAULT: [f32; 4] = [0.25, 0.1, 0.25, 1.0];
const PAD: f32 = 14.0;
const HEIGHT: f32 = 164.0;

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
    children![
        Column::new(items)
            .width(content())
            .gap(theme::space::scaled(6.0))
    ]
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
