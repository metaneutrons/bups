// bups - the print server for USB-based label printers
// Copyright (C) 2026 Fabian Schmieder
// SPDX-License-Identifier: GPL-3.0-or-later

//! USB printer communication via nusb.
//!
//! Handles device detection, connection, and bidirectional data transfer.
//! All blocking USB I/O is dispatched via [`tokio::task::spawn_blocking`]
//! to avoid stalling the async runtime.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use nusb::transfer::{Buffer, Bulk, BulkOrInterrupt, Completion, EndpointDirection, In, Out};
use nusb::{Endpoint, MaybeFuture};
use tracing::{debug, trace, warn};

use crate::config::{
    BROTHER_VENDOR_ID, INIT_CMD, INVALIDATE_CMD, STATUS_MAGIC, STATUS_POLL_TIMEOUT_MS,
    STATUS_REQUEST, USB_DATA_TIMEOUT_MS, USB_EP_IN, USB_EP_OUT, USB_INTERFACE, USB_READ_BUFFER,
    USB_READ_RETRIES, USB_READ_SIZE, USB_READ_TIMEOUT_MS, USB_STATUS_DELAY_MS, USB_TIMEOUT_MS,
    USB_WRITE_CHUNK,
};
use crate::error::{Error, Result};
use crate::usb::Device;

/// List connected supported printers (blocking, call from sync context).
pub fn list_printers() -> Vec<(&'static str, String)> {
    let Ok(devices) = nusb::list_devices().wait() else {
        return Vec::new();
    };
    devices
        .filter(|d| d.vendor_id() == BROTHER_VENDOR_ID)
        .filter_map(|d| {
            let device = Device::from_pid(d.product_id())?;
            let serial = d.serial_number().unwrap_or("Unknown").to_string();
            Some((device.model_name(), serial))
        })
        .collect()
}

/// What the printer needs of a USB endpoint, so that tests can stand in for the
/// hardware.
pub trait Pipe: Send {
    fn submit(&mut self, buffer: Buffer);
    /// `None` on a timeout. The transfer stays pending then.
    fn wait_next_complete(&mut self, timeout: Duration) -> Option<Completion>;
}

impl<T: BulkOrInterrupt + Send, D: EndpointDirection + Send> Pipe for Endpoint<T, D> {
    fn submit(&mut self, buffer: Buffer) {
        Self::submit(self, buffer);
    }

    fn wait_next_complete(&mut self, timeout: Duration) -> Option<Completion> {
        Self::wait_next_complete(self, timeout)
    }
}

/// USB printer handle.
///
/// Endpoints are wrapped in `Arc<StdMutex<..>>` so they can be moved
/// into `spawn_blocking` closures.
pub struct Printer {
    device: Device,
    ep_out: Arc<StdMutex<dyn Pipe>>,
    ep_in: Arc<StdMutex<dyn Pipe>>,
    serial: String,
}

impl Printer {
    /// Detect and open a printer, optionally filtering by model or serial.
    pub fn open(model_filter: Option<&str>, serial_filter: Option<&str>) -> Result<Self> {
        let mut supported: Vec<_> = nusb::list_devices()
            .wait()
            .map_err(Error::Usb)?
            .filter(|d| d.vendor_id() == BROTHER_VENDOR_ID)
            .filter_map(|info| {
                let device = Device::from_pid(info.product_id())?;
                let serial = info.serial_number().unwrap_or("Unknown").to_string();
                Some((info, device, serial))
            })
            .collect();

        if supported.is_empty() {
            return Err(Error::NoPrinter);
        }

        if supported.len() > 1 {
            warn!(
                count = supported.len(),
                "multiple printers found, use --model or --serial to select"
            );
            for (_, dev, ser) in &supported {
                warn!(model = dev.model_name(), serial = %ser, "available");
            }
        }

        if let Some(model) = model_filter {
            supported.retain(|(_, d, _)| d.matches(model));
        }
        if let Some(serial) = serial_filter {
            supported.retain(|(_, _, s)| s == serial);
        }
        if supported.is_empty() {
            return Err(Error::NoPrinter);
        }

        let (info, device, serial) = supported.remove(0);
        debug!(model = device.model_name(), serial = %serial, "opening printer");

        let usb = info.open().wait().map_err(Error::Usb)?;
        // detach_and_claim_interface, not claim_interface: on Linux the usblp
        // kernel module binds Brother printers as soon as they appear, and
        // wherever CUPS is installed it is loaded. A plain claim then fails
        // with EBUSY and bups cannot start at all. On every other platform
        // nusb documents this call as identical to claim_interface.
        let iface = usb
            .detach_and_claim_interface(USB_INTERFACE)
            .wait()
            .map_err(Error::Usb)?;

        let ep_out = iface
            .endpoint::<Bulk, Out>(USB_EP_OUT)
            .map_err(|e| Error::Transfer(e.to_string()))?;
        let ep_in = iface
            .endpoint::<Bulk, In>(USB_EP_IN)
            .map_err(|e| Error::Transfer(e.to_string()))?;

        let printer = Self {
            device,
            ep_out: Arc::new(StdMutex::new(ep_out)),
            ep_in: Arc::new(StdMutex::new(ep_in)),
            serial,
        };

        // Reset and initialise device.
        printer.write_sync(&INVALIDATE_CMD)?;
        printer.write_sync(&INIT_CMD)?;

        Ok(printer)
    }

    /// A printer without hardware.
    #[cfg(test)]
    pub fn simulated(sim: &crate::usb::sim::Sim) -> Self {
        Self {
            device: Device::Ql570,
            ep_out: Arc::new(StdMutex::new(sim.pipe_out())),
            ep_in: Arc::new(StdMutex::new(sim.pipe_in())),
            serial: "simulated".into(),
        }
    }

