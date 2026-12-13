use vello::Scene;
use vello::kurbo;
use vello::peniko::{self, Compose, Fill, Mix};

use crate::graphics::{Area, BezierPath, Color, Corners, Transform};

use super::convert::{affine, bezier, paint};

pub(super) fn drop_shadow(
    scene: &mut Scene,
    area: Area,
    radius: Corners,
    transform: Transform,
    color: Color,
    blur: f32,
) {
    let transform = affine(transform);
    let spread = deviation(blur);

    match quadrants(area, radius, spread) {
        Some(quadrants) => {
            for (corner, clip) in quadrants {
                scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, transform, &clip);

                scene.draw_blurred_rounded_rect(
                    transform,
                    rounded(area),
                    paint(color),
                    f64::from(corner),
                    spread,
                );

                scene.pop_layer();
            }
        }

        None => scene.draw_blurred_rounded_rect(
            transform,
            rounded(area),
            paint(color),
            f64::from(radius.largest()),
            spread,
        ),
    }
}

pub(super) fn inner_shadow(
    scene: &mut Scene,
    clip: &BezierPath,
    hole: Area,
    radius: Corners,
    transform: Transform,
    color: Color,
    blur: f32,
) {
    let transform = affine(transform);

    let clip = bezier(clip);
    let spread = deviation(blur);

    // a layer of its own, so cutting the hole only reaches the shadow and not the fill
    scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, transform, &clip);

    scene.fill(Fill::NonZero, transform, paint(color), None, &clip);

    // whatever is drawn in this layer is taken away from the shadow instead of added
    scene.push_layer(Fill::NonZero, Compose::DestOut, 1.0, transform, &clip);

    match quadrants(hole, radius, spread) {
        Some(quadrants) => {
            for (corner, clip) in quadrants {
                scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, transform, &clip);

                scene.draw_blurred_rounded_rect(
                    transform,
                    rounded(hole),
                    peniko::Color::BLACK,
                    f64::from(corner),
                    spread,
                );

                scene.pop_layer();
            }
        }

        None => scene.draw_blurred_rounded_rect(
            transform,
            rounded(hole),
            peniko::Color::BLACK,
            f64::from(radius.largest()),
            spread,
        ),
    }

    scene.pop_layer();

    scene.pop_layer();
}

/*
 * A blurred rounded rect takes one corner radius, so a rect whose corners differ is drawn once per
 * quadrant, each clipped to its corner: within a quadrant only that corner bends the outline, and
 * the straight edges agree at any radius, so the pieces meet without a seam. None when one radius
 * serves every corner, or when a corner, with its blur, could reach the middle where the quadrants
 * meet: the rect is then drawn whole with the largest corner.
 */
fn quadrants(area: Area, radius: Corners, spread: f64) -> Option<[(f32, kurbo::Rect); 4]> {
    let [top_left, top_right, bottom_right, bottom_left] = radius.to_array();
    let largest = radius.largest();

    if [top_left, top_right, bottom_right, bottom_left]
        .iter()
        .all(|corner| *corner == largest)
    {
        return None;
    }

    // as far as the blur reaches past the rect, so a clip holds all of its corner's shadow
    let margin = 2.5 * spread + 1.0;
    let (width, height) = (f64::from(area.width), f64::from(area.height));

    if width / 2.0 < f64::from(largest) + margin || height / 2.0 < f64::from(largest) + margin {
        return None;
    }

    let (left, top) = (f64::from(area.x), f64::from(area.y));
    let (right, bottom) = (left + width, top + height);
    let (middle_x, middle_y) = (left + width / 2.0, top + height / 2.0);

    Some([
        (
            top_left,
            kurbo::Rect::new(left - margin, top - margin, middle_x, middle_y),
        ),
        (
            top_right,
            kurbo::Rect::new(middle_x, top - margin, right + margin, middle_y),
        ),
        (
            bottom_right,
            kurbo::Rect::new(middle_x, middle_y, right + margin, bottom + margin),
        ),
        (
            bottom_left,
            kurbo::Rect::new(left - margin, middle_y, middle_x, bottom + margin),
        ),
    ])
}

fn rounded(area: Area) -> kurbo::Rect {
    let right = area.x + area.width;
    let bottom = area.y + area.height;

    kurbo::Rect::new(
        f64::from(area.x),
        f64::from(area.y),
        f64::from(right),
        f64::from(bottom),
    )
}

// like css, a shadow's blur reaches twice as far as the spread of the gaussian behind it
pub(super) fn deviation(blur: f32) -> f64 {
    f64::from(blur) / 2.0
}

#[cfg(test)]
mod tests {
    use super::{Area, Corners, quadrants};

    // the four clips tile the rect and the reach of its blur exactly, each holding its own corner,
    // so no piece of the shadow is drawn twice or missed
    #[test]
    fn quadrant_clips_tile_the_blurred_rect() {
        let area = Area::new(10.0, 20.0, 300.0, 200.0);
        let radius = Corners {
            top_left: 4.0,
            top_right: 16.0,
            bottom_right: 8.0,
            bottom_left: 20.0,
            continuous: false,
        };
        let spread = 6.0;
        let margin = 2.5 * spread + 1.0;

        let quadrants = quadrants(area, radius, spread).expect("unequal corners split");

        assert_eq!(quadrants.map(|(corner, _)| corner), [4.0, 16.0, 8.0, 20.0]);

        let [top_left, top_right, bottom_right, bottom_left] = quadrants.map(|(_, clip)| clip);

        // each meets the next with no gap and no overlap
        assert_eq!(top_left.x1, top_right.x0);
        assert_eq!(top_left.y1, bottom_left.y0);
        assert_eq!(top_right.y1, bottom_right.y0);
        assert_eq!(bottom_left.x1, bottom_right.x0);

        // together they are the rect and the reach of its blur
        let reach = 2.0 * margin;
        let inflated = (f64::from(area.width) + reach) * (f64::from(area.height) + reach);
        let tiled: f64 = [top_left, top_right, bottom_right, bottom_left]
            .iter()
            .map(|clip| (clip.x1 - clip.x0) * (clip.y1 - clip.y0))
            .sum();

        assert!((tiled - inflated).abs() < 1e-6);

        // and each holds its own corner of the rect
        let corners = [
            (area.x, area.y, top_left),
            (area.x + area.width, area.y, top_right),
            (area.x + area.width, area.y + area.height, bottom_right),
            (area.x, area.y + area.height, bottom_left),
        ];

        for (x, y, clip) in corners {
            let (x, y) = (f64::from(x), f64::from(y));

            assert!(x >= clip.x0 && x <= clip.x1 && y >= clip.y0 && y <= clip.y1);
        }
    }

    // one radius serves every corner: the rect is drawn whole, as before
    #[test]
    fn equal_corners_are_one_draw() {
        let area = Area::new(0.0, 0.0, 100.0, 100.0);

        assert!(quadrants(area, Corners::from(12.0), 6.0).is_none());
    }

    // a rect too small for a corner and its blur to stay in their quadrant is drawn whole with the
    // largest corner rather than seamed
    #[test]
    fn small_rects_do_not_split() {
        let area = Area::new(0.0, 0.0, 20.0, 20.0);
        let radius = Corners {
            top_left: 2.0,
            top_right: 9.0,
            bottom_right: 2.0,
            bottom_left: 9.0,
            continuous: false,
        };

        assert!(quadrants(area, radius, 6.0).is_none());
    }
}
