//! Appearance adapters and wallpaper-derived theme roles.

mod adapters;
pub mod child;
mod matugen;
pub(crate) use matugen::{active_roles, hex};
pub mod pywalfox;

use crate::config::{Appearance, Config};
use crate::look::{Finish, Tone};
use crate::theme::ThemeRoles;

pub const MATUGEN: &str = "matugen";

pub(crate) fn sync_changed(old: &Appearance, new: &Appearance) -> bool {
    old.sync != new.sync
        || new.sync
            && (old.tone != new.tone
                || old.profile != new.profile
                || old.finish != new.finish
                || old.shape != new.shape
                || old.accent != new.accent
                || old.custom_accent != new.custom_accent
                || old.surface != new.surface
                || old.foreground != new.foreground
                || old.app_overrides != new.app_overrides
                || old.high_contrast != new.high_contrast
                || old.icon_theme != new.icon_theme
                || old.cursor_theme != new.cursor_theme)
}

#[test]
fn appearance_sync_tracks_global_visual_changes_only_while_enabled() {
    use crate::look::{Accent, Corners, Profile};
    let mut a = Appearance::default();
    let mut b = a.clone();
    b.app_overrides = "foot=off".into();
    assert!(!sync_changed(&a, &b));
    b.app_overrides.clear();
    b.profile = Profile::Notebook;
    assert!(!sync_changed(&a, &b));
    a.sync = true;
    assert!(sync_changed(&a, &b));
    assert!(sync_changed(&b, &a));
    b.sync = true;
    assert!(sync_changed(&a, &b));
    for change in [
        |a: &mut Appearance| a.shape = Corners::Balanced,
        |a: &mut Appearance| a.finish = Finish::Blur,
        |a: &mut Appearance| a.tone = Tone::Light,
        |a: &mut Appearance| a.accent = Accent::Wallpaper,
        |a: &mut Appearance| a.custom_accent = Some("#ffffff".into()),
        |a: &mut Appearance| a.surface = Some("#121212".into()),
        |a: &mut Appearance| a.foreground = Some("#eeeeee".into()),
        |a: &mut Appearance| a.app_overrides = "kitty=dark".into(),
        |a: &mut Appearance| a.high_contrast = true,
        |a: &mut Appearance| a.icon_theme = Some("Papirus".into()),
        |a: &mut Appearance| a.cursor_theme = Some("Breeze".into()),
    ] {
        let mut changed = a.clone();
        change(&mut changed);
        assert!(sync_changed(&a, &changed));
    }
    let mut scaled = a.clone();
    scaled.scale += 10;
    assert!(!sync_changed(&a, &scaled));
}

pub fn sync(config: &Config) {
    adapters::sync(config);
}

pub fn tone_changed(tone: Tone) {
    matugen::tone_changed(tone);
}

pub fn wallpaper(path: std::path::PathBuf) {
    matugen::wallpaper(path);
}

pub fn seed_wallpaper(path: std::path::PathBuf) {
    matugen::seed_wallpaper(path);
}

// a wallpaper shown from outside Kanade, such as `awww img`
pub fn shown_wallpaper(path: std::path::PathBuf) {
    matugen::shown_wallpaper(path);
}

pub fn roles(tone: Tone) -> ThemeRoles {
    matugen::roles(tone)
}

// the Island, Dock and Banners' ramp in a finish
pub fn island_roles(finish: Finish, tone: Tone) -> ThemeRoles {
    matugen::island_roles(finish, tone)
}
