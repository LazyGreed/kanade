mod blend;
mod paint;
mod sdf;
mod shm;

use smithay_client_toolkit::shm::Shm;
use tiny_skia::Pixmap;
use wayland_client::protocol::wl_surface::WlSurface;

use crate::graphics::renderer::Command;

#[cfg(test)]
pub(crate) use paint::drawn_physical_pixels;
pub(crate) use paint::{DirtyRect, can_render};

pub(crate) fn commands_bounds(commands: &[Command], width: u32, height: u32) -> Option<DirtyRect> {
    paint::commands_bounds(commands, width, height, (0.0, 0.0))
}

pub(crate) struct CpuBackend {
    shm: shm::ShmSurface,
    pixmap: Option<Pixmap>,
    prev_drawn: Option<DirtyRect>,
    full_damage: bool,
    last_frame: Option<u64>,
    last_size: (u32, u32),
    last_scale: u32,
}

impl CpuBackend {
    pub(crate) fn new() -> Self {
        Self {
            shm: shm::ShmSurface::new(),
            pixmap: None,
            prev_drawn: None,
            full_damage: true,
            last_frame: None,
            last_size: (0, 0),
            last_scale: 0,
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.last_frame = None;
        self.full_damage = true;
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn present(
        &mut self,
        shm: &Shm,
        wl_surface: &WlSurface,
        width: u32,
        height: u32,
        scale: f32,
        commands: &[Command],
        frame_rect: Option<DirtyRect>,
    ) -> Result<bool, String> {
        if width == 0 || height == 0 || !scale.is_finite() || scale <= 0.0 {
            return Ok(false);
        }
        if !can_render(commands) {
            return Err("command list contains GPU-only commands".to_owned());
        }

        let scale_bits = scale.to_bits();
        let fingerprint =
            Command::fingerprint_frame(commands, width, height, u64::from(scale_bits));

        if self.last_frame == Some(fingerprint)
            && self.last_size == (width, height)
            && self.last_scale == scale_bits
        {
            return Ok(false);
        }

        let needs_alloc = self
            .pixmap
            .as_ref()
            .is_none_or(|p| p.width() != width || p.height() != height);
        if needs_alloc {
            self.pixmap = Some(
                Pixmap::new(width, height)
                    .ok_or_else(|| format!("failed to allocate {width}x{height} CPU pixmap"))?,
            );
            self.prev_drawn = None;
            self.full_damage = true;
        }
        let damage_rect = if self.full_damage {
            DirtyRect::full(width, height)
        } else {
            DirtyRect::union_opt(self.prev_drawn, frame_rect)
        };

        let pixmap = self.pixmap.as_mut().expect("pixmap allocated above");
        if let Some(prev) = self.prev_drawn {
            paint::clear_rect(pixmap, prev);
        }
        paint::paint_commands(pixmap, commands);

        self.shm
            .present(shm, wl_surface, pixmap, frame_rect, damage_rect)?;

        self.prev_drawn = frame_rect;
        self.full_damage = false;
        self.last_frame = Some(fingerprint);
        self.last_size = (width, height);
        self.last_scale = scale_bits;

        Ok(true)
    }
}

#[cfg(test)]
pub(crate) fn render_to_pixmap(
    width: u32,
    height: u32,
    scale: f32,
    commands: &[Command],
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || !scale.is_finite() || scale <= 0.0 || !can_render(commands) {
        return None;
    }
    let mut pixmap = Pixmap::new(width, height)?;
    paint::paint_commands(&mut pixmap, commands);
    Some(pixmap.take())
}

/// Renders a widget tree headlessly via the CPU (`tiny-skia`) backend and returns
/// straight (un-premultiplied) RGBA8888 pixels alongside the pixel dimensions `(width, height)`.
pub fn snapshot_widget(
    widget: &dyn crate::widgets::Widget,
    width: f32,
    height: f32,
    scale: f32,
    backdrop: Option<crate::graphics::Color>,
) -> Result<(u32, u32, Vec<u8>), String> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(format!("invalid snapshot dimensions: {width}x{height}"));
    }
    if !scale.is_finite() || scale <= 0.0 {
        return Err(format!("invalid snapshot scale: {scale}"));
    }

