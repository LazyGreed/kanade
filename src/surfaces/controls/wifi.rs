//! The Controls Surface's Wi-Fi sub-surface: the networks in range, strongest after the joined and
//! saved ones, and the password a secured one asks for. Each network says how it is joined, or why
//! its last join failed. A password shows as dots only.

use kanade_runtime::{Center, Column, End, Rectangle, Row, Stack, Text, Widget, children};

use super::WIDTH;
use super::focus::{Act, At};
use super::list::{self, BADGE, GAP, HEADER};
use crate::icon::Icon;
use crate::sources::system::Radio;
use crate::sources::wifi::{self, Failure, Join, Link, Networks, Secret, Security};
use crate::surfaces::password;
use crate::theme::{self, DISABLED};

// the networks it lists, by name, one a row: none while the radio is not on
pub fn rows(radio: Radio, networks: &Networks) -> Vec<Vec<(At, f32)>> {
    if radio != Radio::On {
        return Vec::new();
    }

    networks
        .list
        .iter()
        .map(|network| vec![(At::Network(network.ssid.clone()), 0.5)])
        .collect()
}

/*
 * the header, then the networks scrolled `offset` down. `ring` is what the ring is on, none while
 * it hides
 */
pub fn networks(
    radio: Radio,
    networks: &Networks,
    join: &Join,
    offset: f32,
    ring: Option<&At>,
) -> Column {
    let list: Box<dyn Widget> = if radio == Radio::Missing {
        Box::new(list::ROOMY.state(
            Icon::Wifi,
            "Wi-Fi unavailable",
            "Check the adapter and NetworkManager",
        ))
    } else if radio == Radio::Off {
        Box::new(list::ROOMY.state(Icon::Wifi, "Wi-Fi is off", "Turn it on to see networks"))
    } else if networks.list.is_empty() {
        Box::new(list::ROOMY.state(Icon::Wifi, "Looking for networks", ""))
    } else {
        Box::new(list::ROOMY.list(networks.list.len(), offset, |index| {
            let network = &networks.list[index];
            let ringed = matches!(ring, Some(At::Network(ssid)) if *ssid == network.ssid);

            Box::new(row(network, join, ringed))
        }))
    };

    Column::new(vec![
        Box::new(list::header("Wi-Fi", Some(radio), ring)) as Box<dyn Widget>,
        list,
    ])
    .width(WIDTH)
    .gap(GAP)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Disconnect,
    Password,
    Connect,
}

// The label, pointer and Enter must agree even when a saved password has failed.
pub(super) fn action(network: &wifi::Network, join: &Join) -> Option<Action> {
    if network.link == Link::Joined {
        Some(Action::Disconnect)
    } else if network.link == Link::Joining
        || join.joining(&network.ssid)
        || network.security == Security::Unsupported
    {
        None
    } else if network.security.password()
        && (network.profile.is_none() || join.failed(&network.ssid) == Some(Failure::WrongPassword))
    {
        Some(Action::Password)
    } else {
        Some(Action::Connect)
    }
}

// what a network's row says under its name, and whether that is an error
fn status(network: &wifi::Network, join: &Join) -> Option<(&'static str, bool)> {
    let failed = join.failed(&network.ssid);

    /*
     * a join that came up but whose profile could not be saved is joined, and that is the one thing
     * its row must say: read as plainly connected, it is forgotten at reboot
     */
    if network.link == Link::Joined {
        return Some(match failed {
            Some(Failure::NotSaved(_)) => ("Connected, not saved", true),
            _ => ("Connected", false),
        });
    }

    if network.link == Link::Joining || join.joining(&network.ssid) {
        return Some(("Connecting\u{2026}", false));
    }

    match failed {
        Some(Failure::WrongPassword) => return Some(("Wrong password", true)),
        Some(Failure::Other) => return Some(("Couldn\u{2019}t connect", true)),
        // it came up, so it is connected before the list of networks says so
        Some(Failure::NotSaved(_)) => return Some(("Connected, not saved", true)),
        None => {}
    }

    let detail = match network.security {
        Security::Unsupported => "Not supported",
        _ if network.profile.is_some() => "Saved",
        Security::Open => "Open network",
        Security::Owe => "Enhanced Open",
        Security::Psk => "Password required",
        Security::Sae => "WPA3 · Password required",
    };
    Some((detail, false))
}

/*
 * its signal, name and status, a lock while it needs a password; the joined one has a Disconnect
 * pill, which the ring goes on instead and which alone leaves it. Pressing another joins it
 */
