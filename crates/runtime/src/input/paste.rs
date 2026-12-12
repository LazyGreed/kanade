use std::cell::{Cell, RefCell};

// runs with the clipboard's text, if there is any, once the event loop has read it
pub type Paste = Box<dyn FnOnce(String)>;

thread_local! {
    // set by a key handler, which cannot reach the compositor; the event loop takes it right after
    static REQUEST: RefCell<Option<Paste>> = const { RefCell::new(None) };

    // a copy or cut's text, which the event loop puts on the selection
    static COPY: RefCell<Option<String>> = const { RefCell::new(None) };

    // the serial of the last key event, which setting the selection needs
    static SERIAL: Cell<Option<u32>> = const { Cell::new(None) };
}

pub fn request(done: Paste) {
    REQUEST.set(Some(done));
}

pub fn take() -> Option<Paste> {
    REQUEST.take()
}

pub fn copy(text: String) {
    COPY.set(Some(text));
}

pub fn take_copy() -> Option<String> {
    COPY.take()
}

pub fn hold_serial(serial: u32) {
    SERIAL.set(Some(serial));
}

pub fn serial() -> Option<u32> {
    SERIAL.get()
}
