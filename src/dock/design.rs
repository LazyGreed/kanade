use super::*;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::sync::mpsc::{self, Receiver, SyncSender};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Curve {
    #[default]
    Classic,
    Focused,
    Broad,
}

impl Curve {
    // Integrate each symmetric profile over the icon's footprint. The row normalizes
    // the peak, so changing the falloff preserves the user's maximum icon size.
    pub(super) fn integral(self, u: f32) -> f32 {
        match self {
            Self::Classic => 0.5 * (u + (PI * u).sin() / PI),
            Self::Focused => u - u.abs() * u + u.powi(3) / 3.0,
            Self::Broad => u - u.powi(3) / 3.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Indicator {
    #[default]
    Adaptive,
    Dot,
    Bar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Separator {
    #[default]
    Line,
    Short,
    Gap,
}

impl Separator {
    pub(super) fn height(self, icon: f32) -> Option<f32> {
        match self {
            Self::Line => Some((icon * DIVIDER_RATIO).round()),
            Self::Short => Some((icon * 0.4).round()),
            Self::Gap => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Treatment {
    #[default]
    Original,
    Tile,
    Circle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Design {
    pub(super) curve: Curve,
    pub(super) indicator: Indicator,
    pub(super) separator: Separator,
    pub(super) icons: Treatment,
}

#[derive(Clone, Copy)]
pub(super) enum Setting {
    Curve,
    Indicator,
    Separator,
    Icons,
}

impl Setting {
    pub(super) const ALL: [Self; 4] = [Self::Curve, Self::Indicator, Self::Separator, Self::Icons];

    pub(super) fn label(self, design: Design) -> String {
        match self {
            Self::Curve => format!("Dock curve · {:?}", design.curve),
            Self::Indicator => format!("Indicator · {:?}", design.indicator),
            Self::Separator => format!("Separator · {:?}", design.separator),
            Self::Icons => format!("Dock icons · {:?}", design.icons),
        }
    }

    fn cycle(self, d: &mut Design) {
        match self {
            Self::Curve => {
                d.curve = match d.curve {
                    Curve::Classic => Curve::Focused,
                    Curve::Focused => Curve::Broad,
                    Curve::Broad => Curve::Classic,
                }
            }
            Self::Indicator => {
                d.indicator = match d.indicator {
                    Indicator::Adaptive => Indicator::Dot,
                    Indicator::Dot => Indicator::Bar,
                    Indicator::Bar => Indicator::Adaptive,
                }
            }
            Self::Separator => {
                d.separator = match d.separator {
                    Separator::Line => Separator::Short,
                    Separator::Short => Separator::Gap,
                    Separator::Gap => Separator::Line,
                }
            }
            Self::Icons => {
                d.icons = match d.icons {
                    Treatment::Original => Treatment::Tile,
                    Treatment::Tile => Treatment::Circle,
                    Treatment::Circle => Treatment::Original,
                }
            }
        }
    }

    pub(super) fn apply(self) {
        let mut prefs = Preferences::write();
        self.cycle(&mut prefs.design);
        prefs.edited = true;
        let _ = SAVES.0.try_send(());
    }
}

pub(super) fn current() -> Design {
    Preferences::read().design
}

struct Preferences {
    design: Design,
    edited: bool,
}

static SAVES: LazyLock<(SyncSender<()>, Mutex<Receiver<()>>)> = LazyLock::new(|| {
    let (tx, rx) = mpsc::sync_channel(1);
    (tx, Mutex::new(rx))
});

impl Service for Preferences {
    const LISTENS: bool = true;
    fn new() -> Self {
        Self {
            design: Design::default(),
            edited: false,
        }
    }
    fn listen() {
        let Some(base) = config::base(
            "XDG_STATE_HOME",
            ".local/state",
            std::env::var("HOME").ok().as_deref(),
        ) else {
            return;
        };
        let path = base.join("kanade/dock-design.json");
        if let Ok(file) = std::fs::File::open(&path)
            && let Some(design) = decode(file)
        {
            let mut prefs = Self::write();
            if prefs.edited || prefs.design == design {
                prefs.quiet()
            } else {
                prefs.design = design;
            }
        }
        while SAVES.1.locked().recv().is_ok() {
            let design = current();
            let bytes = serde_json::to_vec(&design).expect("Dock choices serialize as strings");
            if let Err(error) = crate::atomic::write(&path, &bytes, crate::atomic::Mode::Private) {
                eprintln!("dock: cannot save {}: {error}", path.display());
            }
        }
    }
}

fn decode(file: impl Read) -> Option<Design> {
    const LIMIT: usize = 1024;
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > LIMIT {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

#[test]
fn menu_choices_round_trip_and_wrap() {
    for setting in Setting::ALL {
        let mut d = Design::default();
        for _ in 0..3 {
            let before = setting.label(d);
            setting.cycle(&mut d);
            assert_ne!(before, setting.label(d));
            assert_eq!(decode(serde_json::to_vec(&d).unwrap().as_slice()), Some(d));
        }
        assert_eq!(d, Design::default());
    }
    assert_eq!(decode(br#"{"curve":"invalid"}"#.as_slice()), None);
    assert_eq!(decode(format!("{{}}{}", " ".repeat(1023)).as_bytes()), None);
}

#[test]
fn profiles_are_symmetric_and_distinct() {
    let near = |curve: Curve, x: f32| {
        (curve.integral(x + 0.1) - curve.integral(x - 0.1)) / (2.0 * curve.integral(0.1))
    };
    for curve in [Curve::Classic, Curve::Focused, Curve::Broad] {
        assert_eq!(near(curve, 0.0), 1.0);
        assert_eq!(near(curve, 0.5), near(curve, -0.5));
    }
    assert!(near(Curve::Focused, 0.5) < near(Curve::Classic, 0.5));
    assert!(near(Curve::Classic, 0.5) < near(Curve::Broad, 0.5));
}
