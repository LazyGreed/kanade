use super::super::*;

// the corner of an output a Desk widget stands in
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

impl Corner {
    pub const NAMES: &[&str] = &["top-left", "top-right", "bottom-left", "bottom-right"];

    pub fn name(self) -> &'static str {
        match self {
            Corner::TopLeft => "top-left",
            Corner::TopRight => "top-right",
            Corner::BottomLeft => "bottom-left",
            Corner::BottomRight => "bottom-right",
        }
    }

    pub fn named(name: &str) -> Corner {
        match name {
            "top-left" => Corner::TopLeft,
            "top-right" => Corner::TopRight,
            "bottom-left" => Corner::BottomLeft,
            _ => Corner::BottomRight,
        }
    }

    pub fn top(self) -> bool {
        matches!(self, Corner::TopLeft | Corner::TopRight)
    }

    pub fn left(self) -> bool {
        matches!(self, Corner::TopLeft | Corner::BottomLeft)
    }
}

// the Desk's faces, as `desk.place` names them, in the order the corner stack draws them
pub const DESK_FACES: &[&str] = &[
    "clock",
    "resources",
    "weather",
    "agenda",
    "notes",
    "media",
    "plugin-1",
    "plugin-2",
    "plugin-3",
];

// where a Desk face stands on one output: its top left corner, in whole logical pixels from the
// output's own. A face given none stands in the corner stack
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub size: Option<(u32, u32)>,
}

impl Spot {
    // as far from an output's corner as a place may be, which is past any output's size
    const FAR: i64 = 100_000;

    pub fn new(x: i32, y: i32) -> Self {
        Spot { x, y, size: None }
    }

    pub(super) fn read(face: &str, value: &Value) -> Result<Self, String> {
        let table = value
            .as_table()
            .ok_or_else(|| format!("{face}: expected {{ x = 100, y = 200 }}"))?;
        let whole = |key: &str| {
            table
                .get(key)
                .and_then(Value::as_integer)
                .filter(|at| (-Self::FAR..=Self::FAR).contains(at))
                .map(|at| at as i32)
                .ok_or_else(|| {
                    format!(
                        "{face}: expected {key} as whole px, {}-{} away",
                        -Self::FAR,
                        Self::FAR
                    )
                })
        };
        let (x, y) = (whole("x")?, whole("y")?);

        if let Some(key) = table
            .keys()
            .find(|key| !matches!(key.as_str(), "x" | "y" | "width" | "height"))
        {
            return Err(format!("{face}: unknown dimension or coordinate {key}"));
        }
        let mut spot = Self::new(x, y);
        if table.contains_key("width") || table.contains_key("height") {
            let dimension = |key: &str| {
                table
                    .get(key)
                    .and_then(Value::as_integer)
                    .filter(|v| (1..=Self::FAR).contains(v))
                    .map(|v| v as u32)
                    .ok_or_else(|| {
                        format!("{face}: expected {key} in whole px from 1 to {}", Self::FAR)
                    })
            };
            spot.size = Some((dimension("width")?, dimension("height")?));
        }
        Ok(spot)
    }

    pub fn value(self) -> Value {
        let mut table = toml::Table::new();

        table.insert(String::from("x"), Value::Integer(i64::from(self.x)));
        table.insert(String::from("y"), Value::Integer(i64::from(self.y)));
        if let Some((width, height)) = self.size {
            table.insert(String::from("width"), Value::Integer(i64::from(width)));
            table.insert(String::from("height"), Value::Integer(i64::from(height)));
        }

        Value::Table(table)
    }
}

pub const DESK: &[Setting] = &[
    Setting {
        key: "desk.clock",
        label: "Desk clock",
        help: "the time and date in large plain text on the desktop, under every window, one per output; the clock itself takes no click",
        kind: Kind::Switch(Field {
            get: |config| config.desk_clock,
            set: |config, on| config.desk_clock = on,
        }),
        tail: Tail {
            hint: Some("Show a clock on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.clock_corner",
        label: "Desk clock corner",
        help: "the corner of the output the Desk stands in",
        kind: Kind::Choice(
            Choices::named(Corner::NAMES),
            Field {
                get: |config| config.desk_clock_corner.name(),
                set: |config, name| config.desk_clock_corner = Corner::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Where the Desk stands"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.media",
        label: "Desk media buttons",
        help: "previous, play or pause and next buttons for the player on the desktop, under every window, one set per output; only the buttons take the pointer; needs the media Module",
        kind: Kind::Switch(Field {
            get: |config| config.desk_media,
            set: |config, on| config.desk_media = on,
        }),
        tail: Tail {
            hint: Some("Show media buttons on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.weather",
        label: "Desk weather",
        help: "the temperature and condition on the desktop, from the forecast already fetched; nothing while the weather Module is off or there is no forecast; takes no click",
        kind: Kind::Switch(Field {
            get: |config| config.desk_weather,
            set: |config, on| config.desk_weather = on,
        }),
        tail: Tail {
            hint: Some("Show the weather on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.agenda",
        label: "Desk agenda",
        help: "the next event's time on the desktop, from the calendar; nothing while the calendar Module is off or there is no event; takes no click",
        kind: Kind::Switch(Field {
            get: |config| config.desk_agenda,
            set: |config, on| config.desk_agenda = on,
        }),
        tail: Tail {
            hint: Some("Show the next event's time on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.agenda_titles",
        label: "Desk agenda titles",
        help: "the next event's title on the Desk agenda; off, the line is the time and the countdown; the title only when this is on",
        kind: Kind::Switch(Field {
            get: |config| config.desk_agenda_titles,
            set: |config, on| config.desk_agenda_titles = on,
        }),
        tail: Tail {
            hint: Some("Show event titles on the Desk"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.media_titles",
        label: "Desk media titles",
        help: "the playing track's title and artist on the desktop; off, neither is shown, and the player is not read for them; needs the media Module",
        kind: Kind::Switch(Field {
            get: |config| config.desk_media_titles,
            set: |config, on| config.desk_media_titles = on,
        }),
        tail: Tail {
            hint: Some("Show the track title and artist on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.notes",
        label: "Desk notes",
        help: "your notes on the desktop, newest last, in $XDG_STATE_HOME/kanade/desk-notes; a click on the card types into it in place and Escape keeps it; off, the card is not drawn and the file is not read",
        kind: Kind::Switch(Field {
            get: |config| config.desk_notes,
            set: |config, on| config.desk_notes = on,
        }),
        tail: Tail {
            hint: Some("Show notes you can type on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.resources",
        label: "Desk resources",
        help: "show CPU and memory usage on the desktop",
        kind: Kind::Switch(Field {
            get: |config| config.desk_resources,
            set: |config, on| config.desk_resources = on,
        }),
        tail: Tail {
            hint: Some("Show CPU and memory usage"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.edit",
        label: "Edit Desk widgets",
        help: "show handles to move and resize plugin widgets on the desktop",
        kind: Kind::Switch(Field {
            get: |config| config.desk_edit,
            set: |config, on| config.desk_edit = on,
        }),
        tail: Tail {
            hint: Some("Move and resize plugin widgets"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.place",
        label: "Desk face places",
        help: "set x and y in pixels from the output’s top left, optionally with width and height, for clock, resources, weather, agenda, notes, media, plugin-1, plugin-2 or plugin-3. Drag the bar to move a face or the diagonal grip to resize it",
        kind: Kind::DeskPlaces(Field {
            get: |config| config.desk_place.clone(),
            set: |config, place| config.desk_place = place,
        }),
        tail: Tail {
            hint: None,
            example: Some("{ clock = { x = 40, y = 40 } }"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
];
