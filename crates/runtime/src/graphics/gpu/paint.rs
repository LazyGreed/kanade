use std::collections::BTreeMap;

use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko::{Fill, Mix};
use vello::wgpu::Texture;

use crate::graphics::renderer::Command;
use crate::graphics::{Area, BezierPath, Corners, Transform};

use super::Gpu;
use super::bounds::{Bounds, GroupBounds};
use super::convert::bezier;
use super::pass::Scissor;
use super::quads::{Clip, Clips};
use super::shade::Material;
use super::texture;

#[derive(Default)]
struct Batch {
    scene: Scene,
    bounds: Bounds,
}

// The vendored Vello scales tile and command buffers with target area. Keep dense
// scenes (including repeated clip paths around dot-matrix text) at canvas size.
const MAX_CROPPED_PATHS: u32 = 8;

impl Batch {
    fn can_crop(&self) -> bool {
        self.scene.encoding().n_paths <= MAX_CROPPED_PATHS
    }

    fn include(&mut self, command: &Command, clips: &[BezierPath]) {
        // A command can encode no paths, leaving the batch at the crop limit.
        if self.can_crop() {
            self.bounds.include(command, clips);
        }
    }

    fn take_size(&mut self, width: u32, height: u32) -> (u32, u32) {
        let bounds = std::mem::take(&mut self.bounds);
        if self.can_crop() {
            bounds.size(width, height)
        } else {
            (width, height)
        }
    }
}

/*
 * rectangles, borders and letters go to the quads, anything else to vello;
 * whichever was gathering is drawn first when the other takes over, so
 * everything still lands on the canvas in order
 */
impl Gpu {
    // draws each command over what the commands before it left on the canvas
    pub(super) fn run(&mut self, commands: Vec<Command>, canvas: &Texture) {
        if !crate::timing::enabled() {
            return self.run_clipped(commands, canvas, Clips::default());
        }

        let mut counts = Routes::default();
        counts.count(&commands, false);
        self.run_clipped(commands, canvas, Clips::default());
        eprintln!(
            "gpu quads {} canvas {} own_canvas {} vello_batches {} vello {:?} nested {:?}",
            counts.quads,
            counts.canvas,
            counts.own_canvas,
            self.painting,
            counts.vello,
            counts.nested
        );
    }

    fn run_clipped(&mut self, commands: Vec<Command>, canvas: &Texture, clips: Clips) {
        let mut scene = Batch::default();

        self.gather(commands, canvas, clips, &mut scene);

        self.flush(&mut scene, canvas);
    }

    fn gather(
        &mut self,
        commands: Vec<Command>,
        canvas: &Texture,
        clips: Clips,
        scene: &mut Batch,
    ) {
        for command in commands {
            match route(&command) {
                Route::Canvas => {
                    self.quads.group_bounds = None;
                    self.flush(scene, canvas);

                    self.change_canvas(command, canvas);
                }

                Route::OwnCanvas => {
                    self.flush(scene, canvas);

                    self.draw_on_own_canvas(command, canvas, clips);
                }

                Route::QuadClip(clip) => {
                    let Command::Clip { commands, .. } = command else {
                        unreachable!("only clips are routed as quad clips");
                    };

                    self.gather(commands, canvas, clips.within(clip), scene);
                }

                Route::Quads => {
                    self.paint_pending_vello(scene, canvas);

                    self.add_to_quads(command, clips, canvas);
                }

                Route::Vello => {
                    self.quads.group_bounds = None;
                    self.add_to_vello(scene, command, canvas, clips);
                }
            }
        }
    }

    // runs a cut or shader on what the canvas holds so far
    fn change_canvas(&mut self, command: Command, canvas: &Texture) {
        match command {
            Command::Cut {
                path,
                transform,
                strength,
            } => self.cut(canvas, &path, transform, strength),

            Command::Shader {
                shader,
                values,
                area,
                path,
                transform,
            } => self.shade(
                canvas,
                Material {
                    shader: &shader,
                    values: &values,
                },
                area,
                path.as_ref(),
                transform,
            ),

            _ => unreachable!("only cuts and shaders change the canvas"),
        }
    }

