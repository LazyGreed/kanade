//! Keyboard operation of the Settings window. The view registers each control it builds as a stop,
//! in the order it builds them, which is the Tab order: the side first, then the header, the page,
//! the footer. The ring is the one stop the keyboard is on; it survives a redraw by its id, and
//! shows as a 3:1 border on the control (`ThemeRoles::ring`). A key reaches here only when no text
//! input took it, and Up and Down pass through a focused input.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use kanade_runtime::service::Service;
use kanade_runtime::{Key, TextInput, request_frame};

// a control the keyboard can reach, and what it does there
pub struct Stop {
    id: String,

    // Enter and Space
    press: Option<Rc<dyn Fn()>>,

    // a text input taking the keyboard as the ring arrives
    input: Option<&'static str>,

    // the arrow keys and, in a text input, Up and Down: one step back (-1) or on (1)
    step: Option<Rc<dyn Fn(i32)>>,
}

impl Stop {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            press: None,
            input: None,
            step: None,
        }
    }

    pub fn press(mut self, press: impl Fn() + 'static) -> Self {
        self.press = Some(Rc::new(press));

        self
    }

    pub fn input(mut self, id: &'static str) -> Self {
        self.input = Some(id);

        self
    }

    pub fn step(mut self, step: impl Fn(i32) + 'static) -> Self {
        self.step = Some(Rc::new(step));

        self
    }
}

thread_local! {
    // the stops of the last build
    static STOPS: RefCell<Vec<Stop>> = const { RefCell::new(Vec::new()) };

    static AT: RefCell<Option<String>> = const { RefCell::new(None) };

    // counts arrivals, so a scroll area brings the ring into view once for each
    static ARRIVALS: Cell<u64> = const { Cell::new(1) };
}

// a new build of the view starts over
pub fn begin() {
    STOPS.with_borrow_mut(Vec::clear);
}

// adds a stop; the token of the ring's arrival if the ring is on it
pub fn register(stop: Stop) -> Option<u64> {
    let here = AT.with_borrow(|at| at.as_deref() == Some(stop.id.as_str()));

    if let Some(input) = stop.input.filter(|_| here) {
        TextInput::focus(input);
    }

    STOPS.with_borrow_mut(|stops| stops.push(stop));

    here.then(|| ARRIVALS.get())
}

// the window opens with the ring off
pub fn reset() {
    AT.set(None);
}

// programmatically moves the ring focus to a stop by its id, focusing its text input if it has one
pub fn focus_stop(id: &str) {
    let input = STOPS.with_borrow(|stops| {
        stops
            .iter()
            .find(|stop| stop.id == id)
            .and_then(|stop| stop.input)
    });

    match input {
        Some(input) => TextInput::focus(input),
        None if id == "search" => TextInput::focus(super::SEARCH),
        None => TextInput::blur(),
    }

    AT.set(Some(id.to_string()));
    ARRIVALS.set(ARRIVALS.get() + 1);
    request_frame();
}

// focuses the search field and places the ring on it
pub fn focus_search() {
    super::close_font_picker();
    TextInput::focus(super::SEARCH);
    focus_stop("search");
}

pub fn is_at(id: &str) -> bool {
    AT.with_borrow(|at| at.as_deref() == Some(id))
}

pub fn set_at(id: &str) {
    AT.set(Some(id.to_string()));
    ARRIVALS.set(ARRIVALS.get() + 1);
}

pub(super) fn search_arrival() -> Option<u64> {
    is_at("search").then(|| ARRIVALS.get())
}

pub(super) fn editing() -> bool {
    STOPS.with_borrow(|stops| {
        stops.iter().any(|stop| {
            stop.input
                .is_some_and(|id| TextInput::is_focused(id) || is_at(&stop.id))
        })
    })
}

#[cfg(test)]
pub fn at() -> Option<String> {
    AT.with_borrow(Clone::clone)
}

#[cfg(test)]
pub fn has_stop(id: &str) -> bool {
    STOPS.with_borrow(|stops| stops.iter().any(|stop| stop.id == id))
}

#[cfg(test)]
pub fn stop_ids() -> Vec<String> {
    STOPS.with_borrow(|stops| stops.iter().map(|stop| stop.id.clone()).collect())
}

fn result_stop(id: &str) -> bool {
    id.starts_with("open ") || id.starts_with("empty destination ")
}

pub fn first_result() {
    move_result(1);
}

// Only headings take arrow navigation. Inline controls retain their own editing keys.
fn move_result(direction: i32) {
    let next = STOPS.with_borrow(|stops| {
        (|| {
            let mut results = stops.iter().filter(|stop| result_stop(&stop.id));
            if is_at("search") {
                return if direction > 0 {
                    results.next()
                } else {
                    results.next_back()
                };
            }
            if direction > 0 {
                results.find(|stop| is_at(&stop.id))?;
                results.next()
            } else {
                results.rfind(|stop| is_at(&stop.id))?;
                results.next_back()
            }
        })()
        .map(|stop| stop.id.clone())
    });
    if let Some(id) = next {
        focus_stop(&id);
    } else {
        focus_search();
    }
}

