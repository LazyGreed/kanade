mod paint;
mod sdf;
mod shm;

use smithay_client_toolkit::shm::Shm;
use tiny_skia::Pixmap;
use wayland_client::protocol::wl_surface::WlSurface;

use crate::graphics::renderer::Command;

pub(crate) use paint::can_render;

pub(crate) struct CpuBackend {
    shm: shm::ShmSurface,
    pixmap: Option<Pixmap>,
    last_frame: Option<u64>,
    last_size: (u32, u32),
    last_scale: u32,
}

impl CpuBackend {
    pub(crate) fn new() -> Self {
        Self {
            shm: shm::ShmSurface::new(),
            pixmap: None,
            last_frame: None,
            last_size: (0, 0),
            last_scale: 0,
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.last_frame = None;
    }

    pub(crate) fn present(
        &mut self,
        shm: &Shm,
        wl_surface: &WlSurface,
        width: u32,
        height: u32,
        scale: f32,
        commands: &[Command],
    ) -> Result<bool, String> {
        if width == 0 || height == 0 || !scale.is_finite() || scale <= 0.0 {
            return Ok(false);
        }
        if !can_render(commands) {
            return Err("command list contains GPU-only commands".to_owned());
        }

        let scale_bits = scale.to_bits();
        let fingerprint = Command::fingerprint_frame(commands, width, height, u64::from(scale_bits));

        if !commands.is_empty()
            && self.last_frame == Some(fingerprint)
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
        }

        let pixmap = self.pixmap.as_mut().expect("pixmap allocated above");
        pixmap.data_mut().fill(0);
        paint::paint_commands(pixmap, commands, None);

        self.shm.present(shm, wl_surface, pixmap)?;

        self.last_frame = Some(fingerprint);
        self.last_size = (width, height);
        self.last_scale = scale_bits;

        Ok(true)
    }
}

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
    paint::paint_commands(&mut pixmap, commands, None);
    Some(pixmap.take())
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
        let transition_img =
            crate::Image::transition(img.clone(), img, "ripple", 0.5, (0.5, 0.5));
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
        r.text("Hi", face, 18.0, Color::WHITE, Area::new(4.0, 4.0, 60.0, 24.0));
        let glyph_cmds = r.finish();
        let buf = render_to_pixmap(64, 32, 1.0, &glyph_cmds).expect("rendered glyphs");
        let lit_pixels = buf.chunks_exact(4).filter(|p| p[3] > 0).count();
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
        assert_eq!(pixel(&pane_buf, 80, 0, 0)[3], 0, "pane corner should be clear");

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
        assert!(dot_px[0] > 150 && dot_px[3] > 240, "satellite dot should be drawn");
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
        for px in pixels.chunks_exact_mut(4) {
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
}
