// SPDX-License-Identifier: AGPL-3.0-only
//! Night light (ADR 0142): a headless user daemon that holds
//! `zwlr_gamma_control_v1` and warms the screen on a manual switch or a fixed
//! local-time schedule. The settings are the compositor's `night-light.*`
//! config keys; nothing here reads a location.

pub mod gamma;
pub mod ramp;
pub mod schedule;
pub mod source;
