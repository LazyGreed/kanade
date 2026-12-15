use vello::Scene;
use vello::wgpu::Texture;

use super::Gpu;

const MAX_PAINTED_BYTES: u64 = 64 * 1024 * 1024;

// what vello drew at one place in the frame, kept with the scene that drew it
pub struct Painted {
    scene: Scene,
    result: Texture,
}

/*
 * vello costs about the same however little it draws, and most frames
 * draw the same shapes as the frame before, like a ring that didn't move,
 * so an unchanged scene lays last frame's result again instead
 */
impl Gpu {
    // last frame's result for the scene painted at this place, if nothing changed
    pub(super) fn unchanged(
        &self,
        index: usize,
        scene: &Scene,
        size: (u32, u32),
    ) -> Option<&Texture> {
        let Some(Some(painted)) = self.painted.get(index) else {
            return None;
        };

        let same_size = (painted.result.width(), painted.result.height()) == size;

        if !same_size || !same(&painted.scene, scene) {
            return None;
        }

        Some(&painted.result)
    }

    // scenes with images or gradients point at textures that can change, so those are never kept
    pub(super) fn keep(&mut self, index: usize, scene: &Scene, result: Texture) {
        if self.painted.len() <= index {
            self.painted.resize_with(index + 1, || None);
        }

        let painted = if cacheable(scene) {
            Some(Painted {
                scene: scene.clone(),
                result,
            })
        } else {
            self.give_back(result);

            None
        };

        // Retire the previous texture only after its replacement has been rendered and laid.
        if let Some(old) = std::mem::replace(&mut self.painted[index], painted) {
            self.give_back(old.result);
        }
    }

    // places this frame didn't reach are gone, like a closed popup
    pub(super) fn forget_unpainted(&mut self) {
        while self.painted.len() > self.painting {
            let Some(Some(old)) = self.painted.pop() else {
                continue;
            };

            self.give_back(old.result);
        }

        // Charge the final slots once, including cache hits. Holes preserve paint order.
        let mut remaining = MAX_PAINTED_BYTES;
        for index in 0..self.painted.len() {
            if let Some(old) = take_excess(&mut self.painted[index], &mut remaining, |painted| {
                (painted.result.width(), painted.result.height())
            }) {
                self.give_back(old.result);
            }
        }
    }
}

fn take_excess<T>(
    slot: &mut Option<T>,
    remaining: &mut u64,
    dimensions: impl FnOnce(&T) -> (u32, u32),
) -> Option<T> {
    let (width, height) = dimensions(slot.as_ref()?);
    let bytes = (u64::from(width) * u64::from(height)).saturating_mul(4);
    if bytes > *remaining {
        return slot.take();
    }
    *remaining -= bytes;
    None
}

fn cacheable(scene: &Scene) -> bool {
    let resources = &scene.encoding().resources;
    resources.patches.is_empty() && resources.glyph_runs.is_empty()
}

fn same(kept: &Scene, scene: &Scene) -> bool {
    if !cacheable(scene) {
        return false;
    }
    let kept = kept.encoding();
    let scene = scene.encoding();

    kept.path_tags == scene.path_tags
        && kept.path_data == scene.path_data
        && kept.draw_tags == scene.draw_tags
        && kept.draw_data == scene.draw_data
        && kept.transforms == scene.transforms
        && kept.styles == scene.styles
        && kept.flags == scene.flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn painted_slots_keep_exactly_the_budget_without_shifting_later_hits() {
        let half = (4096, 2048);
        let too_large = (4096, 2049);
        let pixel = (1, 1);
        let mut slots = [Some(half), Some(too_large), None, Some(half), Some(pixel)];
        let mut remaining = MAX_PAINTED_BYTES;
        let retired: Vec<_> = slots
            .iter_mut()
            .filter_map(|slot| take_excess(slot, &mut remaining, |&size| size))
            .collect();

        assert_eq!(remaining, 0);
        assert_eq!(retired, [too_large, pixel]);
        assert_eq!(slots, [Some(half), None, None, Some(half), None]);
    }
}
