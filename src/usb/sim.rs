// bups - the print server for USB-based label printers
// Copyright (C) 2026 Fabian Schmieder
// SPDX-License-Identifier: GPL-3.0-or-later

//! A printer without hardware, for tests.
//!
//! It keeps nusb's queue semantics: a timeout leaves the transfer pending, and
//! completions come back in order. Time is not spent, only compared: a printer
//! that is busy for ten seconds accepts a transfer if the caller would have
//! waited that long.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use nusb::transfer::{Buffer, Completion, TransferError};

use crate::config::{STATUS_MAGIC, STATUS_REQUEST, USB_READ_SIZE};
use crate::usb::printer::Pipe;

/// Last byte of a frame the printer sent unasked.
pub const VOLUNTEERED: u8 = 1;
/// Last byte of a frame that answers a request.
pub const ANSWER: u8 = 2;

#[derive(Default)]
pub struct State {
    /// How long the printer keeps every transfer waiting.
    pub busy: Duration,
    /// Send a status frame after each piece of data.
    pub volunteers: bool,
    pub unplugged: bool,
    pub received: Vec<u8>,
    frames: VecDeque<u8>,
}

#[derive(Clone, Default)]
pub struct Sim(Arc<Mutex<State>>);

impl Sim {
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn pipe_out(&self) -> SimOut {
        SimOut(self.clone(), VecDeque::new())
    }

    pub fn pipe_in(&self) -> SimIn {
        SimIn(self.clone(), VecDeque::new())
    }
}

pub struct SimOut(Sim, VecDeque<Buffer>);
pub struct SimIn(Sim, VecDeque<Buffer>);

fn complete(buffer: Buffer, actual_len: usize, unplugged: bool) -> Completion {
    Completion {
        buffer,
        actual_len,
        status: if unplugged {
            Err(TransferError::Disconnected)
        } else {
            Ok(())
        },
    }
}

impl Pipe for SimOut {
    fn submit(&mut self, buffer: Buffer) {
        self.1.push_back(buffer);
    }

    fn wait_next_complete(&mut self, timeout: Duration) -> Option<Completion> {
        let mut state = self.0.state();
        if !state.unplugged && timeout < state.busy {
            return None;
        }
        let buffer = self.1.pop_front()?;
        let unplugged = state.unplugged;
        if !unplugged {
            state.received.extend_from_slice(&buffer);
            if buffer.ends_with(&STATUS_REQUEST) {
                state.frames.push_back(ANSWER);
            } else if state.volunteers {
                state.frames.push_back(VOLUNTEERED);
            }
        }
        drop(state);
        let len = buffer.len();
        Some(complete(buffer, len, unplugged))
    }
}

impl Pipe for SimIn {
    fn submit(&mut self, buffer: Buffer) {
        self.1.push_back(buffer);
    }

    fn wait_next_complete(&mut self, _timeout: Duration) -> Option<Completion> {
        let mut state = self.0.state();
        if state.unplugged {
            return Some(complete(self.1.pop_front()?, 0, true));
        }
        let kind = state.frames.pop_front()?;
        drop(state);
        self.1.pop_front()?;
        let mut frame = vec![0u8; USB_READ_SIZE];
        frame[..2].copy_from_slice(&STATUS_MAGIC);
        frame[USB_READ_SIZE - 1] = kind;
        Some(complete(frame.into(), USB_READ_SIZE, false))
    }
}
