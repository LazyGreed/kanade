use std::cell::RefCell;
use std::io::Write;

use smithay_client_toolkit::data_device_manager::WritePipe;
use smithay_client_toolkit::data_device_manager::data_source::{
    CopyPasteSource, DataSourceHandler,
};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers as SctkModifiers, RawModifiers,
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{
        wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_keyboard::WlKeyboard,
        wl_surface::WlSurface,
    },
};

use crate::input::{KeyboardState, focus, paste, released};
use crate::service::Service;
use crate::{Key, Modifiers};

use super::WaylandState;

// the text the runtime offers a selection as, which is what it pastes too; the plain type is
// there for the programs that ask for it alone
const TEXT: &str = "text/plain;charset=utf-8";
const PLAIN: &str = "text/plain";

thread_local! {
    // the selection's source and text, kept while the compositor serves it
    static SELECTION: RefCell<Option<(CopyPasteSource, String)>> = const { RefCell::new(None) };
}

impl KeyboardHandler for WaylandState {
    // keys only say which keyboard they came from, so the focused window is kept here
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.keyboard_focus = Some(surface.clone());
        if let Some(window) = self.window(surface) {
            window.keyboard_ready.enter();
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
    ) {
        self.keyboard_focus = None;
        if let Some(window) = self.window(surface) {
            window.keyboard_ready.leave();
        }
        self.modifiers = Modifiers::default();
        KeyboardState::clear_caps_lock();

        // keys stop arriving, so no text input can stay focused, and no key is held
        focus::clear();
        released::send();

        /*
         * a window that only stands while it is focused, like a detached Launcher, hears it here
         * and closes; taken out of the window first, since the handler may redraw or open another
         */
        let lost = self
            .window(surface)
            .and_then(|window| window.on_lost.clone());

        if let Some(lost) = lost {
            lost();
        }

        self.request_frame_on(surface);
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        // setting the selection needs the serial of the key that asked for it
        paste::hold_serial(serial);
        self.record_keyboard_input(serial);

        self.deliver(to_key(&event, self.modifiers), self.modifiers);
    }

    // the repeat timer in the event loop does this; a compositor that sends the state itself is not heard twice
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
        released::send();
    }

    // the state keys are read with, kept here since a key event does not carry it
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: SctkModifiers,
        _: RawModifiers,
        _: u32,
    ) {
        if KeyboardState::read().caps_lock != modifiers.caps_lock {
            KeyboardState::write().caps_lock = modifiers.caps_lock;
        }
        self.modifiers = Modifiers {
            shift: modifiers.shift,
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            logo: modifiers.logo,
        };
    }
}

impl WaylandState {
    // a held key, again: only the keys that edit and move repeat, as on macOS, where a held letter
    // offers accents instead
    pub(super) fn repeat(&mut self, event: &KeyEvent) {
        let key = to_key(event, self.modifiers);

        if repeats(key) {
            self.deliver(key, self.modifiers);
        }
    }

    // to the focused text input, else the focused window's on_key
    fn deliver(&mut self, key: Key, modifiers: Modifiers) {
        let Some(surface) = self.keyboard_focus.clone() else {
            return;
        };

        self.deliver_to(&surface, key, modifiers, true);
    }

    // a key for a window; `to_input` is whether the focused text input is to have it first
    pub(super) fn deliver_to(
        &mut self,
        surface: &WlSurface,
        key: Key,
        modifiers: Modifiers,
        to_input: bool,
    ) {
        // a focused text input takes the key before the window's on_key sees it
        if to_input && focus::send(key, modifiers) {
            if let Some(done) = paste::take() {
                self.paste(done, surface);
            }

            self.copy_selection();

            self.request_frame_on(surface);

            return;
        }

        /*
         * a ctrl key is named as the shortcut it is, so the window does not take its letter for
         * typing; ctrl+a keeps the name it has always had
         */
        let key = match key {
            Key::Character('a') if modifiers.ctrl => Key::SelectAll,
            Key::Character(letter) if modifiers.ctrl => Key::Shortcut(letter),
            key => key,
        };

        let Some(window) = self.window(surface) else {
            return;
        };

        let Some(on_key) = &window.on_key else {
            return;
        };

        on_key(key);

        /*
         * a window's handler cannot reach the compositor either, so a paste it asked for (a Surface
         * with a field of its own, like the Launcher's) is read here too, on the event loop. Only a
         * ctrl key asks, and a text input is never given one, so no request is left over from the
         * branch above
         */
        if let Some(done) = paste::take() {
            self.paste(done, surface);
        }

        self.copy_selection();
        self.process_activation_requests();

        // a service the handler changed wakes its own readers, this window redraws for the rest
        self.request_frame_on(surface);
    }

