//! Applying what a recipe asks for, and taking it back.
//!
//! The doctor says what is wrong; this module changes the machine. It works in
//! three layers:
//!
//! - a [`Plan`] lists the [`Action`]s that would satisfy the unmet
//!   requirements of the headsets plugged in, and what is left for the user;
//! - each action expands into [`Effect`]s: write a file, set an attribute,
//!   run a command;
//! - performing an effect yields the effect that undoes it, and those go into
//!   a journal so [`revert`] can put the machine back.

mod action;
mod effect;
mod journal;
mod plan;
mod privileged;
mod udev;

pub use action::{Action, GRANTABLE};
pub use effect::Effect;
pub use journal::{Applied, JOURNAL, Outcome, apply, journal, revert};
pub use plan::{ManualStep, Plan, Step, plan, plan_with};
pub use privileged::{
    EscalationError, Prompt, Request, SUBCOMMAND, command_line, is_administrator, perform, reply, serve,
};
pub use udev::UdevDevice;