    /*
     * a faded group is drawn on its own canvas and laid down faded as one, so
     * where its parts overlap they don't show through each other; a clip holding
     * a cut or shader is drawn apart too, so those only see the clip's drawing
     */
    fn draw_on_own_canvas(&mut self, command: Command, canvas: &Texture, clips: Clips) {
        let (commands, opacity, clipped_to) = match command {
            Command::Group { commands, opacity } => (commands, opacity, None),

            Command::Clip {
                area,
                radius,
                transform,
                commands,
            } => (commands, 1.0, Some((area, radius, transform))),

            _ => unreachable!("only groups and clips are drawn on their own canvas"),
        };

        let own = self.take_canvas(canvas.width(), canvas.height());

        // A nested canvas replaces the parent's bounds, leaving the parent unscissored.
        self.quads.group_bounds =
            (clipped_to.is_none() && opacity.is_finite()).then(GroupBounds::new);
        self.run_clipped(commands, &own, clips);
        let bounds = self.quads.group_bounds.take();
        let scissor = if let Some((area, radius, transform)) = clipped_to {
            let rect = clip_scissor(area, radius, transform, canvas.width(), canvas.height());
            if rect.is_some_and(|s| s.rect[2] == 0 || s.rect[3] == 0) {
                self.give_back(own);
                return;
            }
            if rect.is_none()
                && let Some(path) = area.trace(radius)
            {
                if crate::timing::enabled() {
                    eprintln!(
                        "gpu clip trim area {area:?} radius {radius:?} transform {transform:?}"
                    );
                }
                self.trim(&own, &path, transform);
            }
            rect
        } else {
            bounds
                .and_then(|bounds| bounds.scissor(canvas.width(), canvas.height()))
                .map(|rect| Scissor {
                    rect,
                    fractional_bounds: None,
                })
        };

        self.composite.run_scissored(
            &self.device,
            self.frame.acquire(&self.device),
            &texture::view(&own),
            &texture::view(canvas),
            [opacity, 0.0, 0.0, 0.0],
            scissor,
        );

        self.give_back(own);
    }

    // route only sends commands here that move and scale without turning
    fn add_to_quads(&mut self, command: Command, clips: Clips, canvas: &Texture) {
        match command {
            Command::Rectangle {
                area,
                radius,
                transform,
                color,
            } => {
                let scale = transform.even_scale().unwrap_or(1.0);

                let area = device_area(area, transform);

                self.quads
                    .rectangle(area, radius.map(|corner| corner * scale), color, clips);
            }

            Command::Border {
                area,
                radius,
                thickness,
                transform,
                color,
            } => {
                let scale = transform.even_scale().unwrap_or(1.0);

                let area = device_area(area, transform);

                self.quads.border(
                    area,
                    radius.map(|corner| corner * scale),
                    thickness * scale,
                    color,
                    clips,
                );
            }

            Command::Glyph {
                face,
                id,
                size,
                color,
                x,
                y,
            } => self.quads.letter_in_order(
                &self.device,
                &self.queue,
                canvas,
                &mut self.frame,
                face,
                id,
                size,
                color,
                x,
                y,
                clips,
            ),

            Command::Transition {
                frame,
                area,
                radius,
                transform,
            } => {
                self.note_shown(&frame.from);
                self.note_shown(&frame.to);
                self.quads.transition(
                    &self.device,
                    &self.queue,
                    frame,
                    area,
                    radius,
                    transform,
                    clips,
                );
            }

            Command::Image {
                image,
                transform,
                area,
                radius,
                clip_transform,
                ..
            } => {
                self.note_shown(&image);

                // the image's own pixels, stretched by its transform onto the canvas
                let size = Area::new(0.0, 0.0, image.width() as f32, image.height() as f32);

                let placement = device_area(size, transform);

                let shape = device_clip(area, radius, clip_transform);

                let clips = match shape {
                    Some(shape) => clips.within(shape),
                    None => clips,
                };

                self.quads
                    .picture(&self.device, &self.queue, &image, placement, clips);
            }

            _ => unreachable!("only rectangles, borders, letters and images go to the quads"),
        }
    }

