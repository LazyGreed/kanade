use crate::graphics::path::Segment;
use crate::graphics::renderer::Command;
use crate::graphics::{Area, BezierPath, Transform};

pub(super) struct GroupBounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl GroupBounds {
    pub fn new() -> Self {
        Self {
            left: f32::INFINITY,
            top: f32::INFINITY,
            right: 0.0,
            bottom: 0.0,
        }
    }

    pub fn include(&mut self, area: Area) -> bool {
        if !(area.width >= 0.0
            && area.height >= 0.0
            && area.x.abs() + area.width <= 65536.0
            && area.y.abs() + area.height <= 65536.0)
        {
            return false;
        }
        self.left = self.left.min(area.x);
        self.top = self.top.min(area.y);
        self.right = self.right.max(area.x + area.width);
        self.bottom = self.bottom.max(area.y + area.height);
        true
    }

    pub fn scissor(self, width: u32, height: u32) -> Option<[u32; 4]> {
        // quads.wgsl grows shapes by one pixel. Leave another for projection rounding.
        let start = |v: f32| (v.floor() as u32).saturating_sub(2);
        let end = |v: f32, limit| (v.ceil() as u32 + 2).min(limit);
        let x = start(self.left);
        let y = start(self.top);
        let right = end(self.right, width);
        let bottom = end(self.bottom, height);
        (x < right && y < bottom).then(|| [x, y, right - x, bottom - y])
    }
}

// Keep the canvas origin so Vello sees exactly the same device coordinates.
#[derive(Default)]
pub(super) struct Bounds {
    right: f32,
    bottom: f32,
}

impl Bounds {
    pub fn include(&mut self, command: &Command, clips: &[BezierPath]) {
        if self.right.is_infinite() {
            return;
        }
        // Each pushed layer contributes a path to Vello's tile allocation, even for a tiny fill.
        if self.extend(command).is_none()
            || clips
                .iter()
                .any(|clip| self.path(clip, Transform::IDENTITY, 0.0).is_none())
        {
            self.right = f32::INFINITY;
            self.bottom = f32::INFINITY;
        }
    }

    pub fn size(&self, width: u32, height: u32) -> (u32, u32) {
        // Leave two device pixels for rounding and AA, then bucket animated edges for reuse.
        let edge = |end: f32, limit: u32| {
            let pixels = (end.ceil() as u32).saturating_add(2).min(limit);
            pixels.next_multiple_of(64).min(limit)
        };
        (edge(self.right, width), edge(self.bottom, height))
    }

    fn extend(&mut self, command: &Command) -> Option<()> {
        match *command {
            Command::Fill {
                ref path,
                transform,
                ..
            }
            | Command::Gradient {
                ref path,
                transform,
                ..
            }
            | Command::InnerShadow {
                clip: ref path,
                transform,
                ..
            } => self.path(path, transform, 0.0),
            Command::Stroke {
                ref path,
                transform,
                thickness,
                ..
            } if thickness > 0.0 => {
                // shape::stroke uses kurbo's default miter limit. It also covers square caps.
                let limit = vello::kurbo::Stroke::new(1.0).miter_limit as f32;
                self.path(path, transform, thickness * 0.5 * limit)
            }
            Command::Shadow {
                area,
                transform,
                blur,
                ..
            } if blur >= 0.0 => {
                // Vello draws the blur within the rect inflated by 2.5 standard deviations.
                let margin = 2.5 * super::shadow::deviation(blur) as f32;
                for x in [area.x, area.x + area.width] {
                    for y in [area.y, area.y + area.height] {
                        self.point(transform, x, y, margin)?;
                    }
                }
                Some(())
            }
            _ => None,
        }
    }

    fn path(&mut self, path: &BezierPath, transform: Transform, margin: f32) -> Option<()> {
        // A Bezier stays in its control hull even after an affine transform.
        let mut add = |x, y| self.point(transform, x, y, margin);
        for &segment in &path.segments {
            match segment {
                Segment::MoveTo(x, y) | Segment::LineTo(x, y) => add(x, y)?,
                Segment::QuadTo(a, b, x, y) => {
                    add(a, b)?;
                    add(x, y)?;
                }
                Segment::CubicTo(a, b, c, d, x, y) => {
                    add(a, b)?;
                    add(c, d)?;
                    add(x, y)?;
                }
                Segment::Close => {}
            }
        }
        Some(())
    }

