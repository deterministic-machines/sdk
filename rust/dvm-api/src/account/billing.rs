//! Buying credit and Pro: a monthly subscription, with Stripe, whose every
//! paid invoice adds what it was for, before discounts and tax, to the
//! user's credit, and makes them Pro for the month it covers.

use serde::{Deserialize, Serialize};

use crate::Plan;

/// `GET /api/billing`: whether this controller takes payment, the user's
/// subscription as Stripe has it now (none if they never subscribed, or it
/// ended), and Pro, the plan a paid month of it puts them on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Billing {
    pub enabled: bool,
    pub subscription: Option<Subscription>,
    pub pro: Plan,
}

/// A user's subscription: its state, and whether it ends at the end of the
/// period paid for, rather than renewing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Subscription {
    pub status: SubscriptionStatus,
    pub ends_at_period_end: bool,
}

/// A subscription's state, as Stripe names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionStatus {
    Incomplete,
    IncompleteExpired,
    Trialing,
    Active,
    PastDue,
    Canceled,
    Unpaid,
    Paused,
}

/// `POST /api/billing/checkout` and `POST /api/billing/portal`: Stripe's
/// page to send the user to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BillingRedirect {
    pub url: String,
}