    // vello's drawing so far goes down first, so the quads land on top of it
    fn paint_pending_vello(&mut self, batch: &mut Batch, canvas: &Texture) {
        if !batch.scene.encoding().is_empty() {
            let size = batch.take_size(canvas.width(), canvas.height());
            self.paint(&mut batch.scene, canvas, size);
        } else {
            batch.bounds = Bounds::default();
        }
    }

    // and the other way round, with the quads' clip handed to vello
    fn add_to_vello(
        &mut self,
        batch: &mut Batch,
        command: Command,
        canvas: &Texture,
        clips: Clips,
    ) {
        self.quads
            .draw(&self.device, &self.queue, canvas, &mut self.frame);

        let mut paths = Vec::new();

        for clip in [clips.outer, clips.inner].into_iter().flatten() {
            // an empty clip shows nothing of what is inside it
            let Some(path) = clip.area.trace(clip.radius) else {
                return;
            };

            paths.push(path);
        }

        batch.include(&command, &paths);
        let scene = &mut batch.scene;
        for path in &paths {
            scene.push_layer(
                Fill::NonZero,
                Mix::Normal,
                1.0,
                Affine::IDENTITY,
                &bezier(path),
            );
        }

        self.add(scene, command, canvas);

        for _ in &paths {
            scene.pop_layer();
        }
    }

    fn flush(&mut self, scene: &mut Batch, canvas: &Texture) {
        self.quads
            .draw(&self.device, &self.queue, canvas, &mut self.frame);

        self.paint_pending_vello(scene, canvas);
    }
}

// where a command is drawn, decided before anything is drawn
enum Route {
    // cuts and shaders work on what the canvas already holds
    Canvas,

    // a faded group, or a clip holding a cut or shader
    OwnCanvas,

    // a clip the quads apply themselves, its commands routed like any others
    QuadClip(Clip),

    // rectangles, borders, letters and images that move and scale without turning
    Quads,

    // paths, gradients, shadows, and anything turned or stretched
    Vello,
}

fn route(command: &Command) -> Route {
    match command {
        Command::Cut { .. } | Command::Shader { .. } => Route::Canvas,

        Command::Group { .. } => Route::OwnCanvas,

        Command::Clip { commands, .. } if needs_own_canvas(commands) => Route::OwnCanvas,

        Command::Clip {
            area,
            radius,
            transform,
            ..
        } => match device_clip(*area, *radius, *transform) {
            Some(clip) => Route::QuadClip(clip),

            // a rotated clip is left to vello, with everything inside it
            None => Route::Vello,
        },

        Command::Rectangle { transform, .. } | Command::Border { transform, .. } => {
            if transform.even_scale().is_some() {
                Route::Quads
            } else {
                Route::Vello
            }
        }

        Command::Glyph { .. } | Command::Transition { .. } => Route::Quads,

        Command::Image {
            transform,
            clip_transform,
            ..
        } => {
            if straight(*transform) && clip_transform.even_scale().is_some() {
                Route::Quads
            } else {
                Route::Vello
            }
        }

        Command::Fill { .. }
        | Command::Gradient { .. }
        | Command::Stroke { .. }
        | Command::Shadow { .. }
        | Command::InnerShadow { .. } => Route::Vello,
    }
}

// Only walk the command tree a second time when frame tracing is enabled.
#[derive(Default)]
struct Routes {
    quads: usize,
    canvas: usize,
    own_canvas: usize,
    vello: BTreeMap<&'static str, usize>,
    nested: BTreeMap<&'static str, usize>,
}

