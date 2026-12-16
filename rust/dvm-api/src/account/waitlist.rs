//! The waitlist: an account that signed in waits there until an operator
//! lets it in, and may leave us a line meanwhile.

use serde::{Deserialize, Serialize};

use crate::Timestamp;

/// A waiting account's place on the waitlist, in `GET /api/me`: since when,
/// the address we'll write to once it's in (its GitHub account's primary
/// verified one, as of its last sign-in; none without one), and what it left
/// us.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Waitlisted {
    pub since: Timestamp,
    pub email: Option<String>,
    #[serde(flatten)]
    pub details: WaitlistDetails,
}

/// What a waiting account leaves us: a line on what it wants dvm for, if it
/// likes. `PUT /api/waitlist` takes it, replacing what it left before.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct WaitlistDetails {
    pub purpose: Option<String>,
}

impl WaitlistDetails {
    /// The longest line, in characters.
    pub const PURPOSE_CHARACTERS: usize = 280;
}