    // a copy or cut the key handler asked for goes on the selection, with the key's serial
    fn copy_selection(&mut self) {
        let Some(text) = paste::take_copy() else {
            return;
        };

        let (Some(manager), Some(device)) = (&self.data_device_manager, &self.data_device) else {
            return;
        };

        let Some(serial) = paste::serial() else {
            return;
        };

        let source = manager.create_copy_paste_source(&self.qh, [TEXT, PLAIN]);

        source.set_selection(device, serial);

        // the selection is served from the source, so it is kept until another replaces it
        SELECTION.with_borrow_mut(|selection| *selection = Some((source, text)));
    }
}

fn repeats(key: Key) -> bool {
    matches!(
        key,
        Key::Backspace | Key::Delete | Key::Up | Key::Down | Key::Left | Key::Right
    )
}

fn to_key(event: &KeyEvent, modifiers: Modifiers) -> Key {
    match event.keysym {
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Escape => Key::Escape,
        Keysym::Tab => Key::Tab,
        Keysym::ISO_Left_Tab => Key::BackTab,
        Keysym::BackSpace => Key::Backspace,
        Keysym::space => Key::Space,
        Keysym::Up => Key::Up,
        Keysym::Down => Key::Down,
        Keysym::Left => Key::Left,
        Keysym::Right => Key::Right,
        Keysym::Home => Key::Home,
        Keysym::End => Key::End,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Page_Up => Key::PageUp,
        Keysym::Page_Down => Key::PageDown,
        _ if modifiers.ctrl => shortcut(event),
        _ => character(event),
    }
}

// with ctrl held a key types a control character, so the key's own letter names it, lower case
fn shortcut(event: &KeyEvent) -> Key {
    let Some(letter) = event
        .keysym
        .key_char()
        .filter(|letter| !letter.is_control())
    else {
        return Key::Other;
    };

    let mut lower = letter.to_lowercase();

    let Some(letter) = (match (lower.next(), lower.next()) {
        (Some(letter), None) => Some(letter),
        _ => None,
    }) else {
        return Key::Other;
    };

    // a layout of another script types no Latin letter, so the key's place names the shortcut
    let letter = match letter.is_ascii() {
        true => letter,
        false => latin(event.raw_code).unwrap_or(letter),
    };

    match letter {
        'a' => Key::SelectAll,
        letter => Key::Character(letter),
    }
}

// the letter at a key's place on a US keyboard, for a layout that types another script there;
// a wayland key is the kernel's evdev code, which the protocol has clients add 8 to for xkb
fn latin(raw_code: u32) -> Option<char> {
    let letter = match raw_code {
        2 => '1',
        3 => '2',
        4 => '3',
        5 => '4',
        6 => '5',
        7 => '6',
        8 => '7',
        9 => '8',
        10 => '9',
        11 => '0',
        16 => 'q',
        17 => 'w',
        18 => 'e',
        19 => 'r',
        20 => 't',
        21 => 'y',
        22 => 'u',
        23 => 'i',
        24 => 'o',
        25 => 'p',
        30 => 'a',
        31 => 's',
        32 => 'd',
        33 => 'f',
        34 => 'g',
        35 => 'h',
        36 => 'j',
        37 => 'k',
        38 => 'l',
        44 => 'z',
        45 => 'x',
        46 => 'c',
        47 => 'v',
        48 => 'b',
        49 => 'n',
        50 => 'm',
        _ => return None,
    };

    Some(letter)
}

// the text a key types already has shift and the keyboard layout applied
fn character(event: &KeyEvent) -> Key {
    let Some(text) = &event.utf8 else {
        return Key::Other;
    };

    let mut letters = text.chars();

    // a key that types more than one character has no single letter to give
    let (Some(letter), None) = (letters.next(), letters.next()) else {
        return Key::Other;
    };

    // a key can still type an invisible control character
    if letter.is_control() {
        return Key::Other;
    }

    Key::Character(letter)
}

// the runtime serves the selection it set as a data source, with the text kept for it
impl DataSourceHandler for WaylandState {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        mut pipe: WritePipe,
    ) {
        if mime == super::data_device::URI_LIST {
            self.send_file_drag(source, &mime, pipe);
            return;
        }
        let _ = SELECTION.with_borrow(|selection| {
            let Some((owner, text)) = selection else {
                return Ok(());
            };
            if owner.inner() != source || (mime != TEXT && mime != PLAIN) {
                return Ok(());
            };

            pipe.write_all(text.as_bytes())?;

            pipe.flush()
        });

        // the pipe closes on drop, which the reader takes as the end of the text
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.end_file_drag(source);
        SELECTION.with_borrow_mut(|selection| {
            if selection
                .as_ref()
                .is_some_and(|(owner, _)| owner.inner() == source)
            {
                *selection = None;
            }
        });
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.end_file_drag(source);
    }

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    // the codes the kernel gives the letters
    #[test]
    fn a_key_of_another_script_is_named_by_its_place() {
        assert_eq!(latin(30), Some('a'));
        assert_eq!(latin(46), Some('c'));
        assert_eq!(latin(45), Some('x'));
        assert_eq!(latin(47), Some('v'));

        // a key that is no letter has no name to give
        assert_eq!(latin(1), None);
        assert_eq!(latin(0), None);
    }
}
