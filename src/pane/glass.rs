// Ease the specular lip on HDR displays without changing the fill or outline.
pub(super) fn highlight(mut edge: [f32; 4], hdr: bool) -> [f32; 4] {
    if hdr {
        edge[3] *= 0.85;
    }
    edge
}

// The raised step follows the visible wallpaper ramp, including theme transitions.
// Increase its chroma only as far as all three encoded channels have headroom.
pub(super) fn depth(surface: [f32; 3], raised: [f32; 3]) -> [f32; 4] {
    let luma = |[r, g, b]: [f32; 3]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let gray = luma(raised);
    let mut gain = 1.45_f32;
    for channel in raised {
        if channel > gray {
            gain = gain.min((1.0 - gray) / (channel - gray));
        } else if channel < gray {
            gain = gain.min(gray / (gray - channel));
        }
    }
    let [r, g, b] = raised.map(|c| (gray + gain * (c - gray)).clamp(0.0, 1.0));
    // Fade between dark and light cutoff colors without switching at ink polarity.
    let t = ((luma(surface) - 0.25) / 0.5).clamp(0.0, 1.0);
    [r, g, b, 0.06 + 0.13 * t * t * (3.0 - 2.0 * t)]
}

#[cfg(test)]
mod tests {
    use super::{depth, highlight};

    #[test]
    fn hdr_only_softens_specular_alpha() {
        let edge = [0.9, 0.8, 1.0, 0.5];
        assert_eq!(highlight(edge, false), edge);
        assert_eq!(highlight(edge, true), [0.9, 0.8, 1.0, 0.425]);
        assert_eq!(highlight([0.0; 4], true), [0.0; 4]);
    }

    #[test]
    fn depth_preserves_neutrals_and_saturates_within_gamut() {
        for gray in [0.0, 0.5, 1.0] {
            let tint = depth([gray; 3], [gray; 3]);
            assert_eq!(tint[..3], [gray; 3]);
        }
        let [r, _, b, _] = depth([0.0; 3], [0.2, 0.4, 0.6]);
        assert!(b - r > 0.5);
        for peak in 0..3 {
            for i in 0..=255 {
                let mut color = [i as f32 / 255.0; 3];
                color[peak] = 1.0;
                assert!(depth(color, color).iter().all(|c| (0.0..=1.0).contains(c)));
            }
        }
    }

    #[test]
    fn cutoff_blends_continuously_between_tones() {
        let amount = |v| depth([v; 3], [v; 3])[3];
        let mut previous = amount(0.0);
        for i in 1..=255 {
            let next = amount(i as f32 / 255.0);
            assert!((0.0..0.002).contains(&(next - previous)));
            previous = next;
        }
        assert!((previous - 0.19).abs() < 1e-6);
    }
}
