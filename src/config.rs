// bups - the print server for USB-based label printers
// Copyright (C) 2026 Fabian Schmieder
// SPDX-License-Identifier: GPL-3.0-or-later

//! Configuration constants (single source of truth).

// --- USB ---

pub const BROTHER_VENDOR_ID: u16 = 0x04f9;
/// The printer-class interface. Every model in the table exposes it as 0;
/// an untested model that does not is the likely cause of an open failure.
pub const USB_INTERFACE: u8 = 0;
pub const USB_TIMEOUT_MS: u64 = 2000;
/// How long a single data chunk may take to complete. A printer prints while
/// it receives, and NAKs every chunk once its buffer is full until it has
/// drained one: a long label keeps a chunk waiting for seconds at a time.
/// Waiting longer cannot corrupt a job, giving up can: the chunk is part of
/// the raster, there is no way to skip it. Much longer than
/// [`USB_TIMEOUT_MS`], which guards the short commands of the status path.
pub const USB_DATA_TIMEOUT_MS: u64 = 15_000;
/// How long a printer may take to answer after a job was cut off mid-stream
/// before it is declared wedged and re-initialised. One that received a
/// whole job before the client aborted keeps printing it — a QL-570 prints
/// about 110 mm/s and answers once it is done — while one that received
/// half a raster answers nothing forever, see [`crate::server::tcp`].
pub const RECOVER_AFTER_ABORT_S: u64 = 90;
pub const USB_EP_OUT: u8 = 0x02;
pub const USB_EP_IN: u8 = 0x81;
pub const USB_READ_SIZE: usize = 32;
pub const USB_READ_BUFFER: usize = 64;
pub const USB_READ_RETRIES: u32 = 10;
pub const USB_READ_TIMEOUT_MS: u64 = 500;
pub const USB_STATUS_DELAY_MS: u64 = 50;
pub const USB_WRITE_CHUNK: usize = 4096;

// --- Device init commands ---

pub const INVALIDATE_CMD: [u8; 200] = [0x00; 200];
pub const INIT_CMD: [u8; 2] = [0x1b, 0x40]; // ESC @
pub const STATUS_REQUEST: [u8; 3] = [0x1b, 0x69, 0x53]; // ESC i S

// --- Status response format (32-byte) ---
//
// Offsets from the manufacturer references, which agree on every field below:
//   PT: Raster Command Reference PT-E550W/P750W/P710BT, rev. 1.02, section 4
//   QL: Raster Command Reference QL-710W/720NW, rev. 1.0, section 4
// The *meanings* of media type and the error bits differ between the two;
// those tables live in `crate::status` because they are series-specific.

/// Bytes 0 and 1: print head mark 80h, size 20h.
pub const STATUS_MAGIC: [u8; 2] = [0x80, 0x20];

pub const STATUS_OFF_ERROR1: usize = 8;
pub const STATUS_OFF_ERROR2: usize = 9;
pub const STATUS_OFF_MEDIA_WIDTH: usize = 10;
pub const STATUS_OFF_MEDIA_TYPE: usize = 11;
/// On QL die-cut labels this carries the die-cut length, which is what
/// identifies the label. Fixed at 00h for continuous tape and on PT.
pub const STATUS_OFF_MEDIA_LENGTH: usize = 17;
pub const STATUS_OFF_STATUS_TYPE: usize = 18;
/// Byte 19 is the phase *type*. Bytes 20 and 21 are the phase *number*,
/// big-endian; reading byte 20 as the phase yields the number's high byte,
/// which is 00h in every documented case.
pub const STATUS_OFF_PHASE_TYPE: usize = 19;
pub const STATUS_OFF_PHASE_NUMBER_HI: usize = 20;
pub const STATUS_OFF_PHASE_NUMBER_LO: usize = 21;
/// PT only. Bytes 24 to 31 are reserved and fixed at 00h on QL.
pub const STATUS_OFF_TAPE_COLOR: usize = 24;
/// PT only, see [`STATUS_OFF_TAPE_COLOR`].
pub const STATUS_OFF_TEXT_COLOR: usize = 25;

// --- Network ---

pub const TCP_PORT: u16 = 9100;
pub const SNMP_PORT: u16 = 161;
pub const TCP_BUFFER_SIZE: usize = 8192;
pub const SNMP_BUFFER_SIZE: usize = 1024;
/// One short look at the IN endpoint after a write, to forward status the
/// printer volunteered. Deliberately not the retry loop of `read_raw`: during
/// a raster transfer the printer sends nothing, so ten attempts at 500 ms each
/// would cost five seconds per 8 KiB chunk.
pub const STATUS_POLL_TIMEOUT_MS: u64 = 20;
/// A connection that sends nothing for this long is dropped. Without it a peer
/// can hold the printer open indefinitely, and the printer is held for the
/// lifetime of a connection so that no status request is injected mid-job.
pub const TCP_IDLE_TIMEOUT_S: u64 = 120;
/// Connections served at once. Each holds a [`TCP_BUFFER_SIZE`] buffer, and only
/// one can hold the printer anyway.
pub const TCP_MAX_CONNECTIONS: usize = 16;

// --- Reconnect ---

pub const DEFAULT_RECONNECT_INTERVAL: u64 = 30;
pub const DEFAULT_MAX_RECONNECT_ATTEMPTS: u32 = 0; // 0 = infinite

// --- mDNS ---

pub const MDNS_SERVICE_TYPE: &str = "_pdl-datastream._tcp.local.";
pub const BROTHER_PDL: &str = "application/vnd.brother-hbp";

/// How long to wait for the daemon to confirm that it has sent its goodbyes
/// and stopped. A guard against a wedged daemon thread rather than an
/// expected path: retiring an advertisement is local work and answers in
/// milliseconds. The re-advertisement loop must not stall on it.
pub const MDNS_RETIRE_TIMEOUT_MS: u64 = 2000;

// --- SNMP ---

/// Brother status OID: `1.3.6.1.4.1.2435.3.3.9.1.6.1.0`
pub const BROTHER_STATUS_OID: &[u32] = &[1, 3, 6, 1, 4, 1, 2435, 3, 3, 9, 1, 6, 1, 0];
