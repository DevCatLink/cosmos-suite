//! When an automatic check may run (SUITE.md power + metered rules).

use std::time::Duration;

pub const INTERVAL: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    /// the user tapped "Check now".
    pub forced: bool,
    /// "Update automatically" is on.
    pub auto: bool,
    /// The server folder is set (nothing to ask otherwise).
    pub configured: bool,
    /// %LOCALAPPDATA%\GalaxyStudio\gaming.flag exists.
    pub gaming: bool,
    pub on_ac: bool,
    pub metered: bool,
    /// Time since the last check attempt; None = never checked.
    pub since_last: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decision { Check, Skip(&'static str) }

pub fn decide(i: &Inputs) -> Decision {
    if !i.configured { return Decision::Skip("the server isn't set up yet"); }
    if i.forced { return Decision::Check; }
    if !i.auto { return Decision::Skip("automatic updates are off"); }
    if i.gaming { return Decision::Skip("a game is running"); }
    if i.since_last.is_some_and(|d| d < INTERVAL) { return Decision::Skip("already checked today"); }
    if !i.on_ac { return Decision::Skip("waiting for the charger"); }
    if i.metered { return Decision::Skip("on a metered connection (phone data)"); }
    Decision::Check
}