    let mut renderer = crate::graphics::Renderer::new(scale);
    widget.draw(
        &mut renderer,
        crate::graphics::Area::new(0.0, 0.0, width, height),
    );
    let commands = renderer.finish();
    if !can_render(&commands) {
        return Err("widget emitted GPU-only commands unsupported by tiny-skia".into());
    }

    let pw = (width * scale).ceil().max(1.0) as u32;
    let ph = (height * scale).ceil().max(1.0) as u32;
    let mut pixmap =
        Pixmap::new(pw, ph).ok_or_else(|| format!("failed to allocate {pw}x{ph} pixmap"))?;
    if let Some(bg) = backdrop {
        pixmap.fill(tiny_skia::Color::from_rgba8(bg.r, bg.g, bg.b, bg.a));
    }
    paint::paint_commands(&mut pixmap, &commands);

    // tiny-skia stores premultiplied RGBA8888; un-premultiply for standard RGBA/PNG output.
    let mut rgba = pixmap.take();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let a_u16 = u16::from(a);
            px[0] = ((u16::from(px[0]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
            px[1] = ((u16::from(px[1]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
            px[2] = ((u16::from(px[2]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
        }
    }
    Ok((pw, ph, rgba))
}

/// Renders a `Window`'s root widget headlessly via `snapshot_widget`.
pub fn snapshot_window(
    window: &crate::window::Window,
    scale: f32,
    backdrop: Option<crate::graphics::Color>,
) -> Result<(u32, u32, Vec<u8>), String> {
    let root = window
        .root
        .as_deref()
        .ok_or_else(|| "window has no root widget".to_string())?;
    snapshot_widget(root, window.width, window.height, scale, backdrop)
}

/// Encodes straight RGBA8888 pixel data to a PNG byte buffer.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("png header error: {e}"))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| format!("png data error: {e}"))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;
    use crate::graphics::continuous;
    use crate::graphics::image::Bitmap;
    use crate::graphics::{
        Area, Cap, Color, Corners, Gradient, PathBuilder, Renderer, Transform, Weight, font,
    };

    fn pixel(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let off = ((y * width + x) * 4) as usize;
        [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
    }

    fn write_temp_shader(name: &str, content: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kanade-cpu-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn can_render_accepts_ui_and_builtin_sdfs_and_rejects_transition_and_custom_shaders() {
        let pane_path = write_temp_shader(
            "pane-test.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/pane.wgsl")
            ),
        );
        let blob_path = write_temp_shader(
            "blob-test.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/blob.wgsl")
            ),
        );
        let shadow_path = write_temp_shader(
            "shadow-test.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/shadow.wgsl")
            ),
        );
        let custom_path = write_temp_shader(
            "custom-test.wgsl",
            "@fragment fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> { return vec4<f32>(uv, time, 1.0); }",
        );

        let supported = vec![
            Command::Rectangle {
                area: Area::new(0.0, 0.0, 20.0, 20.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                color: Color::WHITE,
            },
            Command::Shader {
                shader: pane_path.clone(),
                values: vec![],
                area: Area::new(0.0, 0.0, 20.0, 20.0),
                path: None,
                transform: Transform::IDENTITY,
            },
            Command::Shader {
                shader: blob_path.clone(),
                values: vec![],
                area: Area::new(0.0, 0.0, 20.0, 20.0),
                path: None,
                transform: Transform::IDENTITY,
            },
            Command::Shader {
                shader: shadow_path.clone(),
                values: vec![],
                area: Area::new(0.0, 0.0, 20.0, 20.0),
                path: None,
                transform: Transform::IDENTITY,
            },
        ];
        assert!(can_render(&supported));

        let with_custom = vec![Command::Group {
            opacity: 0.9,
            commands: vec![Command::Shader {
                shader: custom_path.clone(),
                values: vec![],
                area: Area::new(0.0, 0.0, 20.0, 20.0),
                path: None,
                transform: Transform::IDENTITY,
            }],
        }];
        assert!(!can_render(&with_custom));

        // Transition must be rejected.
        let img = Arc::new(Bitmap::empty());
        let transition_img = crate::Image::transition(img.clone(), img, "ripple", 0.5, (0.5, 0.5));
        let Some(crate::style::Picture::Transition(frame)) = transition_img.picture else {
            panic!("expected transition");
        };
        let with_transition = vec![Command::Clip {
            area: Area::new(0.0, 0.0, 20.0, 20.0),
            radius: Corners::default(),
            transform: Transform::IDENTITY,
            commands: vec![Command::Transition {
                frame,
                area: Area::new(0.0, 0.0, 20.0, 20.0),
                radius: Corners::default(),
                transform: Transform::IDENTITY,
            }],
        }];
        assert!(!can_render(&with_transition));

        let _ = fs::remove_file(pane_path);
        let _ = fs::remove_file(blob_path);
        let _ = fs::remove_file(shadow_path);
        let _ = fs::remove_file(custom_path);
    }

    #[test]
    fn renders_rounded_rect_border_and_continuous_corners() {
        let mut corners = Corners::from(10.0);
        corners.continuous = true;
        let commands = vec![
            Command::Rectangle {
                area: Area::new(4.0, 4.0, 40.0, 24.0),
                radius: corners,
                transform: Transform::IDENTITY,
                color: Color::rgba(200, 100, 50, 255),
            },
            Command::Border {
                area: Area::new(4.0, 4.0, 40.0, 24.0),
                radius: corners,
                thickness: 2.0,
                transform: Transform::IDENTITY,
                color: Color::WHITE,
            },
        ];
        let buf = render_to_pixmap(48, 32, 1.0, &commands).expect("rendered");
        // Center is fill color
        assert_eq!(pixel(&buf, 48, 24, 16), [200, 100, 50, 255]);
        // Top straight edge has white border
        assert_eq!(pixel(&buf, 48, 24, 5), [255, 255, 255, 255]);
        // Outer corner outside continuous curve is transparent
        assert_eq!(pixel(&buf, 48, 4, 4), [0, 0, 0, 0]);
    }

    #[test]
    fn renders_gradients_strokes_and_images() {
        let mut pb = PathBuilder::new();
        pb.move_to(0.0, 0.0);
        pb.line_to(40.0, 0.0);
        pb.line_to(40.0, 20.0);
        pb.line_to(0.0, 20.0);
        pb.close();
        let rect_path = pb.finish().unwrap();

        let mut line_pb = PathBuilder::new();
        line_pb.move_to(2.0, 10.0);
        line_pb.line_to(38.0, 10.0);
        let line_path = line_pb.finish().unwrap();

        // 2x2 semi-transparent red bitmap (straight RGBA)
        let bmp = Arc::new(Bitmap::from_rgba(
            2,
            2,
            vec![
                255, 0, 0, 128, 255, 0, 0, 128, 255, 0, 0, 128, 255, 0, 0, 128,
            ],
        ));

        let commands = vec![
            Command::Gradient {
                path: rect_path,
                area: Area::new(0.0, 0.0, 40.0, 20.0),
                transform: Transform::IDENTITY,
                gradient: Gradient::linear(90.0, [(0.0, Color::BLACK), (1.0, Color::WHITE)]),
            },
            Command::Stroke {
                path: line_path,
                transform: Transform::IDENTITY,
                thickness: 2.0,
                color: Color::BLUE,
                cap: Cap::Round,
            },
            Command::Image {
                image: bmp,
                transform: Transform::from_row(4.0, 0.0, 0.0, 4.0, 0.0, 0.0),
                area: Area::new(0.0, 0.0, 8.0, 8.0),
                radius: Corners::from(2.0),
                clip_transform: Transform::IDENTITY,
            },
        ];

        let buf = render_to_pixmap(40, 20, 1.0, &commands).expect("rendered");
        // Gradient left is dark, right is bright (y=18 avoids stroke & image)
        let left = pixel(&buf, 40, 2, 18);
        let right = pixel(&buf, 40, 37, 18);
        assert!(right[0] > left[0] + 150);
        // Stroke at middle is blue
        assert_eq!(pixel(&buf, 40, 20, 10), [0, 0, 255, 255]);
        // Image region at (4, 4) has red blended over dark gradient
        let img_px = pixel(&buf, 40, 4, 4);
        assert!(img_px[0] > 100 && img_px[3] == 255);
    }

    #[test]
    fn renders_glyphs_clips_groups_cuts_and_shadows() {
        let face = font::load_weighted(None, Weight::Regular);
        let mut r = Renderer::new(1.0);
        r.text(
            "Hi",
            face,
            18.0,
            Color::WHITE,
            Area::new(4.0, 4.0, 60.0, 24.0),
        );
        let glyph_cmds = r.finish();
        let buf = render_to_pixmap(64, 32, 1.0, &glyph_cmds).expect("rendered glyphs");
        let lit_pixels = buf.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
        assert!(lit_pixels > 20, "glyphs should produce visible pixels");

        // Opacity group + clip + cut + shadow
        let cut_path = Area::new(12.0, 12.0, 8.0, 8.0)
            .trace(Corners::default())
            .unwrap();
        let cmds = vec![
            Command::Shadow {
                area: Area::new(10.0, 10.0, 20.0, 20.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                color: Color::rgba(0, 0, 0, 200),
                blur: 6.0,
            },
            Command::Clip {
                area: Area::new(8.0, 8.0, 24.0, 24.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                commands: vec![
                    Command::Group {
                        opacity: 0.5,
                        commands: vec![Command::Rectangle {
                            area: Area::new(0.0, 0.0, 40.0, 40.0),
                            radius: Corners::default(),
                            transform: Transform::IDENTITY,
                            color: Color::RED,
                        }],
                    },
                    Command::Cut {
                        path: cut_path,
                        transform: Transform::IDENTITY,
                        strength: 1.0,
                    },
                ],
            },
        ];
        let buf = render_to_pixmap(48, 48, 1.0, &cmds).expect("rendered");
        // Shadow extends outside the clip at (7, 20)
        assert!(pixel(&buf, 48, 7, 20)[3] > 0);
        // Inside clip but outside cut at (10, 10): red blended over shadow
        assert!(pixel(&buf, 48, 10, 10)[0] > 80);
        // Inside cut at (16, 16): group was cut out, leaving only the shadow underneath (no red)
        assert_eq!(pixel(&buf, 48, 16, 16)[0], 0);
    }

    #[test]
    fn renders_pane_blob_and_shadow_sdfs() {
        let pane_path = write_temp_shader(
            "pane-render.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/pane.wgsl")
            ),
        );
        let blob_path = write_temp_shader(
            "blob-render.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/blob.wgsl")
            ),
        );
        let shadow_path = write_temp_shader(
            "shadow-render.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/shadow.wgsl")
            ),
        );

