//! Install TUI. Three stages: scan, plan, the script. It does not install packages or the unit
//! itself. `scripts/install` does, after this binary execs it with `--yes`.

#![forbid(unsafe_code)]

mod app;
mod args;
mod choices;
mod scan;
mod script;
mod terminal;
mod ui;
pub mod umbriel;

fn main() {
    std::process::exit(app::run());
}