fn row(network: &wifi::Network, join: &Join, ring: bool) -> Rectangle {
    let joined = network.link == Link::Joined;
    let at = At::Network(network.ssid.clone());

    let roles = theme::island();
    // circular tinted signal badge: accent-filled when joined, muted glass otherwise
    let (badge_fill, fan_ink, bar_ink) = if joined {
        (
            roles.primary,
            theme::faded(roles.on_primary, 0.3),
            roles.on_primary,
        )
    } else {
        (
            theme::faded(roles.surface_container_high, 0.85),
            theme::faded(roles.on_surface_variant, 0.35),
            roles.on_surface,
        )
    };
    let signal_glyph = Stack::new(children![
        Icon::Wifi.on(16.0, fan_ink),
        Icon::Signal(network.bars).on(16.0, bar_ink),
    ])
    .width(16.0)
    .height(16.0);
    let signal = Rectangle::new()
        .width(BADGE)
        .height(BADGE)
        .radius(BADGE / 2.0)
        .fill(badge_fill)
        .align_child(Center, Center)
        .child(signal_glyph);
    let signal = if joined {
        signal
    } else {
        signal.border(1.0, theme::faded(roles.outline, 0.4))
    };

    let mut trailing: Vec<Box<dyn Widget>> = Vec::new();

    if network.security.locked() {
        trailing.push(Box::new(
            Icon::Lock.on(16.0, theme::island().on_surface_variant),
        ));
    }

    if joined {
        trailing.push(Box::new(list::pill(
            "disconnect",
            list::label("Disconnect"),
            96.0,
            ring,
            Some(Act::Press(at.clone())),
        )));
    }

    let unsupported = !joined && network.security == Security::Unsupported;
    let press = match action(network, join) {
        Some(action @ (Action::Password | Action::Connect)) => {
            trailing.push(Box::new(list::label(if action == Action::Password {
                "Join…"
            } else {
                "Connect"
            })));
            Some(at)
        }
        _ => None,
    };

    let row = list::row(
        Box::new(signal),
        &network.ssid,
        status(network, join),
        trailing,
        ring && !joined,
        press,
    )
    .identity(&network.ssid);

    if joined {
        row.fill(roles.surface_container)
    } else if unsupported {
        row.opacity(DISABLED)
    } else {
        row
    }
}

/*
 * joining `ssid`: the password as dots after the caret's place, what went wrong or what it takes,
 * then Cancel and Join, which waits for one that fits
 */
pub fn password(ssid: &str, secret: &Secret, failure: Option<Failure>) -> Column {
    let title = Row::new(children![
        list::back(false),
        Text::new(format!("Join \u{201c}{ssid}\u{201d}"))
            .size(theme::text::TITLE)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide(),
    ])
    .width(WIDTH)
    .height(HEADER)
    .gap(8.0)
    .align(Center);

    let (note, error) = match failure {
        Some(Failure::WrongPassword) => ("Wrong password, try again", true),
        Some(Failure::Other) => ("Couldn\u{2019}t connect, try again", true),
        /*
         * the network took the password, so it is not asked again; the entry is only reachable
         * while the join still reads as one that needs a password
         */
        Some(Failure::NotSaved(_)) => ("Connected, not saved", true),
        None => ("Use 8 to 63 characters or 64 hex digits", false),
    };

    let note = Text::new(note)
        .size(theme::text::LABEL_SMALL)
        .color(if error {
            theme::signals().critical
        } else {
            theme::island().on_surface_variant
        })
        .weight(theme::text::MEDIUM);

    let buttons = Row::new(children![
        list::pill(
            "cancel",
            list::label("Cancel"),
            84.0,
            false,
            Some(Act::Press(At::Back))
        ),
        list::pill(
            "join",
            list::label("Join"),
            84.0,
            false,
            wifi::fits(secret).then_some(Act::Join)
        ),
    ])
    .width(WIDTH)
    .gap(8.0)
    .justify(End);

    Column::new(children![
        title,
        password::field(secret, WIDTH, "Password"),
        note,
        buttons
    ])
    .width(WIDTH)
    .gap(GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_network_retries_with_password_but_never_during_a_join() {
        let mut network = wifi::Network {
            ssid: "office".into(),
            bars: 2,
            security: Security::Psk,
            link: Link::None,
            profile: Some("saved".into()),
            access_point: String::new(),
        };
        assert_eq!(action(&network, &Join::Idle), Some(Action::Connect));
        let failed = Join::Failed(network.ssid.clone(), Failure::WrongPassword);
        assert_eq!(action(&network, &failed), Some(Action::Password));
        assert_eq!(action(&network, &Join::Joining(network.ssid.clone())), None);
        network.link = Link::Joining;
        assert_eq!(action(&network, &failed), None);
        network.link = Link::None;
        network.security = Security::Unsupported;
        assert_eq!(action(&network, &Join::Idle), None);
        network.link = Link::Joined;
        assert_eq!(action(&network, &Join::Idle), Some(Action::Disconnect));
    }
}