        // Pane SDF (glass mode)
        let mut pane_vals = vec![[0.0; 4]; 13];
        pane_vals[0] = [12.0, 1.0, 1.0, 0.0]; // radius=12, glass=1, inset=1, united=0
        pane_vals[4] = [0.12, 0.14, 0.18, 0.78]; // base fill
        pane_vals[5] = [0.20, 0.22, 0.26, 0.78]; // top sheen
        pane_vals[6] = [1.0, 1.0, 1.0, 0.5]; // edge specular
        pane_vals[7] = [1.0, 1.0, 1.0, 0.35]; // rim
        pane_vals[8] = [0.0, 0.0, 0.0, 0.2]; // outer
        pane_vals[9] = [0.15, 0.17, 0.22, 1.0]; // cutoff
        pane_vals[12] = [0.25, 0.30, 0.40, 0.5]; // tint
        let pane_buf = render_to_pixmap(
            80,
            32,
            1.0,
            &[Command::Shader {
                shader: pane_path.clone(),
                values: pane_vals,
                area: Area::new(0.0, 0.0, 80.0, 32.0),
                path: None,
                transform: Transform::IDENTITY,
            }],
        )
        .expect("pane rendered");
        let center = pixel(&pane_buf, 80, 40, 16);
        assert!(center[3] > 180, "pane center should be opaque/translucent");
        assert_eq!(
            pixel(&pane_buf, 80, 0, 0)[3],
            0,
            "pane corner should be clear"
        );