impl Routes {
    fn count(&mut self, commands: &[Command], in_vello: bool) {
        for command in commands {
            // Vello clips take their entire subtree through Gpu::add, bypassing route.
            let destination = if in_vello {
                Route::Vello
            } else {
                route(command)
            };
            match destination {
                Route::Quads => self.quads += 1,
                Route::Canvas => self.canvas += 1,
                Route::OwnCanvas => self.own_canvas += 1,
                Route::QuadClip(_) => {}
                Route::Vello => {
                    let kinds = if in_vello {
                        &mut self.nested
                    } else {
                        &mut self.vello
                    };
                    *kinds.entry(command_name(command)).or_default() += 1;
                }
            }
            if let Command::Group { commands, .. } | Command::Clip { commands, .. } = command {
                self.count(commands, matches!(destination, Route::Vello));
            }
        }
    }
}

fn command_name(command: &Command) -> &'static str {
    match command {
        Command::Rectangle { .. } => "Rectangle",
        Command::Border { .. } => "Border",
        Command::Glyph { .. } => "Glyph",
        Command::Fill { .. } => "Fill",
        Command::Gradient { .. } => "Gradient",
        Command::Stroke { .. } => "Stroke",
        Command::Image { .. } => "Image",
        Command::Shadow { .. } => "Shadow",
        Command::InnerShadow { .. } => "InnerShadow",
        Command::Group { .. } => "Group",
        Command::Clip { .. } => "Clip",
        Command::Transition { .. } => "Transition",
        Command::Cut { .. } => "Cut",
        Command::Shader { .. } => "Shader",
    }
}

// Keep GPU-only commands out of Vello even under rotated clips.
fn needs_own_canvas(commands: &[Command]) -> bool {
    commands.iter().any(|command| match command {
        Command::Cut { .. } | Command::Shader { .. } | Command::Transition { .. } => true,
        Command::Group { commands, .. } | Command::Clip { commands, .. } => {
            needs_own_canvas(commands)
        }
        _ => false,
    })
}

// moves and scales without turning or flipping, each side may scale differently
fn straight(transform: Transform) -> bool {
    let turned = transform.kx != 0.0 || transform.ky != 0.0;
    let flipped = transform.sx <= 0.0 || transform.sy <= 0.0;

    !turned && !flipped
}

fn device_area(area: Area, transform: Transform) -> Area {
    Area::new(
        area.x * transform.sx + transform.tx,
        area.y * transform.sy + transform.ty,
        area.width * transform.sx,
        area.height * transform.sy,
    )
}

// Unlike group bounds, these edges define coverage. Padding would leak clipped pixels.
fn clip_scissor(
    area: Area,
    radius: Corners,
    transform: Transform,
    width: u32,
    height: u32,
) -> Option<Scissor> {
    if radius.continuous
        || radius.to_array() != [0.0; 4]
        || !straight(transform)
        || area.width <= 0.0
        || area.height <= 0.0
    {
        return None;
    }

    // Match trim's f64 affine applied to the f32 endpoints from Area::trace.
    let edge = |value: f32, scale: f32, offset: f32, limit: u32| {
        let pixel = f64::from(value) * f64::from(scale) + f64::from(offset);
        pixel
            .is_finite()
            .then(|| pixel.clamp(0.0, f64::from(limit)) as f32)
    };
    let x = edge(area.x, transform.sx, transform.tx, width)?;
    let y = edge(area.y, transform.sy, transform.ty, height)?;
    let right = edge(area.x + area.width, transform.sx, transform.tx, width)?;
    let bottom = edge(area.y + area.height, transform.sy, transform.ty, height)?;
    let edges = [x, y, right, bottom];
    let fractional = edges.iter().any(|v| v.fract() != 0.0);
    let left = x.floor() as u32;
    let top = y.floor() as u32;
    Some(Scissor {
        rect: [
            left,
            top,
            right.ceil() as u32 - left,
            bottom.ceil() as u32 - top,
        ],
        fractional_bounds: fractional.then_some(edges),
    })
}