    // -- Sync helpers (used during init only) --

    fn write_sync(&self, data: &[u8]) -> Result<()> {
        let mut ep = self.ep_out.lock().map_err(|_| Error::MutexPoisoned)?;
        ep.submit(data.to_vec().into());
        match ep.wait_next_complete(Duration::from_millis(USB_TIMEOUT_MS)) {
            Some(c) if c.status.is_err() => Err(Error::Transfer(format!("{:?}", c.status))),
            None => Err(Error::Transfer("USB write timeout".into())),
            _ => Ok(()),
        }
    }

    // -- Public accessors --

    #[must_use]
    pub const fn device(&self) -> Device {
        self.device
    }

    #[must_use]
    pub fn serial(&self) -> &str {
        &self.serial
    }

    // -- Async wrappers (dispatch blocking USB I/O off the runtime) --

    /// Write print data. The printer may take its time with it, see
    /// [`USB_DATA_TIMEOUT_MS`].
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        self.write_within(data, Duration::from_millis(USB_DATA_TIMEOUT_MS))
            .await
    }

    /// Write in chunks, for QL compatibility. The timeout applies to each.
    async fn write_within(&self, data: &[u8], timeout: Duration) -> Result<()> {
        let ep = Arc::clone(&self.ep_out);
        let data = data.to_vec();
        tokio::task::spawn_blocking(move || {
            let mut ep = ep.lock().map_err(|_| Error::MutexPoisoned)?;
            for chunk in data.chunks(USB_WRITE_CHUNK) {
                trace!(len = chunk.len(), "USB write");
                ep.submit(chunk.to_vec().into());
                match ep.wait_next_complete(timeout) {
                    Some(c) if c.status.is_err() => {
                        return Err(Error::Transfer(format!("{:?}", c.status)));
                    }
                    None => {
                        return Err(Error::Transfer("USB write timeout".into()));
                    }
                    _ => {}
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| Error::Transfer(e.to_string()))?
    }

    /// Read raw status bytes without sending a status request first.
    pub async fn read_raw(&self) -> Result<[u8; USB_READ_SIZE]> {
        let ep = Arc::clone(&self.ep_in);
        tokio::task::spawn_blocking(move || {
            let mut ep = ep.lock().map_err(|_| Error::MutexPoisoned)?;

            for attempt in 0..USB_READ_RETRIES {
                ep.submit(vec![0u8; USB_READ_BUFFER].into());
                match ep.wait_next_complete(Duration::from_millis(USB_READ_TIMEOUT_MS)) {
                    Some(c) if c.status.is_ok() && c.actual_len > 0 => {
                        let mut buf = [0u8; USB_READ_SIZE];
                        let len = c.actual_len.min(USB_READ_SIZE);
                        buf[..len].copy_from_slice(&c.buffer[..len]);
                        if buf[0..2] == STATUS_MAGIC {
                            trace!(?buf, attempt, "valid status");
                            return Ok(buf);
                        }
                        trace!(data = ?&buf[..8], attempt, "non-status data, retrying");
                    }
                    Some(c) if c.status.is_err() => {
                        return Err(Error::Transfer(format!("{:?}", c.status)));
                    }
                    _ => trace!(attempt, "USB read empty/timeout"),
                }
            }
            Err(Error::Transfer("USB read timeout after retries".into()))
        })
        .await
        .map_err(|e| Error::Transfer(e.to_string()))?
    }

    /// Take one short look at the IN endpoint and return a status frame if the
    /// printer volunteered one.
    ///
    /// This is not `read_raw`. During a raster transfer the printer sends
    /// nothing, so `read_raw`'s ten attempts at 500 ms each would cost five
    /// seconds for every 8 KiB written. One attempt with a 20 ms timeout keeps
    /// the back channel open without stalling the job.
    ///
    /// Anything that is not a status frame is discarded rather than reported:
    /// a partial frame mid-transfer is noise, not an error.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "submit and wait_next_complete must see the same locked endpoint"
    )]
    pub async fn poll_status(&self) -> Option<[u8; USB_READ_SIZE]> {
        let ep = Arc::clone(&self.ep_in);
        tokio::task::spawn_blocking(move || {
            let mut ep = ep.lock().ok()?;
            ep.submit(vec![0u8; USB_READ_BUFFER].into());
            let completion =
                ep.wait_next_complete(Duration::from_millis(STATUS_POLL_TIMEOUT_MS))?;
            if completion.status.is_err() || completion.actual_len == 0 {
                return None;
            }
            let mut buf = [0u8; USB_READ_SIZE];
            let len = completion.actual_len.min(USB_READ_SIZE);
            buf[..len].copy_from_slice(&completion.buffer[..len]);
            if buf[0..2] == STATUS_MAGIC {
                trace!(?buf, "printer volunteered a status frame");
                Some(buf)
            } else {
                None
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Send a status request and read the response.
    ///
    /// Only safe when nothing else is writing to the printer: the three bytes
    /// of `ESC i S` land in the raster stream otherwise. Callers hold the
    /// printer mutex for as long as they need that guarantee.
    pub async fn read(&self) -> Result<[u8; USB_READ_SIZE]> {
        self.write_within(&STATUS_REQUEST, Duration::from_millis(USB_TIMEOUT_MS))
            .await?;
        tokio::time::sleep(Duration::from_millis(USB_STATUS_DELAY_MS)).await;
        self.read_raw().await
    }
}