        // Blob SDF
        let blob_vals = vec![
            [10.0, 6.0, 40.0, 20.0], // body rect
            [10.0, 12.0, 16.0, 1.0], // radius, reach, gap, count=1
            [0.2, 0.2, 0.25, 1.0],   // body color
            [0.8, 0.3, 0.3, 1.0],    // dot color
            [56.0, 16.0, 6.0, 1.0],  // bud 0
        ];
        let blob_buf = render_to_pixmap(
            80,
            32,
            1.0,
            &[Command::Shader {
                shader: blob_path.clone(),
                values: blob_vals,
                area: Area::new(0.0, 0.0, 80.0, 32.0),
                path: None,
                transform: Transform::IDENTITY,
            }],
        )
        .expect("blob rendered");
        let dot_px = pixel(&blob_buf, 80, 56, 16);
        assert!(
            dot_px[0] > 150 && dot_px[3] > 240,
            "satellite dot should be drawn"
        );
        assert_eq!(
            pixel(&blob_buf, 80, 30, 16)[3],
            0,
            "inside body should be transparent"
        );

        // Shadow SDF
        let shadow_vals = vec![
            [16.0, 16.0, 48.0, 24.0], // reach_x, reach_y, body_w, body_h
            [10.0, 6.0, 3.0, 2.0],    // radius, ambient_sigma, drop_y, contact_sigma
            [0.0, 0.0, 0.0, 0.35],    // ambient
            [0.0, 0.0, 0.0, 0.50],    // contact
            [0.25, 0.0, 0.0, 0.0],    // contact drop fraction
        ];
        let shadow_buf = render_to_pixmap(
            80,
            56,
            1.0,
            &[Command::Shader {
                shader: shadow_path.clone(),
                values: shadow_vals,
                area: Area::new(0.0, 0.0, 80.0, 56.0),
                path: None,
                transform: Transform::IDENTITY,
            }],
        )
        .expect("shadow rendered");
        assert_eq!(
            pixel(&shadow_buf, 80, 40, 28)[3],
            0,
            "inside shadow cutout should be transparent"
        );
        assert!(
            pixel(&shadow_buf, 80, 40, 42)[3] > 20,
            "below body should have shadow alpha"
        );

