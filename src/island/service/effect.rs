use super::*;

// an IPC command's change, from IslandService::resolve
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Open(String, Surface),
    Collapse(String),
    // `peek down` (`true`) or `peek up` on this output
    Peek(String, bool),
    Post(Activity),
    Withdraw(Id),
    Dnd(bool),
}
