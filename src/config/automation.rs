use chrono::{Datelike, Timelike};

use super::*;

impl Appearance {
    pub(super) fn apply_profile(&mut self) {
        (self.finish, self.shape, self.accent) = match self.profile {
            Profile::Custom => return,
            Profile::Studio => (Finish::Mono, Corners::Balanced, Accent::Finish),
            Profile::Notebook => (Finish::Paper, Corners::Square, Accent::Finish),
            Profile::Glass => (Finish::Blur, Corners::Rounded, Accent::Wallpaper),
        };
    }

    pub(super) fn apply_contrast(&mut self) {
        if self.high_contrast {
            self.finish = self.finish.solid(self.tone);
        }
    }

    pub(crate) fn automatic(&self) -> bool {
        self.tone_mode != ToneMode::Manual || self.profile_mode != ToneMode::Manual
    }

    fn phase_at(&self, mode: ToneMode, seconds: i64, location: Option<Location>) -> Option<Tone> {
        if mode == ToneMode::Manual {
            return None;
        }
        if mode == ToneMode::Sun
            && let Some(day) = location.and_then(|at| daylight(seconds, at))
        {
            return Some(if day { Tone::Light } else { Tone::Dark });
        }
        let local = crate::clock::local_time(seconds)?;
        self.scheduled(DayTime {
            hour: local.hour() as u8,
            minute: local.minute() as u8,
        })
    }

    fn scheduled(&self, now: DayTime) -> Option<Tone> {
        let light = self.light_at.unwrap_or(DayTime { hour: 7, minute: 0 });
        let dark = self.dark_at.unwrap_or(DayTime {
            hour: 19,
            minute: 0,
        });
        let day = match light.cmp(&dark) {
            std::cmp::Ordering::Less => light <= now && now < dark,
            std::cmp::Ordering::Greater => light <= now || now < dark,
            std::cmp::Ordering::Equal => return None,
        };
        Some(if day { Tone::Light } else { Tone::Dark })
    }
}

impl Config {
    pub(crate) fn refresh_tone(&mut self, seconds: i64) -> bool {
        let a = &mut self.appearance;
        let old = (a.tone, a.profile);
        let manual = *a.requested.get_or_insert(Requested {
            tone: a.tone,
            profile: a.profile,
            finish: a.finish,
            shape: a.shape,
            accent: a.accent,
        });
        let phase = a.phase_at(a.tone_mode, seconds, self.location);
        let profile_phase = if a.profile_mode == a.tone_mode {
            phase
        } else {
            a.phase_at(a.profile_mode, seconds, self.location)
        };
        a.profile = match profile_phase {
            Some(Tone::Light) => a.day_profile,
            Some(Tone::Dark) => a.night_profile,
            None => manual.profile,
        };
        a.tone = phase.unwrap_or(manual.tone);
        (a.finish, a.shape, a.accent) = (manual.finish, manual.shape, manual.accent);
        a.apply_profile();
        a.apply_contrast();
        old != (a.tone, a.profile)
    }
}

// NOAA fractional-year approximation. Work in UTC solar minutes so longitude,
// daylight saving and the local date boundary cannot shift the sun twice.
fn daylight(seconds: i64, at: Location) -> Option<bool> {
    let utc = chrono::DateTime::from_timestamp(seconds, 0)?;
    let minutes = f64::from(utc.num_seconds_from_midnight()) / 60.0;
    let year = if utc.date_naive().leap_year() {
        366.0
    } else {
        365.0
    };
    let g = std::f64::consts::TAU / year * (f64::from(utc.ordinal0()) + minutes / 1440.0 - 0.5);
    let (s, c) = g.sin_cos();
    let (s2, c2) = (2.0 * g).sin_cos();
    let (s3, c3) = (3.0 * g).sin_cos();
    let equation =
        229.18 * (0.000075 + 0.001868 * c - 0.032077 * s - 0.014615 * c2 - 0.040849 * s2);
    let declination = 0.006918 - 0.399912 * c + 0.070257 * s - 0.006758 * c2 + 0.000907 * s2
        - 0.002697 * c3
        + 0.00148 * s3;
    let lat = at.latitude.to_radians();
    let cosine = 90.833_f64.to_radians().cos() / (lat.cos() * declination.cos())
        - lat.tan() * declination.tan();
    if !(-1.0..1.0).contains(&cosine) {
        return None;
    }
    let half_day = 4.0 * cosine.acos().to_degrees();
    let solar = (minutes + equation + 4.0 * at.longitude).rem_euclid(1440.0);
    Some((720.0 - half_day..720.0 + half_day).contains(&solar))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inclusive_start_exclusive_end_and_midnight() {
        let mut a = Appearance::default();
        let time = |hour| DayTime { hour, minute: 0 };
        assert_eq!(a.scheduled(time(7)), Some(Tone::Light));
        assert_eq!(a.scheduled(time(19)), Some(Tone::Dark));
        a.light_at = Some(time(20));
        a.dark_at = Some(time(5));
        assert_eq!(a.scheduled(time(0)), Some(Tone::Light));
        assert_eq!(a.scheduled(time(12)), Some(Tone::Dark));
        a.dark_at = a.light_at;
        assert_eq!(a.scheduled(time(0)), None);
    }

    #[test]
    fn refresh_restores_the_original_material_before_applying_contrast() {
        let mut cfg = Config {
            location: Some(Location::new(0., 0.).unwrap()),
            ..Config::default()
        };
        cfg.appearance.tone_mode = ToneMode::Sun;
        cfg.appearance.finish = Finish::Blur;
        cfg.appearance.high_contrast = true;
        assert!(cfg.refresh_tone(43_200));
        assert_eq!(cfg.appearance.tone, Tone::Light);
        assert_eq!(cfg.appearance.finish, Finish::Paper);
        assert!(!cfg.refresh_tone(43_260));
        assert!(cfg.refresh_tone(86_400));
        assert_eq!(cfg.appearance.tone, Tone::Dark);
        assert_eq!(cfg.appearance.finish, Finish::Mono);
    }

    #[test]
    fn sun_tracks_longitude_and_falls_back_at_the_poles() {
        let at = |lat, lon| Location::new(lat, lon).unwrap();
        let noon = 43200;
        assert_eq!(daylight(noon, at(0., 0.)), Some(true));
        assert_eq!(daylight(noon, at(0., 180.)), Some(false));
        assert_eq!(daylight(noon, at(90., 0.)), None);
        let mut a = Appearance {
            tone_mode: ToneMode::Schedule,
            ..Appearance::default()
        };
        let fixed = a.phase_at(a.tone_mode, noon, None);
        a.tone_mode = ToneMode::Sun;
        assert_eq!(a.phase_at(a.tone_mode, noon, None), fixed);
        assert_eq!(a.phase_at(a.tone_mode, noon, Some(at(90., 0.))), fixed);
    }
}
