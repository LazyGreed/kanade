use super::*;
use geometry::Edge;

// The grip occupies only the centre of the free rim, opposite the output edge.
fn region(body: Rect, edge: Edge) -> Rect {
    let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
    let (width, height) = if horizontal {
        (72.0, 10.0)
    } else {
        (10.0, 72.0)
    };
    let w = (body.width - width).max(0.0);
    let h = (body.height - height).max(0.0);
    let (x, y) = match edge {
        Edge::Top => (w / 2.0, h),
        Edge::Bottom => (w / 2.0, 0.0),
        Edge::Left => (w, h / 2.0),
        Edge::Right => (0.0, h / 2.0),
    };
    Rect {
        x,
        y,
        width: width.min(body.width),
        height: height.min(body.height),
    }
}

pub(super) fn grip(monitor: &str, body: Rect, edge: Edge, visit: u64, active: bool) -> Rectangle {
    let area = region(body, edge);
    let (w, h) = if area.width > area.height {
        (36.0, 3.0)
    } else {
        (3.0, 36.0)
    };
    let start = monitor.to_owned();
    let motion = start.clone();
    let end = start.clone();
    Rectangle::new()
        .width(area.width)
        .height(area.height)
        .translate(area.x, area.y)
        .align_child(Center, Center)
        .identity(("panel-grip", monitor, visit, edge as u8))
        .semantics(|| Semantics::new(Role::Region, "Drag toward screen edge to dismiss"))
        .cursor(if active {
            kanade_runtime::Cursor::Grabbing
        } else {
            kanade_runtime::Cursor::Grab
        })
        // Click-drag captures only a widget with its own click target. A tap does nothing.
        .on_click(|_| {})
        .on_click_drag(
            move || IslandService::write().begin_dismiss(&start, visit, Instant::now()),
            move |dx, dy| IslandService::write().drag_dismiss(&motion, dx, dy, Instant::now()),
            move |released| {
                IslandService::write().end_dismiss(&end, released, Instant::now());
                true
            },
        )
        .child(
            Rectangle::new()
                .width(w)
                .height(h)
                .radius(1.5)
                .fill(theme::island().on_surface_variant),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grip_leaves_the_panel_centre_and_corners_free() {
        let body = Rect {
            x: 20.0,
            y: 40.0,
            width: 320.0,
            height: 240.0,
        };
        for (edge, x, y) in [
            (Edge::Top, 160., 235.),
            (Edge::Bottom, 160., 5.),
            (Edge::Left, 315., 120.),
            (Edge::Right, 5., 120.),
        ] {
            let grip = region(body, edge);
            assert!(grip.holds(x, y));
            assert!(!grip.holds(160., 120.));
            assert!(!grip.holds(5., 5.));
        }
    }
}