fn device_clip(area: Area, radius: Corners, transform: Transform) -> Option<Clip> {
    let scale = transform.even_scale()?;

    Some(Clip {
        area: device_area(area, transform),
        radius: radius.map(|corner| corner * scale),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::{Color, PathBuilder};

    #[test]
    fn clip_scissor_uses_exact_device_edges_without_padding() {
        let area = Area::new(1.5, 2.0, 10.0, 6.0);
        let transform = Transform::from_row(2.0, 0.0, 0.0, 3.0, 4.0, -1.0);
        assert_eq!(
            clip_scissor(area, Corners::default(), transform, 80, 60),
            Some(Scissor {
                rect: [7, 5, 20, 18],
                fractional_bounds: None
            })
        );
    }

    #[test]
    fn clip_scissor_clamps_partial_and_fully_offscreen_rectangles() {
        let scissor = |x| {
            clip_scissor(
                Area::new(x, 4.0, 20.0, 20.0),
                Corners::default(),
                Transform::IDENTITY,
                30,
                16,
            )
            .map(|s| s.rect)
        };
        assert_eq!(scissor(-5.0), Some([0, 4, 15, 12]));
        assert_eq!(scissor(40.0), Some([30, 4, 0, 12]));
    }

    #[test]
    fn clip_scissor_keeps_settings_scroll_area_fractional_top() {
        let area = Area::new(227.0, 130.08401, 693.0, 512.916);
        let clip = clip_scissor(area, Corners::default(), Transform::IDENTITY, 1000, 700).unwrap();
        assert_eq!(clip.rect, [227, 130, 693, 513]);
        assert_eq!(
            clip.fractional_bounds,
            Some([227.0, 130.08401, 920.0, 643.0])
        );
    }

    #[test]
    fn clip_scissor_rounds_outward_even_with_both_edges_in_one_pixel() {
        let area = Area::new(1.0, 2.0, 0.25, 0.5);
        let transform = Transform::from_translate(0.5, 0.25);
        let clip = clip_scissor(area, Corners::default(), transform, 80, 60).unwrap();
        assert_eq!(clip.rect, [1, 2, 1, 1]);
        assert_eq!(clip.fractional_bounds, Some([1.5, 2.25, 1.75, 2.75]));
    }

    #[test]
    fn clip_scissor_preserves_trim_for_unsupported_edges() {
        let area = Area::new(1.0, 2.0, 10.0, 6.0);
        let square = Corners::default();
        for transform in [
            Transform::from_rotate(45.0),
            Transform::from_scale(-1.0, 1.0),
            Transform::from_translate(f32::NAN, 0.0),
        ] {
            assert_eq!(clip_scissor(area, square, transform, 80, 60), None);
        }
        let continuous = Corners {
            continuous: true,
            ..square
        };
        assert_eq!(
            clip_scissor(area, continuous, Transform::IDENTITY, 80, 60),
            None
        );
        let rounded = Corners {
            bottom_left: 1.0,
            ..square
        };
        assert_eq!(
            clip_scissor(area, rounded, Transform::IDENTITY, 80, 60),
            None
        );
    }

    fn rectangle(transform: Transform) -> Command {
        Command::Rectangle {
            area: Area::new(0.0, 0.0, 20.0, 20.0),
            radius: Corners::from(0.0),
            transform,
            color: Color::WHITE,
        }
    }

    fn clip(transform: Transform, commands: Vec<Command>) -> Command {
        Command::Clip {
            area: Area::new(0.0, 0.0, 20.0, 20.0),
            radius: Corners::from(0.0),
            transform,
            commands,
        }
    }

    #[test]
    fn trace_routes_children_of_groups_and_quad_clips_individually() {
        let mut counts = Routes::default();
        let commands = [Command::Group {
            opacity: 0.5,
            commands: vec![clip(
                Transform::IDENTITY,
                vec![
                    rectangle(Transform::IDENTITY),
                    rectangle(Transform::from_rotate(45.0)),
                    rectangle(Transform::from_scale(1.0, 2.0)),
                ],
            )],
        }];
        counts.count(&commands, false);
        assert_eq!(counts.own_canvas, 1);
        assert_eq!(counts.quads, 1);
        assert_eq!(counts.vello, BTreeMap::from([("Rectangle", 2)]));
        assert!(counts.nested.is_empty());
    }

    #[test]
    fn trace_separates_rotated_clip_from_forced_vello_descendants() {
        let mut counts = Routes::default();
        let commands = [clip(
            Transform::from_rotate(45.0),
            vec![Command::Group {
                opacity: 0.5,
                commands: vec![rectangle(Transform::IDENTITY)],
            }],
        )];
        counts.count(&commands, false);
        assert_eq!(counts.quads, 0);
        assert_eq!(counts.own_canvas, 0);
        assert_eq!(counts.vello, BTreeMap::from([("Clip", 1)]));
        assert_eq!(
            counts.nested,
            BTreeMap::from([("Group", 1), ("Rectangle", 1)])
        );
    }

    fn dot(batch: &mut Batch, x: f32, clips: &[BezierPath]) {
        let mut path = PathBuilder::new();
        path.arc(x, 34.0, 1.0, 0.0, 360.0);
        path.close();
        fill(batch, path.finish().unwrap(), clips);
    }

    fn fill(batch: &mut Batch, path: BezierPath, clips: &[BezierPath]) {
        let command = Command::Fill {
            path,
            transform: Transform::IDENTITY,
            color: Color::WHITE,
        };
        batch.include(&command, clips);
        for clip in clips {
            batch.scene.push_layer(
                Fill::NonZero,
                Mix::Normal,
                1.0,
                Affine::IDENTITY,
                &bezier(clip),
            );
        }
        let Command::Fill {
            path,
            transform,
            color,
        } = command
        else {
            unreachable!()
        };
        super::super::shape::fill(&mut batch.scene, &path, transform, color);
        for _ in clips {
            batch.scene.pop_layer();
        }
    }

    #[test]
    fn small_fill_includes_outer_and_inner_clip_paths() {
        let mut batch = Batch::default();
        let clips = [
            Area::new(0.0, 0.0, 410.0, 300.0)
                .trace(Corners::from(24.0))
                .unwrap(),
            Area::new(0.0, 0.0, 110.0, 72.0)
                .trace(Corners::from(4.0))
                .unwrap(),
        ];
        dot(&mut batch, 32.0, &clips);
        assert_eq!(batch.take_size(692, 572), (448, 320));
    }

    #[test]
    fn move_only_fill_still_updates_bounds_at_eight_paths() {
        let mut batch = Batch::default();
        for x in 10..18 {
            dot(&mut batch, x as f32, &[]);
        }
        assert_eq!(batch.scene.encoding().n_paths, 8);
        let mut path = PathBuilder::new();
        path.move_to(200.0, 34.0);
        fill(&mut batch, path.finish().unwrap(), &[]);
        assert_eq!(batch.scene.encoding().n_paths, 8);
        assert_eq!(batch.take_size(692, 572), (256, 64));
    }

    #[test]
    fn dense_dot_readout_uses_full_canvas_then_small_icon_can_crop() {
        let mut batch = Batch::default();
        for index in 0..19 {
            dot(&mut batch, 510.0 + index as f32 * 2.5, &[]);
        }
        assert_eq!(batch.take_size(692, 572), (692, 572));
        batch.scene.reset();
        dot(&mut batch, 12.0, &[]);
        assert_eq!(batch.take_size(692, 572), (64, 64));
    }
}
