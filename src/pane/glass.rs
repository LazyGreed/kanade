// Ease the specular lip on HDR displays without changing the fill or outline.
pub(super) fn highlight(mut edge: [f32; 4], hdr: bool) -> [f32; 4] {
    if hdr {
        edge[3] *= 0.85;
    }
    edge
}

// The wallpaper balance is positive for dark-on-dark, negative for light-on-light.
// Give pale glass a darker shoulder so the white lip remains distinct.
pub(super) fn adapt(mut edge: [f32; 4], mut tint: [f32; 4], balance: f32) -> ([f32; 4], [f32; 4]) {
    if !balance.is_finite() {
        return (edge, tint);
    }
    let balance = balance.clamp(-1.0, 1.0);
    edge[3] *= 1.0 + 0.30 * balance * (1.0 - edge[3]);
    let target = if balance > 0.0 { 1.0 } else { 0.0 };
    for channel in &mut tint[..3] {
        *channel += (target - *channel) * (0.12 * balance.abs());
    }
    (edge, tint)
}

// Reflect accent chroma in the bevel without importing the accent's brightness.
// Scale the shift to fit the available gamut, keeping the raised step's luma.
pub(super) fn reflection(mut tint: [f32; 4], accent: [f32; 3]) -> [f32; 4] {
    let [r, g, b] = accent;
    let gray = g + 0.2126 * (r - g) + 0.0722 * (b - g);
    let shift = accent.map(|c| c - gray);
    shift_in_gamut(&mut tint, shift, 0.16);
    tint
}

fn shift_in_gamut(tint: &mut [f32; 4], shift: [f32; 3], mut gain: f32) {
    for (&base, delta) in tint.iter().zip(shift) {
        if delta > 0.0 {
            gain = gain.min((1.0 - base) / delta);
        } else if delta < 0.0 {
            gain = gain.min(-base / delta);
        }
    }
    for (base, delta) in tint.iter_mut().zip(shift) {
        *base = (*base + gain * delta).clamp(0.0, 1.0);
    }
}

// The raised step follows the visible wallpaper ramp, including theme transitions.
// Increase its chroma only as far as all three encoded channels have headroom.
pub(super) fn depth(surface: [f32; 3], raised: [f32; 3]) -> [f32; 4] {
    let luma = |[r, g, b]: [f32; 3]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let gray = luma(raised);
    let [r, g, b] = raised;
    // Fade between dark and light cutoff colors without switching at ink polarity.
    let t = ((luma(surface) - 0.25) / 0.5).clamp(0.0, 1.0);
    let mut tint = [r, g, b, 0.06 + 0.13 * t * t * (3.0 - 2.0 * t)];
    shift_in_gamut(&mut tint, raised.map(|c| c - gray), 0.45);
    tint
}

#[cfg(test)]
mod tests {
    use super::{adapt, depth, highlight, reflection};

    #[test]
    fn wallpaper_balance_separates_the_lip_from_the_shoulder() {
        let edge = [1.0, 1.0, 1.0, 0.5];
        let tint = [0.3, 0.4, 0.5, 0.19];
        for balance in [0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(adapt(edge, tint, balance), (edge, tint));
        }
        for sign in [-1.0, 1.0] {
            let (lip, shoulder) = adapt(edge, tint, sign);
            assert_eq!(adapt(edge, tint, 2.0 * sign), (lip, shoulder));
            assert_eq!(lip[..3], edge[..3]);
            assert_eq!(shoulder[3], tint[3]);
            assert!((lip[3] - edge[3]) * sign > 0.0);
            assert!((shoulder[0] - tint[0]) * sign > 0.0);
            assert!(lip.iter().chain(&shoulder).all(|c| (0.0..=1.0).contains(c)));
            assert_eq!(adapt([0.0; 4], tint, sign).0, [0.0; 4]);
        }
    }

    #[test]
    fn reflected_accent_preserves_luma_and_cutoff_at_both_gamut_limits() {
        for gray in [0.0, 0.01, 0.5, 0.99, 1.0] {
            let base = [gray, gray, gray, 0.19];
            assert_eq!(reflection(base, [0.4; 3]), base);
            let [r, g, b, cutoff] = reflection(base, [0.0, 0.25, 1.0]);
            assert!((0.0..=1.0).contains(&r) && r <= g && g <= b && b <= 1.0);
            assert!((0.2126 * r + 0.7152 * g + 0.0722 * b - gray).abs() < 1e-6);
            assert_eq!(cutoff, base[3]);
            if gray == 0.5 {
                assert!(b - r > 0.15);
            }
        }
    }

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