        let _ = fs::remove_file(pane_path);
        let _ = fs::remove_file(blob_path);
        let _ = fs::remove_file(shadow_path);
    }

    #[test]
    fn edge_cases_never_panic() {
        assert!(render_to_pixmap(0, 10, 1.0, &[]).is_none());
        assert!(render_to_pixmap(10, 0, 1.0, &[]).is_none());
        assert!(render_to_pixmap(10, 10, 0.0, &[]).is_none());
        assert!(render_to_pixmap(10, 10, f32::NAN, &[]).is_none());

        // Out-of-bounds and zero-size commands
        let cmds = vec![
            Command::Rectangle {
                area: Area::new(-500.0, -500.0, 10.0, 10.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                color: Color::WHITE,
            },
            Command::Rectangle {
                area: Area::new(0.0, 0.0, 0.0, 0.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                color: Color::WHITE,
            },
            Command::Shadow {
                area: Area::new(500.0, 500.0, 20.0, 20.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                color: Color::BLACK,
                blur: 8.0,
            },
        ];
        let buf = render_to_pixmap(16, 16, 1.0, &cmds).expect("rendered");
        assert!(buf.iter().all(|&b| b == 0));

        // RGBA -> BGRA swizzle
        let src = [10, 20, 30, 40, 1, 2, 3, 255];
        let mut dst = [0; 8];
        shm::rgba_to_bgra(&src, &mut dst);
        assert_eq!(dst, [30, 20, 10, 40, 3, 2, 1, 255]);
    }

    #[test]
    fn renders_inner_shadow_radial_gradient_and_large_image() {
        let clip_path = Area::new(0.0, 0.0, 40.0, 40.0)
            .trace(Corners::from(6.0))
            .unwrap();
        let inner_buf = render_to_pixmap(
            40,
            40,
            1.0,
            &[Command::InnerShadow {
                clip: clip_path.clone(),
                hole: Area::new(6.0, 6.0, 28.0, 28.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                color: Color::rgba(0, 0, 0, 200),
                blur: 6.0,
            }],
        )
        .expect("inner shadow");
        // Rim near edge has shadow alpha, center of hole is clear
        assert!(pixel(&inner_buf, 40, 2, 20)[3] > 50);
        assert!(pixel(&inner_buf, 40, 20, 20)[3] < 10);

        // Radial gradient
        let rad_buf = render_to_pixmap(
            40,
            40,
            1.0,
            &[Command::Gradient {
                path: clip_path,
                area: Area::new(0.0, 0.0, 40.0, 40.0),
                transform: Transform::IDENTITY,
                gradient: Gradient::radial([(0.0, Color::WHITE), (1.0, Color::BLACK)]),
            }],
        )
        .expect("radial gradient");
        assert!(pixel(&rad_buf, 40, 20, 20)[0] > 230);
        assert!(pixel(&rad_buf, 40, 2, 2)[0] < 100);

        // Large image (> 256*256) exercises streaming bilinear sampler
        let mut pixels = vec![0u8; 300 * 300 * 4];
        for px in pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[40, 180, 90, 255]);
        }
        let big = Arc::new(Bitmap::from_rgba(300, 300, pixels));
        let img_buf = render_to_pixmap(
            32,
            32,
            1.0,
            &[Command::Image {
                image: big,
                transform: Transform::from_scale(32.0 / 300.0, 32.0 / 300.0),
                area: Area::new(2.0, 2.0, 28.0, 28.0),
                radius: Corners::from(6.0),
                clip_transform: Transform::IDENTITY,
            }],
        )
        .expect("large image");
        assert_eq!(pixel(&img_buf, 32, 16, 16), [40, 180, 90, 255]);
        assert_eq!(pixel(&img_buf, 32, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn renders_united_and_flat_pane_sdfs() {
        let pane_path = write_temp_shader(
            "pane-united.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/pane.wgsl")
            ),
        );

        // United flat pane (two rects joined with fillet)
        let mut vals = vec![[0.0; 4]; 13];
        vals[0] = [10.0, 0.0, 0.0, 1.0]; // radius=10, glass=0 (flat), united=1
        vals[1] = [0.0, 0.0, 40.0, 24.0]; // first rect
        vals[2] = [36.0, 4.0, 40.0, 24.0]; // second rect
        vals[3] = [10.0, 6.0, 0.0, 0.0]; // second radius=10, fillet=6
        vals[4] = [0.2, 0.4, 0.6, 1.0]; // fill
        vals[7] = [1.0, 1.0, 1.0, 0.5]; // outline rule

        let buf = render_to_pixmap(
            80,
            32,
            1.0,
            &[Command::Shader {
                shader: pane_path.clone(),
                values: vals,
                area: Area::new(0.0, 0.0, 80.0, 32.0),
                path: None,
                transform: Transform::IDENTITY,
            }],
        )
        .expect("united pane");
        assert_eq!(pixel(&buf, 80, 20, 12)[3], 255);
        assert_eq!(pixel(&buf, 80, 56, 16)[3], 255);
        assert_eq!(pixel(&buf, 80, 0, 0)[3], 0);

        let _ = fs::remove_file(pane_path);
    }

    #[test]
    fn glyph_placement_matches_gpu_quad_baseline_formula() {
        let face = font::load_weighted(None, Weight::Regular);
        let size = 24.0;
        let glyph_id = face.glyph_index('M').expect("glyph M").0;
        let letter = crate::graphics::letter::rasterize(face, glyph_id, size).expect("rasterize M");

        // GPU places the quad at (x + letter.left, y + letter.top) with size (width, height).
        let x = 20.0_f32;
        let y = 36.0_f32;
        let expected_x0 = (x + letter.left).round() as u32;
        let expected_y0 = (y + letter.top).round() as u32;

        let cmds = vec![Command::Glyph {
            face,
            id: glyph_id,
            size,
            color: Color::WHITE,
            x,
            y,
        }];
        let buf = render_to_pixmap(80, 64, 1.0, &cmds).expect("rendered");

        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        for py in 0..64u32 {
            for px in 0..80u32 {
                if pixel(&buf, 80, px, py)[3] > 0 {
                    min_x = min_x.min(px);
                    min_y = min_y.min(py);
                    max_x = max_x.max(px);
                    max_y = max_y.max(py);
                }
            }
        }
        assert!(min_x >= expected_x0 && max_x < expected_x0 + letter.width);
        assert!(min_y >= expected_y0 && max_y < expected_y0 + letter.height);

        // Verify pixel-for-pixel coverage matches letter.coverage at the exact GPU offset.
        for gy in 0..letter.height {
            for gx in 0..letter.width {
                let cov = letter.coverage[(gy * letter.width + gx) as usize];
                let px = pixel(&buf, 80, expected_x0 + gx, expected_y0 + gy);
                assert_eq!(px, [cov, cov, cov, cov]);
            }
        }
    }

    #[test]
    fn pane_sdf_premultiplied_output_matches_gpu_alpha_blending_and_caches() {
        sdf::clear_cache();
        let pane_path = write_temp_shader(
            "pane-parity.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/pane.wgsl")
            ),
        );

        // Flat pane: fill=(0.4, 0.6, 0.8, 0.5) with zero rim -> premultiplied RGBA should be
        // (0.4*0.5, 0.6*0.5, 0.8*0.5, 0.5) * 255 = (51, 77, 102, 128).
        let mut vals = vec![[0.0; 4]; 13];
        vals[0] = [10.0, 0.0, 0.0, 0.0]; // radius=10, glass=0, inset=0, united=0
        vals[4] = [0.4, 0.6, 0.8, 0.5]; // base fill

        let cmds = vec![Command::Shader {
            shader: pane_path.clone(),
            values: vals,
            area: Area::new(0.0, 0.0, 60.0, 30.0),
            path: None,
            transform: Transform::from_scale(2.0, 2.0),
        }];

        let before_hits = sdf::cache_hits();
        let buf1 = render_to_pixmap(120, 60, 2.0, &cmds).expect("first pane render");
        assert_eq!(
            sdf::cache_hits(),
            before_hits,
            "first render is a cache miss"
        );

        let center = pixel(&buf1, 120, 60, 30);
        assert_eq!(center, [51, 77, 102, 128]);

        // Second render with identical parameters must hit the SDF cache and match byte-for-byte.
        let buf2 = render_to_pixmap(120, 60, 2.0, &cmds).expect("second pane render");
        assert_eq!(
            sdf::cache_hits(),
            before_hits + 1,
            "second render must hit SDF cache"
        );
        assert_eq!(buf1, buf2);

        let _ = fs::remove_file(pane_path);
    }

    #[test]
    fn dirty_rect_and_drawn_pixels_bound_collapsed_pill_on_large_canvas() {
        // 1384x1144 Island canvas (2x scale) with a collapsed 200x40 logical pill centered at top.
        let cmds = vec![
            Command::Rectangle {
                area: Area::new(246.0, 8.0, 200.0, 40.0),
                radius: Corners::from(20.0),
                transform: Transform::from_scale(2.0, 2.0),
                color: Color::WHITE,
            },
            Command::Clip {
                area: Area::new(246.0, 8.0, 200.0, 40.0),
                radius: Corners::from(20.0),
                transform: Transform::from_scale(2.0, 2.0),
                commands: vec![Command::Group {
                    opacity: 0.82,
                    commands: vec![Command::Rectangle {
                        area: Area::new(300.0, 14.0, 10.0, 20.0),
                        radius: Corners::from(3.0),
                        transform: Transform::from_scale(2.0, 2.0),
                        color: Color::RED,
                    }],
                }],
            },
        ];
        let bounds = paint::commands_bounds(&cmds, 1384, 1144, (0.0, 0.0)).expect("non-empty");
        assert_eq!(
            bounds,
            DirtyRect {
                x0: 491,
                y0: 15,
                x1: 893,
                y1: 97
            }
        );
        let drawn = drawn_physical_pixels(&cmds, 1384, 1144);
        assert_eq!(drawn, 402 * 82);
        assert!(
            drawn < 50_000,
            "collapsed pill should stay far below 524k GPU threshold"
        );
    }

    #[test]
    fn extreme_offscreen_bounds_do_not_overflow_or_bypass_sdf_cache() {
        let face = font::load_weighted(None, Weight::Regular);
        let glyph_id = face.glyph_index('A').map_or(0, |g| g.0);
        let pane_path = write_temp_shader(
            "pane-extreme-bounds.wgsl",
            &format!(
                "{}{}",
                continuous::WGSL,
                include_str!("../../../../../src/pane.wgsl")
            ),
        );

        sdf::clear_cache();
        let cmds = vec![
            Command::Glyph {
                face,
                id: glyph_id,
                size: 16.0,
                color: Color::WHITE,
                x: 1e12,
                y: 1e12,
            },
            Command::Glyph {
                face,
                id: glyph_id,
                size: 16.0,
                color: Color::WHITE,
                x: -1e12,
                y: -1e12,
            },
            Command::Shadow {
                area: Area::new(-1e12, -1e12, 20.0, 20.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                color: Color::BLACK,
                blur: 16.0,
            },
            Command::Shadow {
                area: Area::new(1e12, 1e12, 20.0, 20.0),
                radius: Corners::from(4.0),
                transform: Transform::IDENTITY,
                color: Color::BLACK,
                blur: 16.0,
            },
            // Spanning beyond i32::MAX width must not wrap raw_w into the SDF cache.
            Command::Shader {
                shader: pane_path.clone(),
                values: vec![
                    [0.0, 0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0, 1.0],
                    [0.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, 0.0, 0.0],
                ],
                area: Area::new(-1.5e9, -10.0, 3.0e9, 40.0),
                path: None,
                transform: Transform::IDENTITY,
            },
        ];

        let buf = render_to_pixmap(32, 32, 1.0, &cmds).expect("extreme bounds should not panic");
        assert_eq!(buf.len(), 32 * 32 * 4);
        assert_eq!(sdf::cache_hits(), 0);

        let _ = fs::remove_file(pane_path);
    }

    #[test]
    fn downscale_high_frequency_cover_averages_smoothly() {
        // 286x160 1px checkerboard mimics a high-frequency album cover decoded at 2x ART
        // and drawn into a 26x26 media island pill with bass-pulse zoom.
        let (w, h) = (286u32, 160u32);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
                let off = ((y * w + x) * 4) as usize;
                pixels[off..off + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let cover = Arc::new(Bitmap::from_rgba(w, h, pixels));
        let box_size = 26.0_f32;
        let base_scale = box_size / h as f32;

        for zoom in [1.0_f32, 1.05_f32] {
            let s = base_scale * zoom;
            let tx = (box_size - w as f32 * s) * 0.5;
            let ty = (box_size - h as f32 * s) * 0.5;
            let cmds = [Command::Image {
                image: Arc::clone(&cover),
                transform: Transform::from_row(s, 0.0, 0.0, s, tx, ty),
                area: Area::new(0.0, 0.0, box_size, box_size),
                radius: Corners::from(6.0),
                clip_transform: Transform::IDENTITY,
            }];
            let buf = render_to_pixmap(26, 26, 1.0, &cmds).expect("rendered");
            for y in 4..22 {
                for x in 4..22 {
                    let px = pixel(&buf, 26, x, y);
                    assert_eq!(px[3], 255, "interior pixel ({x},{y}) must be opaque");
                    for (c, ch) in px[..3].iter().enumerate() {
                        assert!(
                            (112..=144).contains(ch),
                            "zoom={zoom} pixel ({x},{y}) channel {c}={ch} aliased away from mid-gray",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn downscale_extreme_near_singular_transform_does_not_overflow_or_hang() {
        let img = Arc::new(Bitmap::from_rgba(4, 4, vec![255u8; 4 * 4 * 4]));
        for transform in [
            // Near-singular scale: inv.sx = 1e12 > i32::MAX
            Transform::from_row(1e-12, 0.0, 0.0, 1e-12, 0.0, 0.0),
            // Huge translation + extreme downscale
            Transform::from_row(1e-10, 0.0, 0.0, 1e-10, -1e9, 1e9),
        ] {
            let cmds = [Command::Image {
                image: Arc::clone(&img),
                transform,
                area: Area::new(0.0, 0.0, 8.0, 8.0),
                radius: Corners::from(0.0),
                clip_transform: Transform::IDENTITY,
            }];
            let buf = render_to_pixmap(8, 8, 1.0, &cmds).expect("extreme downscale must not panic");
            assert_eq!(buf.len(), 8 * 8 * 4);
        }
    }
}
