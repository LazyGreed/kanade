use std::path::Path;

use crate::graphics::{Area, Color, Corners, Renderer};

use super::Command;

// how many rows of four numbers a shader can be handed as values
pub const VALUE_ROWS: usize = 16;

impl Renderer {
    pub fn shadow(&mut self, area: Area, radius: impl Into<Corners>, color: Color, blur: f32) {
        let radius = radius.into();

        self.commands.push(Command::Shadow {
            area,
            radius,
            transform: self.transform,
            color,
            blur,
        });
    }

    // the shadow fills the rectangle except for a soft hole, so only a rim is left
    pub fn inner_shadow(
        &mut self,
        area: Area,
        hole: Area,
        radius: impl Into<Corners>,
        color: Color,
        blur: f32,
    ) {
        let radius = radius.into();

        let Some(clip) = area.trace(radius) else {
            return;
        };

        self.commands.push(Command::InnerShadow {
            clip,
            hole,
            radius,
            transform: self.transform,
            color,
            blur,
        });
    }

    pub fn cut(&mut self, area: Area, radius: impl Into<Corners>, strength: f32) {
        let radius = radius.into();

        let Some(path) = area.trace(radius) else {
            return;
        };

        self.commands.push(Command::Cut {
            path,
            transform: self.transform,
            strength,
        });
    }

    // runs the shader file over the rounded rectangle, handing it the values
    pub fn shader(
        &mut self,
        area: Area,
        shader: &Path,
        radius: impl Into<Corners>,
        values: &[[f32; 4]],
    ) {
        let radius = radius.into();

        // The shader already covers its rectangle. Only rounded corners need a path.
        let path = if radius.largest() > 0.0 {
            let Some(outline) = area.trace(radius) else {
                return;
            };
            Some(outline)
        } else {
            None
        };

        self.commands.push(Command::Shader {
            shader: shader.to_path_buf(),
            values: values.to_vec(),
            area,
            path,
            transform: self.transform,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rounded_shaders_need_a_clip_path() {
        let mut renderer = Renderer::new(1.0);
        for radius in [0.0, 4.0] {
            renderer.shader(
                Area::new(0.0, 0.0, 16.0, 16.0),
                Path::new("test"),
                radius,
                &[],
            );
        }
        assert!(matches!(
            renderer.finish().as_slice(),
            [
                Command::Shader { path: None, .. },
                Command::Shader { path: Some(_), .. }
            ]
        ));
    }
}