    fn point(&mut self, t: Transform, x: f32, y: f32, margin: f32) -> Option<()> {
        // Reject non-finite inputs and large cancelling terms where f32 loses pixel precision.
        let x_span = x.abs() + margin;
        let y_span = y.abs() + margin;
        if !(t.sx.abs() * x_span + t.kx.abs() * y_span + t.tx.abs() <= 65536.0
            && t.ky.abs() * x_span + t.sy.abs() * y_span + t.ty.abs() <= 65536.0)
        {
            return None;
        }
        let (x, y) = t.map(x, y);
        self.right = self.right.max(x + margin * (t.sx.abs() + t.kx.abs()));
        self.bottom = self.bottom.max(y + margin * (t.ky.abs() + t.sy.abs()));
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::{Cap, Color, Corners, PathBuilder};

    #[test]
    fn group_scissor_rounds_outward_and_includes_all_quads() {
        let mut bounds = GroupBounds::new();
        assert!(bounds.include(Area::new(25.25, 10.75, 12.5, 4.0)));
        assert!(bounds.include(Area::new(9.5, 16.0, 8.0, 7.5)));
        assert_eq!(bounds.scissor(100, 100), Some([7, 8, 33, 18]));
    }

    #[test]
    fn group_scissor_stays_inside_canvas_or_falls_back() {
        let mut bounds = GroupBounds::new();
        assert!(bounds.include(Area::new(-4.0, 20.0, 24.0, 50.0)));
        assert_eq!(bounds.scissor(60, 40), Some([0, 18, 22, 22]));
        assert_eq!(GroupBounds::new().scissor(60, 40), None);
        let mut bounds = GroupBounds::new();
        assert!(bounds.include(Area::new(90.0, 20.0, 10.0, 5.0)));
        assert_eq!(bounds.scissor(60, 40), None);
    }

    #[test]
    fn group_rejects_unreliable_quad_extents() {
        for width in [f32::NAN, f32::INFINITY, -1.0, 1e10] {
            let mut bounds = GroupBounds::new();
            assert!(bounds.include(Area::new(10.0, 4.0, 8.0, 15.0)));
            assert!(!bounds.include(Area::new(10.0, 4.0, width, 15.0)));
        }
    }

    fn icon() -> BezierPath {
        let mut path = PathBuilder::new();
        path.move_to(0.0, 0.0);
        path.line_to(20.0, 20.0);
        path.line_to(0.0, 18.0);
        path.close();
        path.finish().unwrap()
    }

    fn fill(transform: Transform) -> Command {
        Command::Fill {
            path: icon(),
            transform,
            color: Color::WHITE,
        }
    }

    #[test]
    fn bucket_keeps_origin_and_unions_the_batch_up_to_canvas_edges() {
        let mut bounds = Bounds::default();
        bounds.include(&fill(Transform::IDENTITY), &[]);
        assert_eq!(bounds.size(692, 572), (64, 64));
        bounds.include(&fill(Transform::from_translate(42.25, 0.0)), &[]);
        assert_eq!(bounds.size(692, 572), (128, 64));
        bounds.include(&fill(Transform::from_translate(0.0, 568.0)), &[]);
        assert_eq!(bounds.size(692, 572), (128, 572));
    }

    #[test]
    fn transformed_control_points_and_miters_are_inside_the_target() {
        let mut path = PathBuilder::new();
        path.move_to(1.0, 1.0);
        path.quad_to(50.0, 0.0, 1.0, 1.0);
        path.cubic_to(1.0, -80.0, 0.0, 1.0, 1.0, 1.0);
        let mut bounds = Bounds::default();
        bounds.include(
            &Command::Stroke {
                path: path.finish().unwrap(),
                transform: Transform::from_row(0.0, 2.0, -1.0, 0.0, 0.0, 0.0),
                thickness: 10.0,
                color: Color::WHITE,
                cap: Cap::Square,
            },
            &[],
        );
        assert_eq!(bounds.size(692, 572), (128, 192));
    }

    #[test]
    fn island_shadow_includes_scaled_blur_before_rounding() {
        let mut bounds = Bounds::default();
        bounds.include(
            &Command::Shadow {
                area: Area::new(100.0, 4.0, 200.0, 48.0),
                radius: Corners::from(12.0),
                transform: Transform::from_scale(2.0, 2.0),
                blur: 20.0,
                color: Color::WHITE,
            },
            &[],
        );
        assert_eq!(bounds.size(692, 572), (692, 192));
    }

    #[test]
    fn unknown_or_unreliable_bounds_force_the_whole_batch_to_full_size() {
        for command in [
            fill(Transform::from_translate(f32::NAN, 0.0)),
            fill(Transform::from_scale(1e10, 1.0)),
            Command::Group {
                commands: vec![],
                opacity: 0.5,
            },
        ] {
            let mut bounds = Bounds::default();
            bounds.include(&command, &[]);
            bounds.include(&fill(Transform::IDENTITY), &[]);
            assert_eq!(bounds.size(692, 572), (692, 572));
        }
    }
}
