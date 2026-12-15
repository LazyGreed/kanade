use crate::graphics::{Area, Renderer};
use crate::{Color, Size, Widget};

pub struct Dots {
    width: f32,
    height: f32,
    offsets: Vec<(f32, f32)>,
    radius: f32,
    color: Color,
}

impl Dots {
    /// Each offset places the top-left of a dot's bounding square relative to the widget.
    pub fn new(
        width: f32,
        height: f32,
        offsets: Vec<(f32, f32)>,
        radius: f32,
        color: Color,
    ) -> Self {
        Self {
            width,
            height,
            offsets,
            radius,
            color,
        }
    }

    fn areas(&self, area: Area) -> impl Iterator<Item = Area> {
        let diameter = 2.0 * self.radius;
        self.offsets
            .iter()
            .map(move |&(x, y)| Area::new(area.x + x, area.y + y, diameter, diameter))
    }
}

impl Widget for Dots {
    fn width(&self) -> Size {
        Size::Fixed(self.width)
    }

    fn height(&self) -> Size {
        Size::Fixed(self.height)
    }

    fn draw(&self, renderer: &mut Renderer, area: Area) {
        for dot in self.areas(area) {
            renderer.rectangle(dot, self.color, self.radius);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_offsets_follow_the_origin_without_stretching() {
        let dots = Dots::new(
            42.5,
            17.5,
            vec![(0.25, 0.25), (40.25, 15.25)],
            1.0,
            Color::WHITE,
        );
        let area = Area::new(3.5, 7.0, 80.0, 32.0);
        assert!(dots.areas(area).eq([
            Area::new(3.75, 7.25, 2.0, 2.0),
            Area::new(43.75, 22.25, 2.0, 2.0),
        ]));
        let mut renderer = Renderer::new(1.5);
        dots.draw(&mut renderer, area);
        assert_eq!(renderer.finish().len(), 2);
    }
}
