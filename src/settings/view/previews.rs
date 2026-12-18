//! Miniatures share a coordinate system so only the chosen property changes between options.
use super::*;
use crate::config::{Appearance, Config, Transition};
use crate::island::motion::Mode;
use crate::look::{Corners, Finish, LockBackdrop, LockMedia, Tone};
use kanade_runtime::{Bitmap, Image};
use std::sync::Arc;
use std::time::Instant;

#[derive(PartialEq)]
struct LockSample {
    roles: theme::ThemeRoles,
    finish: Finish,
    tone: Tone,
    shape: Corners,
    backdrop: LockBackdrop,
    media: LockMedia,
    depth: bool,
    animated: bool,
    spectrum: bool,
    reduced: bool,
    clock: u32,
    layout: &'static str,
    widgets: &'static str,
    placement: &'static str,
    radius: u32,
    opacity: u32,
    spacing: u32,
    blur: bool,
    avatar: bool,
}

thread_local! {
    static LAST_LOCK: RefCell<Option<(LockSample, Arc<Bitmap>)>> = const { RefCell::new(None) };
    static LANDSCAPES: RefCell<Option<[Arc<Bitmap>; 2]>> = const { RefCell::new(None) };
}

pub(in crate::settings) fn release_previews() {
    LAST_LOCK.take();
    LANDSCAPES.take();
}

fn lock_bitmap(config: &Config) -> Option<Arc<Bitmap>> {
    // The file snapshot has the lock choices, but omits profile, scheduled tone and contrast resolution.
    let live = crate::config::get();
    let a = &live.appearance;
    let key = LockSample {
        roles: theme::island(),
        finish: a.finish,
        tone: a.tone,
        shape: a.shape,
        backdrop: config.lock_backdrop,
        media: config.lock_media,
        depth: config.lock_depth,
        animated: config.lock_animated,
        spectrum: config.lock_spectrum,
        reduced: config.island.motion == Mode::Reduced,
        clock: config.lock_clock_size,
        layout: config.lock_clock_layout,
        widgets: config.lock_widgets,
        placement: config.lock_placement,
        radius: a.radius,
        opacity: a.opacity,
        spacing: a.spacing,
        blur: a.blur_enabled,
        avatar: config.lock_avatar,
    };
    LAST_LOCK.with_borrow_mut(|last| {
        if let Some((sample, bitmap)) = last
            && *sample == key
        {
            return Some(Arc::clone(bitmap));
        }
        let picture = crate::lock::preview(config, a, key.roles, (960, 600))?;
        let bitmap = Arc::new(Bitmap::from_rgba(
            picture.width,
            picture.height,
            picture.rgba,
        ));
        *last = Some((key, Arc::clone(&bitmap)));
        Some(bitmap)
    })
}

pub(super) fn lock_preview(config: &Config, roles: &Palette) -> Box<dyn Widget> {
    let Some(bitmap) = lock_bitmap(config) else {
        return Box::new(notice("Lock screen preview unavailable", roles.warning));
    };
    let width = (content() - 196.0).min(if short_window() { 230.4 } else { 371.2 });
    let detail = |label: String| {
        Text::new(label)
            .size(theme::text::BODY)
            .color(roles.graphite)
    };
    let caption = Column::new(children![
        Text::new("Lock preview")
            .size(theme::text::BODY_LARGE)
            .weight(theme::text::SEMIBOLD)
            .color(roles.ink),
        detail(format!("{} clock", humanized(config.lock_clock_layout))),
        detail(format!("{} px", config.lock_clock_size)),
        detail(format!("{} placement", humanized(config.lock_placement))),
    ])
    .gap(8.0);
    Box::new(
        Row::new(children![
            Rectangle::new()
                .width(width)
                .height(width / 1.6)
                .fill(Image::contain_bitmap(bitmap))
                .border(1.0, roles.rule),
            caption,
        ])
        .width(content())
        .gap(20.0)
        .align(Center),
    )
}

fn block(x: f32, y: f32, w: f32, h: f32, color: Color) -> Rectangle {
    Rectangle::new()
        .width(w)
        .height(h)
        .translate(x, y)
        .fill(color)
}

// Two landscapes with different silhouettes keep a moving edge visible in either tone.
fn landscape(tone: Tone) -> Arc<Bitmap> {
    const W: u32 = 480;
    const H: u32 = 240;
    let p = Palette::notebook(tone);
    let mut pixels = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        let y = y as f32 / H as f32;
        let sky = theme::mix(p.paper, p.cobalt, y * 0.65);
        for x in 0..W {
            let x = x as f32 / W as f32;
            let x = if tone == Tone::Dark { 1.0 - x } else { x };
            let color = if y > 0.90 - 0.32 * x {
                p.ink
            } else if y > 0.42 + (x - 0.32).abs() * 0.72 {
                p.link
            } else if (2.0 * (x - 0.72)).powi(2) + (y - 0.32).powi(2) < 0.13_f32.powi(2) {
                p.warning
            } else {
                sky
            };
            pixels.extend([color.red(), color.green(), color.blue(), color.alpha()]);
        }
    }
    Arc::new(Bitmap::from_rgba(W, H, pixels))
}

