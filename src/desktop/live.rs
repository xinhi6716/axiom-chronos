//! Entry points and activity readers used by the desktop.

pub use super::ux::real::wiring::live::{connect, connect_service, smoke_read};

pub(in crate::desktop) mod activity;
pub(in crate::desktop) mod council;
pub(in crate::desktop) mod events;

#[cfg(test)]
pub(crate) use super::ux::real::wiring::live::test_service_background;

#[cfg(test)]
mod split_accept;
