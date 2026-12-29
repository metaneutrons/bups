// bups - the print server for USB-based label printers
// Copyright (C) 2026 Fabian Schmieder
// SPDX-License-Identifier: GPL-3.0-or-later

//! USB subsystem — device definitions and printer communication.

pub mod device;
pub mod printer;
#[cfg(test)]
pub mod sim;

pub use device::Device;
pub use printer::{Printer, list_printers};