fn landscapes() -> [Arc<Bitmap>; 2] {
    LANDSCAPES.with_borrow_mut(|cache| {
        cache
            .get_or_insert_with(|| [landscape(Tone::Light), landscape(Tone::Dark)])
            .clone()
    })
}

#[derive(Default)]
struct Playback {
    run: Option<(Transition, Instant, &'static str)>,
    reverse: bool,
}

impl Playback {
    fn replay(&mut self) {
        self.run = None;
        self.reverse = !self.reverse;
        kanade_runtime::request_frame();
    }

    fn frame(&mut self, choice: Transition, now: Instant, reduced: bool) -> (&'static str, f32) {
        if self.run.is_some_and(|(last, _, _)| last != choice) {
            self.run = None;
        }
        let (_, start, kind) = *self.run.get_or_insert_with(|| {
            let kind = if choice.kind == "random" {
                use std::hash::{BuildHasher, RandomState};
                let mut choices = Transition::KINDS
                    .iter()
                    .copied()
                    .filter(|&k| !matches!(k, "random" | "simple"));
                let index = RandomState::new().hash_one(now) as usize % choices.clone().count();
                choices.nth(index).unwrap_or("fade")
            } else {
                choice.kind
            };
            (choice, now, kind)
        });
        let elapsed = now.saturating_duration_since(start);
        let progress = if reduced || elapsed >= choice.duration {
            1.0
        } else {
            elapsed.as_secs_f32() / choice.duration.as_secs_f32()
        };
        (kind, progress)
    }
}

pub(super) fn transition_preview(settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    thread_local! {
        static PLAYER: RefCell<Playback> = RefCell::default();
    }
    let reduced = crate::config::get().island.motion == Mode::Reduced;
    let (image, effect) = PLAYER.with_borrow_mut(|player| {
        let (kind, progress) = player.frame(
            settings.read.transition,
            kanade_runtime::clock::now(),
            reduced,
        );
        if progress < 1.0 {
            kanade_runtime::request_frame();
        }
        let [light, dark] = landscapes();
        let (from, to) = if player.reverse {
            (dark, light)
        } else {
            (light, dark)
        };
        let image = Image::transition(from, to, kind, progress, (0.5, 0.5));
        (image, kind)
    });
    let replay = text_button(
        "replay wallpaper.transition".into(),
        if reduced {
            "Swap preview images"
        } else {
            "Replay wallpaper transition"
        },
        if reduced { "Swap images" } else { "Replay" },
        settings,
        roles,
        || PLAYER.with_borrow_mut(Playback::replay),
    );
    let detail = if reduced {
        "Reduced motion".to_owned()
    } else {
        format!(
            "{} · {} ms",
            humanized(effect),
            settings.read.transition.duration.as_millis()
        )
    };
    let width = (content() - 196.0).min(if short_window() { 176.0 } else { 288.0 });
    let caption = Column::new(children![
        Text::new("Transition preview")
            .size(theme::text::BODY)
            .weight(theme::text::SEMIBOLD)
            .color(roles.ink),
        Text::new(detail)
            .size(theme::text::LABEL)
            .color(roles.graphite),
        replay,
    ])
    .gap(6.0);
    let picture = Rectangle::new()
        .width(width)
        .height(width * 0.5)
        .fill(image)
        .border(1.0, roles.rule);
    Box::new(
        Row::new(children![picture, caption])
            .width(content())
            .gap(16.0)
            .align(Center),
    )
}

pub(super) fn tone_preview(option: &str) -> Box<dyn Widget> {
    let p = Palette::preview(Tone::named(option));
    let mut layers = children![
        block(0.0, 0.0, 116.0, 54.0, p.paper).border(1.0, p.graphite),
        block(1.0, 1.0, 33.0, 52.0, p.inset),
        block(6.0, 7.0, 19.0, 4.0, p.ink),
        block(5.0, 17.0, 25.0, 8.0, p.paper),
        block(5.0, 17.0, 2.0, 8.0, p.cobalt),
        block(10.0, 20.0, 16.0, 2.0, p.link),
        block(10.0, 31.0, 12.0, 2.0, p.graphite),
        block(10.0, 42.0, 17.0, 2.0, p.graphite),
        block(41.0, 7.0, 40.0, 5.0, p.ink),
        block(41.0, 17.0, 67.0, 1.0, p.rule),
        block(41.0, 34.0, 67.0, 1.0, p.rule),
    ];
    for (y, on) in [(22.0, true), (39.0, false)] {
        layers.push(Box::new(block(41.0, y, 23.0, 3.0, p.ink)));
        layers.push(Box::new(block(41.0, y + 5.0, 37.0, 2.0, p.graphite)));
        layers.push(Box::new(
            block(93.0, y, 15.0, 8.0, if on { p.cobalt } else { p.graphite }).radius(4.0),
        ));
        layers.push(Box::new(
            block(if on { 101.0 } else { 94.0 }, y + 1.0, 6.0, 6.0, p.paper).radius(3.0),
        ));
    }
    Box::new(Stack::new(layers).width(116.0).height(54.0))
}

// Called in the isolated process above because the shell reads its installed appearance.

fn finish_metrics(a: &Appearance) -> (f32, f32, f32) {
    (
        theme::corner(a, a.finish, 48.0),
        crate::pane::fill_opacity(a, crate::appearance::active_roles(a, a.tone)),
        theme::space::scaled_for(24.0, a),
    )
}

pub(super) fn custom_finish() -> Box<dyn Widget> {
    let live = crate::config::get();
    let a = &live.appearance;
    let (radius, _, gap) = finish_metrics(a);
    let shell = if a.finish == theme::finish() {
        theme::island()
    } else {
        crate::appearance::island_roles(a.finish, a.tone)
    };
    let desktop = theme::roles();
    let mut layers = children![
        block(0.0, 0.0, 320.0, 116.0, desktop.surface),
        block(80.0, 0.0, 80.0, 116.0, desktop.primary),
        block(160.0, 0.0, 80.0, 116.0, desktop.ring()),
        block(240.0, 0.0, 80.0, 116.0, desktop.edge()),
        crate::pane::layer(crate::pane::Pane {
            width: 300.0,
            height: 96.0,
            radius,
            united: None
        })
        .translate(10.0, 10.0),
        block(42.0, 40.0, 36.0, 36.0, shell.primary).radius(18.0),
        block(54.0, 51.0, 4.0, 14.0, shell.on_primary),
        block(62.0, 51.0, 4.0, 14.0, shell.on_primary),
        block(78.0 + gap, 54.0 - gap * 0.3, 100.0, 8.0, shell.on_surface),
        block(
            78.0 + gap,
            56.0 + gap * 0.3,
            68.0,
            5.0,
            shell.on_surface_variant
        ),
    ];
    for (i, h) in [12.0, 24.0, 32.0, 16.0, 24.0].into_iter().enumerate() {
        layers.push(Box::new(block(
            178.0 + 2.0 * gap + i as f32 * 9.0,
            58.0 - h / 2.0,
            5.0,
            h,
            shell.on_surface,
        )));
    }
    Box::new(
        Column::new(children![Stack::new(layers).width(320.0).height(116.0)])
            .width(content())
            .align(Center),
    )
}

pub(super) struct StudioPreview {
    pub shell: theme::ThemeRoles,
    pub end: Color,
    opacity: f32,
    axis: [f32; 2],
    grain: f32,
    radius: f32,
    gap: f32,
    subtitle: String,
    font: String,
    scale: f32,
    shadow: bool,
}

impl StudioPreview {
    pub fn new(a: &Appearance) -> Self {
        let shell = crate::appearance::active_roles(a, a.tone);
        let opacity = crate::pane::fill_opacity(a, shell);
        let effects = theme::pane_effects(a, shell, opacity);
        let (end, axis, grain) = effects.map_or((shell.surface, [0.0; 2], 0.0), |effect| {
            (
                effect.end,
                effect.axis,
                effect.grain * (1.0 - 0.25 * shell.edge_balance().abs()),
            )
        });
        Self {
            shell,
            end,
            opacity,
            axis,
            grain,
            radius: theme::corner(a, a.finish, 48.0).min(48.0),
            gap: theme::space::scaled_for(16.0, a),
            font: a.font.clone().unwrap_or_else(|| theme::FONT.into()),
            scale: a.scale as f32 / 100.0,
            shadow: a.finish != Finish::Paper,
            subtitle: format!(
                "{} · {} · {:.0}% opacity",
                humanized(a.finish.name()),
                a.tone.name(),
                opacity * 100.0
            ),
        }
    }