pub fn key(key: Key) {
    let on_result = AT.with_borrow(|at| at.as_deref().is_some_and(result_stop));
    if on_result || is_at("search") {
        match key {
            Key::Down => return first_result(),
            Key::Up => return move_result(-1),
            Key::Enter if !on_result => return first_result(),
            Key::Escape if on_result => return focus_search(),
            _ => {}
        }
    }
    match key {
        Key::Tab => travel(1),
        Key::BackTab => travel(-1),
        Key::Enter | Key::Space => run(|stop| stop.press.clone().map(|press| move || press())),
        Key::Left | Key::Up => run(|stop| stop.step.clone().map(|step| move || step(-1))),
        Key::Right | Key::Down => run(|stop| stop.step.clone().map(|step| move || step(1))),
        Key::Escape => escape(),
        Key::Shortcut('f') | Key::Character('/') => focus_search(),
        _ => {}
    }
}

pub(super) fn previous() {
    travel(-1);
}

// the ring to the next or previous stop, round the ends
fn travel(direction: i32) {
    let arrived = STOPS.with_borrow(|stops| {
        let count = stops.len() as i32;
        if count == 0 {
            return None;
        }

        let here = AT.with_borrow(|at| {
            let at = at.as_deref()?;

            stops.iter().position(|stop| stop.id == at)
        });
        let next = match here {
            Some(here) => (here as i32 + direction).rem_euclid(count),
            None if direction > 0 => 0,
            None => count - 1,
        };
        let stop = &stops[next as usize];

        Some((stop.id.clone(), stop.input))
    });
    let Some((id, input)) = arrived else {
        return;
    };

    match input {
        Some(input) => TextInput::focus(input),
        None => TextInput::blur(),
    }

    AT.set(Some(id));
    ARRIVALS.set(ARRIVALS.get() + 1);
    request_frame();
}

// in search, Escape clears the query or blurs the field; elsewhere it turns the ring off
fn escape() {
    if super::Settings::read().font_page.is_some() {
        super::cancel_font_picker();
        return;
    }
    let in_search = is_at("search");
    if in_search && !super::Settings::read().query.is_empty() {
        TextInput::set_text(super::SEARCH, "");
        super::search(String::new());
        TextInput::focus(super::SEARCH);
        request_frame();
        return;
    }
    leave();
}

// the ring off, and the keyboard back from a text input
fn leave() {
    if AT.take().is_some() {
        TextInput::blur();
        request_frame();
    }
}

// what the ring's stop does for a key, run after the stops are released
fn run<F: Fn() + 'static>(action: impl Fn(&Stop) -> Option<F>) {
    let action = STOPS.with_borrow(|stops| {
        let at = AT.with_borrow(Clone::clone)?;

        stops.iter().find(|stop| stop.id == at).and_then(action)
    });

    if let Some(action) = action {
        action();
        request_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Settings, search};

    #[test]
    fn focus_search_and_focus_stop_moves_ring() {
        begin();
        reset();
        assert_eq!(at(), None);

        focus_search();
        assert_eq!(at(), Some("search".to_string()));
        assert!(is_at("search"));

        focus_stop("switch appearance.tone");
        assert_eq!(at(), Some("switch appearance.tone".to_string()));
        assert!(is_at("switch appearance.tone"));
    }

    #[test]
    fn result_navigation_skips_inline_controls_and_returns_to_search() {
        begin();
        focus_search();
        for id in [
            "search",
            "pages",
            "open appearance Tone",
            "switch x",
            "open modules ",
        ] {
            register(Stop::new(id));
        }
        key(Key::Enter);
        assert!(is_at("open appearance Tone"));
        key(Key::Down);
        assert!(is_at("open modules "));
        key(Key::Up);
        assert!(is_at("open appearance Tone"));
        key(Key::Escape);
        assert!(is_at("search"));
        key(Key::Up);
        assert!(is_at("open modules "));
        key(Key::Down);
        assert!(is_at("search"));
        reset();
    }

    #[test]
    fn search_edits_request_a_fresh_reveal_and_protect_text_input() {
        begin();
        reset();
        register(Stop::new("search").input(super::super::SEARCH));
        set_at("search");
        let first = search_arrival().unwrap();
        assert!(editing());
        set_at("search");
        assert_ne!(search_arrival(), Some(first));
        focus_stop("pages");
        assert!(!editing());
        assert_eq!(search_arrival(), None);
        reset();
    }

    #[test]
    fn keyboard_shortcut_focuses_search() {
        begin();
        reset();
        assert_eq!(at(), None);

        key(Key::Shortcut('f'));
        assert_eq!(at(), Some("search".to_string()));

        reset();
        assert_eq!(at(), None);

        key(Key::Character('/'));
        assert_eq!(at(), Some("search".to_string()));
    }

    #[test]
    fn escape_clears_query_or_leaves_ring() {
        begin();
        reset();

        focus_search();
        search("test query".to_string());
        assert_eq!(Settings::read().query, "test query");
        assert_eq!(at(), Some("search".to_string()));

        escape();
        assert_eq!(Settings::read().query, "");
        assert_eq!(at(), Some("search".to_string()));

        escape();
        assert_eq!(at(), None);

        focus_stop("test_stop");
        assert_eq!(at(), Some("test_stop".to_string()));
        escape();
        assert_eq!(at(), None);
    }
}