    // pane::layer reads live settings. Use pane.wgsl's flat path with draft colors
    // and resolved alpha, without requesting compositor blur inside Settings.
    fn pane_values(&self, width: f32, height: f32) -> Vec<[f32; 4]> {
        let rgba = |color, alpha| {
            let [r, g, b] = theme::channels(color);
            [r, g, b, alpha]
        };
        let [x, y] = self.axis;
        let span = (x.abs() * width + y.abs() * height).max(f32::EPSILON);
        let mut values = vec![[0.0; 4]; 13];
        values[0][0] = self.radius.min(height / 2.0);
        values[4] = rgba(self.shell.surface, self.opacity);
        if !self.shadow {
            let rule = self.shell.outline;
            values[7] = rgba(rule, f32::from(rule.alpha()) / 255.0);
        }
        values[10] = rgba(self.end, 1.0);
        values[11] = [x / span, y / span, self.grain, 1.0];
        values
    }

    pub fn pane(&self, width: f32, height: f32) -> Rectangle {
        Rectangle::new()
            .width(width)
            .height(height)
            .radius(self.radius.min(height / 2.0))
            .shader(crate::pane::shader().clone())
            .shader_values(self.pane_values(width, height))
    }

    pub fn island(&self, name: &str) -> Box<dyn Widget> {
        let width = content();
        let shell = self.shell;
        let pause = Stack::new(children![
            block(0.0, 0.0, 36.0, 36.0, shell.primary).radius(18.0),
            block(12.0, 11.0, 4.0, 14.0, shell.on_primary),
            block(20.0, 11.0, 4.0, 14.0, shell.on_primary),
        ])
        .width(36.0)
        .height(36.0);
        let height = (48.0 * self.scale + 16.0).max(96.0);
        let labels = Rectangle::new()
            .width(width - 144.0 - 2.0 * self.gap)
            .height(height - 12.0)
            .align_child(Start, Center)
            .child(
                Column::new(children![
                    Text::new(if name.trim().is_empty() {
                        "Now playing"
                    } else {
                        name
                    })
                    .font(&self.font)
                    .size(theme::text::TITLE * self.scale)
                    .weight(theme::text::SEMIBOLD)
                    .color(shell.on_surface)
                    .elide(),
                    Text::new(self.subtitle.clone())
                        .font(&self.font)
                        .size(theme::text::LABEL * self.scale)
                        .color(shell.on_surface_variant)
                        .elide(),
                ])
                .gap(4.0),
            );
        let bars = [10.0, 22.0, 30.0, 16.0, 24.0]
            .into_iter()
            .map(|h| {
                Box::new(
                    Rectangle::new()
                        .width(4.0)
                        .height(h)
                        .radius(2.0)
                        .fill(shell.on_surface),
                ) as Box<dyn Widget>
            })
            .collect();
        let pane = self.pane(width, height);
        let pane = if self.shadow {
            pane.shadow(
                kanade_runtime::Shadow::drop(theme::SHADOW_AMBIENT)
                    .blur(8.0)
                    .offset(0.0, 3.0),
            )
        } else {
            pane
        };
        Box::new(
            pane.align_child(Center, Center).child(
                Row::new(children![
                    pause,
                    labels,
                    Row::new(bars).gap(4.0).align(Center)
                ])
                .gap(self.gap)
                .align(Center),
            ),
        )
    }
}

fn finish_scene(finish: Finish, a: &Appearance) -> StudioPreview {
    let mut candidate = a.clone();
    candidate.finish = finish;
    StudioPreview::new(&candidate)
}

pub(super) fn finish_preview(option: &str, a: &Appearance) -> Box<dyn Widget> {
    let finish = Finish::named(option);
    let scene = finish_scene(finish, a);
    let shell = scene.shell;
    let desktop = crate::appearance::roles(a.tone);
    let mut layers = children![
        block(0.0, 0.0, 116.0, 54.0, desktop.surface),
        block(18.0, 0.0, 38.0, 54.0, desktop.ring()),
        block(56.0, 0.0, 60.0, 54.0, desktop.card()),
        block(86.0, 0.0, 30.0, 54.0, desktop.edge()),
        scene.pane(98.0, 30.0).translate(9.0, 12.0),
        block(18.0, 20.0, 14.0, 14.0, shell.primary).radius(7.0),
        block(22.0, 24.0, 2.0, 6.0, shell.on_primary),
        block(26.0, 24.0, 2.0, 6.0, shell.on_primary),
        block(37.0, 22.0, 32.0, 4.0, shell.on_surface),
        block(37.0, 29.0, 22.0, 3.0, shell.on_surface_variant),
    ];
    for (i, h) in [6.0, 12.0, 16.0, 8.0, 12.0].into_iter().enumerate() {
        layers.push(Box::new(block(
            77.0 + i as f32 * 4.0,
            27.0 - h / 2.0,
            2.0,
            h,
            shell.on_surface,
        )));
    }
    Box::new(Stack::new(layers).width(116.0).height(54.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_layout_and_widgets_invalidate_cached_pixels() {
        let mut cfg = Config {
            lock_clock_layout: "classic",
            lock_widgets: "none",
            ..Default::default()
        };
        let mut previous = lock_bitmap(&cfg).unwrap();
        for (layout, widgets) in [
            ("stacked", "none"),
            ("compact", "none"),
            ("compact", "both"),
        ] {
            cfg.lock_clock_layout = layout;
            cfg.lock_widgets = widgets;
            let next = lock_bitmap(&cfg).unwrap();
            assert!(!Arc::ptr_eq(&previous, &next));
            assert!(Arc::ptr_eq(&next, &lock_bitmap(&cfg).unwrap()));
            previous = next;
        }
        cfg.lock_placement = "right";
        assert!(!Arc::ptr_eq(&previous, &lock_bitmap(&cfg).unwrap()));
    }

    #[test]
    fn lock_preview_reuses_pixels_until_visible_settings_change() {
        let mut cfg = Config::default();
        let first = lock_bitmap(&cfg).unwrap();
        assert!(Arc::ptr_eq(&first, &lock_bitmap(&cfg).unwrap()));
        let mut previous = first;
        for mode in [LockMedia::Off, LockMedia::Details, LockMedia::Controls] {
            cfg.lock_media = mode;
            let next = lock_bitmap(&cfg).unwrap();
            assert!(previous.pixels != next.pixels);
            previous = next;
        }
        for (depth, animated, spectrum) in [
            (true, false, false),
            (true, true, false),
            (true, true, true),
        ] {
            cfg.lock_depth = depth;
            cfg.lock_animated = animated;
            cfg.lock_spectrum = spectrum;
            let next = lock_bitmap(&cfg).unwrap();
            assert!(previous.pixels != next.pixels);
            assert!(Arc::ptr_eq(&next, &lock_bitmap(&cfg).unwrap()));
            previous = next;
        }
        for mode in [
            LockBackdrop::Wallpaper,
            LockBackdrop::Dimmed,
            LockBackdrop::Solid,
        ] {
            cfg.lock_backdrop = mode;
            let next = lock_bitmap(&cfg).unwrap();
            assert!(previous.pixels != next.pixels);
            previous = next;
        }
    }

    #[test]
    fn releasing_previews_drops_cached_pixels_and_allows_reopening() {
        let cfg = Config::default();
        let lock = Arc::downgrade(&lock_bitmap(&cfg).unwrap());
        let pair = landscapes().each_ref().map(Arc::downgrade);
        assert!(lock.upgrade().is_some());
        for (cached, current) in pair.iter().zip(landscapes()) {
            assert!(Arc::ptr_eq(&cached.upgrade().unwrap(), &current));
        }

        release_previews();
        assert!(lock.upgrade().is_none());
        assert!(pair.iter().all(|bitmap| bitmap.upgrade().is_none()));
        release_previews();

        assert!(lock_bitmap(&cfg).is_some());
        let [light, dark] = landscapes();
        assert!(light.pixels != dark.pixels);
    }

    #[test]
    fn transition_tracks_duration_replay_choice_and_reduced_motion() {
        use std::time::Duration;
        let start = Instant::now();
        let mut player = Playback::default();
        let mut choice = Transition {
            kind: "ripple",
            duration: Duration::from_millis(600),
        };
        assert_eq!(player.frame(choice, start, false), ("ripple", 0.0));
        let half = start + choice.duration / 2;
        assert_eq!(player.frame(choice, half, false), ("ripple", 0.5));
        assert_eq!(player.frame(choice, half, true).1, 1.0);
        assert_eq!(player.frame(choice, start + choice.duration, false).1, 1.0);
        player.replay();
        assert!(player.reverse);
        assert_eq!(player.frame(choice, start, false).1, 0.0);
        choice.kind = "outline";
        assert_eq!(player.frame(choice, half, false), ("outline", 0.0));
        choice.duration = Duration::ZERO;
        assert_eq!(player.frame(choice, half, false).1, 1.0);
    }

    #[test]
    fn replay_keeps_one_native_effect_for_the_entire_run() {
        use std::time::Duration;
        let mut player = Playback::default();
        let start = Instant::now();
        for &kind in Transition::KINDS {
            let choice = Transition {
                kind,
                duration: Duration::from_secs(1),
            };
            player.replay();
            let (selected, progress) = player.frame(choice, start, false);
            assert_eq!(progress, 0.0);
            assert_ne!(selected, "random");
            if kind == "random" {
                assert_ne!(selected, "simple");
            }
            assert!(Transition::KINDS.contains(&selected));
            if kind != "random" {
                assert_eq!(selected, kind);
            }
            assert_eq!(
                player.frame(choice, start + choice.duration / 2, false),
                (selected, 0.5)
            );
        }
    }

    #[test]
    fn chooser_exposes_all_transitions_and_replay() {
        let setting = crate::config::setting("wallpaper.transition").unwrap();
        let crate::config::Kind::Choice(options, _) = &setting.kind else {
            panic!()
        };
        assert_eq!(options.names.len(), 14);
        assert_eq!(options.names, Transition::KINDS);
        for kind in ["liquid", "ink", "pixelate", "burn", "depth"] {
            assert!(options.names.contains(&kind));
        }
        let mut settings = Settings::default();
        let roles = Palette::notebook(Tone::Dark);
        for &kind in options.names {
            ring::begin();
            settings.read.transition.kind = kind;
            let (widget, beside) = control(&settings, setting, &roles);
            assert!(!beside);
            assert_eq!(fixed(widget.width()), content());
            assert!(ring::has_stop("choice wallpaper.transition"));
            assert!(ring::has_stop("replay wallpaper.transition"));
        }
    }

    #[test]
    fn studio_preview_uses_resolved_corners_and_custom_spacing() {
        let mut config = Config::default();
        config.appearance.profile = crate::look::Profile::Studio;
        config.appearance.shape = Corners::Square;
        config.appearance.spacing = 80;
        config.refresh_tone(43_200);
        let _output = theme::Output::for_test(config.clone());
        let (radius, _, gap) = finish_metrics(&config.appearance);
        assert_eq!(radius, 10.0);
        assert_eq!(radius, theme::panel_radius(48.0));
        assert_eq!(gap, 19.2);
        assert_eq!(gap, theme::space::scaled(24.0));
    }

    #[test]
    fn custom_finish_uses_auto_shape_then_explicit_geometry_and_opacity() {
        let mut a = Config::default().appearance;
        a.finish = Finish::Paper;
        a.shape = Corners::Square;
        assert_eq!(finish_metrics(&a), (0.0, 1.0, 24.0));
        a.radius = 48;
        a.opacity = 50;
        a.spacing = 120;
        assert_eq!(finish_metrics(&a), (48.0, 0.5, 28.8));
        a.finish = Finish::Blur;
        a.blur_enabled = true;
        let opacity = finish_metrics(&a).1;
        assert!(opacity == 0.5 || opacity == crate::pane::BLUR_FILL * 0.5);
        a.high_contrast = true;
        assert_eq!(finish_metrics(&a), (48.0, 1.0, 28.8));
    }

    #[test]
    fn finish_picker_and_live_shell_follow_tone() {
        use crate::config::{self, Kind};
        // Installing a live config affects every thread, so isolate this test from the suite.
        const CHILD: &str = "KANADE_TEST_PAPER_TONE";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "settings::view::previews::finish_picker_and_live_shell_follow_tone",
                ])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let Kind::Choice(options, _) = &config::setting("appearance.finish").unwrap().kind else {
            panic!()
        };
        assert_eq!(humanize(options, options.names[0]), "Mono");
        let mut cfg = config::Config::default();
        cfg.appearance.finish = Finish::Paper;
        for tone in [Tone::Light, Tone::Dark] {
            cfg.appearance.tone = tone;
            let preview = finish_preview("paper", &cfg.appearance);
            assert_eq!(fixed(preview.width()), 116.0);
            assert_eq!(fixed(preview.height()), 54.0);
            let expected = crate::appearance::island_roles(Finish::Paper, tone);
            assert_eq!(expected, Palette::notebook(tone).shell());
            config::install(cfg.clone());
            assert_eq!(theme::island(), expected);
            assert_eq!(theme::pane_rim(), expected.outline);
            assert_eq!(theme::panel_radius(32.0), 0.0);
            assert!(theme::contrast(theme::signals().critical, expected.track()) >= 4.5);
        }
        check_lock_sample();
        let overrides = "[output.external.appearance]\nshape='balanced'\nfinish='mono'\naccent='custom'\ncustom_accent='#fe4521'\ntone='dark'".parse::<toml::Table>().unwrap();
        assert!(config::apply_table(&mut cfg, &overrides).is_empty());
        cfg.appearance.high_contrast = true;
        let contrast = "[output.bright.appearance]\nfinish='blur'\ntone='light'"
            .parse::<toml::Table>()
            .unwrap();
        assert!(config::apply_table(&mut cfg, &contrast).is_empty());
        let mut desktop = cfg.clone();
        desktop.appearance.opacity = 50;
        desktop.appearance.blur_enabled = true;
        config::install(desktop);
        let active = config::get();
        assert_eq!(finish_metrics(&active.appearance).1, 1.0);
        assert_eq!(finish_sample(Finish::Blur, &active.appearance).1, 1.0);
        config::install(cfg);
        {
            let _output = theme::Output::enter("bright");
            let bright = config::on("bright");
            assert_eq!(bright.appearance.finish, Finish::Paper);
            let roles = theme::island();
            let frame =
                crate::lock::preview(&bright, &bright.appearance, roles, (640, 800)).unwrap();
            let plate = roles.surface_container;
            let at = (671 * 640 + 190) * 4;
            assert_eq!(
                &frame.rgba[at..at + 4],
                &[plate.red(), plate.green(), plate.blue(), 255]
            );
        }
        {
            let _output = theme::Output::enter("external");
            assert_eq!(theme::finish(), Finish::Mono);
            assert_eq!(theme::panel_radius(32.0), 10.0);
            assert_eq!(theme::body_radius(16.0), 10.0);
            let roles = theme::island();
            assert_ne!(roles.primary, roles.on_surface);
            assert!(theme::contrast(roles.primary, roles.on_primary) >= 7.0);
            let external = config::on("external");
            assert_eq!(external.appearance.shape, Corners::Balanced);
            let frame =
                crate::lock::preview(&external, &external.appearance, roles, (640, 800)).unwrap();
            let at = (380 * 640 + 320) * 4;
            assert_eq!(
                &frame.rgba[at..at + 3],
                &[
                    roles.primary.red(),
                    roles.primary.green(),
                    roles.primary.blue()
                ]
            );
        }
        assert_eq!(theme::finish(), Finish::Paper);
        assert_eq!(theme::panel_radius(32.0), 0.0);
        assert_eq!(theme::body_radius(16.0), 16.0);
    }

    fn check_lock_sample() {
        use crate::look::{Accent, Profile};
        let file = Config {
            lock_backdrop: LockBackdrop::Solid,
            ..Default::default()
        };
        let mut live = file.clone();
        live.appearance.profile = Profile::Notebook;
        live.appearance.finish = Finish::Paper;
        live.appearance.shape = Corners::Square;
        live.appearance.tone = Tone::Light;
        crate::config::install(live.clone());
        let mut last = lock_bitmap(&file).unwrap();
        let expected =
            crate::lock::preview(&live, &live.appearance, theme::island(), (960, 600)).unwrap();
        assert!(*last.pixels == expected.rgba);
        let mut changed = |cfg: &Config| {
            crate::config::install(cfg.clone());
            let next = lock_bitmap(&file).unwrap();
            assert!(last.pixels != next.pixels);
            assert!(Arc::ptr_eq(&next, &lock_bitmap(&file).unwrap()));
            last = next;
        };
        live.appearance.profile = Profile::Custom;
        live.appearance.shape = Corners::Rounded;
        changed(&live);
        live.appearance.shape = Corners::Balanced;
        changed(&live);
        for finish in [Finish::Mono, Finish::Blur, Finish::Paper] {
            live.appearance.finish = finish;
            live.appearance.accent = Accent::Wallpaper;
            changed(&live);
            live.appearance.accent = Accent::Custom;
            for hex in ["#008822", "#880022"] {
                live.appearance.custom_accent = Some(hex.into());
                changed(&live);
                let roles = theme::island();
                assert!(theme::contrast(roles.primary, roles.on_primary) >= 4.5);
            }
        }
    }

    #[test]
    fn studio_type_geometry_and_shadow_follow_the_draft() {
        let mut a = Appearance::default();
        a.font = Some("Noto Sans".into());
        a.scale = 150;
        a.spacing = 120;
        a.radius = 48;
        a.finish = Finish::Paper;
        let preview = StudioPreview::new(&a);
        assert_eq!(preview.font, "Noto Sans");
        assert_eq!(preview.scale, 1.5);
        assert_eq!(preview.radius, 48.0);
        assert_eq!(preview.gap, theme::space::scaled_for(16.0, &a));
        assert!(!preview.shadow);
        a.finish = Finish::Blur;
        assert!(StudioPreview::new(&a).shadow);
    }

    #[test]
    fn studio_gradient_matches_cardinal_pane_directions() {
        let mut a = Appearance::default();
        a.surface = Some("#000000".into());
        a.gradient_end = Some("#333333".into());
        for (angle, x, y) in [
            (0, 1.0, 0.0),
            (90, 0.0, 1.0),
            (180, -1.0, 0.0),
            (270, 0.0, -1.0),
        ] {
            a.gradient_angle = angle;
            let values = StudioPreview::new(&a).pane_values(320.0, 96.0);
            let [dx, dy, _, _] = values[11];
            assert!(
                (dx * 320.0 - x).abs() < 1e-6 && (dy * 96.0 - y).abs() < 1e-6,
                "{angle}°"
            );
        }
    }

    #[test]
    fn studio_resolves_unsafe_gradient_and_respects_high_contrast() {
        let mut a = Appearance::default();
        a.surface = Some("#000000".into());
        a.foreground = Some("#ffffff".into());
        a.gradient_end = a.foreground.clone();
        a.opacity = 50;
        let preview = StudioPreview::new(&a);
        assert_ne!(preview.end, Color::from("#ffffff"));
        assert!(theme::contrast(preview.shell.on_surface, preview.end) >= 4.5);
        assert_eq!(
            preview.opacity,
            crate::pane::fill_opacity(&a, preview.shell)
        );
        a.high_contrast = true;
        let high = StudioPreview::new(&a);
        assert_eq!(high.end, high.shell.surface);
        assert_eq!(high.opacity, 1.0);
        assert_eq!(fixed(high.island(&"x".repeat(80)).width()), content());
    }

    #[test]
    fn studio_grain_uses_resolved_strength_and_stops_in_high_contrast() {
        let mut a = Appearance::default();
        a.surface = Some("#000000".into());
        a.foreground = Some("#ffffff".into());
        a.noise = 100;
        let scene = StudioPreview::new(&a);
        let values = scene.pane_values(320.0, 96.0);
        let effects = theme::pane_effects(&a, scene.shell, scene.opacity).unwrap();
        assert!(values[11][2] > 0.0);
        assert!(values[11][2] <= effects.grain);
        a.high_contrast = true;
        let high = StudioPreview::new(&a).pane_values(320.0, 96.0);
        assert_eq!(high[11][2], 0.0);
        assert_eq!(high[4][3], 1.0);
    }

    fn finish_sample(finish: Finish, a: &Appearance) -> (theme::ThemeRoles, f32) {
        let scene = finish_scene(finish, a);
        (scene.shell, scene.opacity)
    }

    #[test]
    fn finish_preview_matches_settled_shell_for_requested_tone_and_accent() {
        use crate::look::Accent;

        for (tone, other) in [(Tone::Light, Tone::Dark), (Tone::Dark, Tone::Light)] {
            let mut cfg = Config::default();
            cfg.island.motion = Mode::Reduced;
            cfg.appearance.finish = Finish::Mono;
            cfg.appearance.tone = other;
            let _ambient = theme::Output::for_test(cfg.clone());
            cfg.appearance.tone = tone;
            cfg.appearance.custom_accent = Some("#fe4521".into());
            for accent in [Accent::Finish, Accent::Custom] {
                cfg.appearance.accent = accent;
                for finish in [Finish::Mono, Finish::Paper, Finish::Blur] {
                    let (preview, _) = finish_sample(finish, &cfg.appearance);
                    let mut selected = cfg.clone();
                    selected.appearance.finish = finish;
                    let _output = theme::Output::for_test(selected);
                    assert_eq!(preview, theme::island(), "{finish:?} {tone:?} {accent:?}");
                }
            }
        }
    }

    fn finish_preview_radius(finish: Finish, a: &Appearance) -> f32 {
        finish_scene(finish, a).pane_values(98.0, 30.0)[0][0]
    }

    #[test]
    fn display_preview_corners_follow_shape_overrides_and_reset() {
        let mut config = Config::default();
        let table = "[appearance]\nshape='rounded'\n[output.external.appearance]\nshape='square'"
            .parse()
            .unwrap();
        assert!(crate::config::apply_table(&mut config, &table).is_empty());
        let external = config.on("external");
        for finish in [Finish::Mono, Finish::Blur, Finish::Paper] {
            assert_eq!(finish_preview_radius(finish, &external.appearance), 0.0);
            assert_eq!(finish_preview_radius(finish, &config.appearance), 15.0);
        }
        config.outputs.remove("external");
        let reset = config.on("external");
        assert_eq!(finish_preview_radius(Finish::Mono, &reset.appearance), 15.0);
    }

    #[test]
    fn finish_cards_use_the_candidate_finish_and_shared_opacity() {
        let mut cfg = Config::default();
        cfg.island.motion = Mode::Reduced;
        let a = &mut cfg.appearance;
        a.finish = Finish::Mono;
        a.opacity = 60;
        a.blur_enabled = true;
        a.shape = Corners::Finish;
        for (finish, radius) in [
            (Finish::Mono, 15.0),
            (Finish::Paper, 0.0),
            (Finish::Blur, 15.0),
        ] {
            let preview = finish_preview(finish.name(), a);
            assert_eq!(
                (fixed(preview.width()), fixed(preview.height())),
                (116.0, 54.0)
            );
            assert_eq!(finish_preview_radius(finish, a), radius);
            let (roles, alpha) = finish_sample(finish, a);
            let mut selected = Config::default();
            selected.island.motion = Mode::Reduced;
            selected.appearance = a.clone();
            selected.appearance.finish = finish;
            let _output = theme::Output::for_test(selected);
            assert_eq!(theme::faded(roles.surface, alpha), crate::pane::body_fill());
        }
        a.blur_enabled = false;
        assert_eq!(finish_sample(Finish::Blur, a).1, 0.6);
        a.opacity = 50;
        a.tone = Tone::Dark;
        a.gradient_end = Some("#ffffff".into());
        a.noise = 100;
        let (roles, alpha) = finish_sample(Finish::Paper, a);
        assert!(alpha > 0.5);
        cfg.appearance.finish = Finish::Paper;
        let _output = theme::Output::for_test(cfg);
        assert_eq!(theme::faded(roles.surface, alpha), crate::pane::body_fill());
    }
}
