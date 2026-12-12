//! Native Wayland clipboard bridge using `ext-data-control-v1` (preferred)
//! with `zwlr_data_control_manager_v1` fallback.
//!
//! Privacy: clipboard bytes are NEVER logged. Clips tagged with password-manager
//! hints (e.g. `x-kde-passwordManagerHint`) are skipped.

use std::{
    collections::HashMap,
    io::{Read, Write},
    os::fd::{AsFd, AsRawFd, OwnedFd},
    sync::mpsc as std_mpsc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use nix::{
    poll::{PollFd, PollFlags, PollTimeout, poll},
    unistd::{pipe, read as nix_read, write as nix_write},
};
use phonebridge_core::clipboard::MAX_CLIPBOARD_BYTES;
use tokio::sync::mpsc;
use tracing::{info, warn};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
    backend::ObjectId,
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};

#[derive(Debug, Clone)]
pub struct LocalClipboardClip {
    pub mime_type: String,
    pub data: Vec<u8>,
    pub sensitive: bool,
}

#[derive(Debug, Clone)]
enum ClipboardCmd {
    SetSelection { mime_type: String, data: Vec<u8> },
}

#[derive(Clone)]
pub struct WaylandClipboardHandle {
    cmd_tx: std_mpsc::Sender<ClipboardCmd>,
    wake_fd: std::sync::Arc<OwnedFd>,
}

impl WaylandClipboardHandle {
    pub fn set_selection(&self, mime_type: String, data: Vec<u8>) -> Result<()> {
        self.cmd_tx
            .send(ClipboardCmd::SetSelection { mime_type, data })
            .map_err(|_| anyhow::anyhow!("wayland clipboard thread stopped"))?;
        let _ = nix_write(&*self.wake_fd, &[1u8]);
        Ok(())
    }
}

pub fn spawn_wayland_clipboard()
-> Option<(WaylandClipboardHandle, mpsc::UnboundedReceiver<LocalClipboardClip>)> {
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(err) => {
            warn!("wayland connection unavailable for clipboard: {err}");
            return None;
        }
    };

    let (wake_rx, wake_tx) = match pipe() {
        Ok(pair) => pair,
        Err(err) => {
            warn!("clipboard wakeup pipe failed: {err}");
            return None;
        }
    };
    let (cmd_tx, cmd_rx) = std_mpsc::channel();
    let (clip_tx, clip_rx) = mpsc::unbounded_channel();

    std::thread::Builder::new()
        .name("pb-wl-clipboard".into())
        .spawn(move || {
            if let Err(err) = run_clipboard_loop(conn, wake_rx, cmd_rx, clip_tx) {
                warn!("wayland clipboard loop exited: {err}");
            }
        })
        .ok()?;

    Some((
        WaylandClipboardHandle {
            cmd_tx,
            wake_fd: std::sync::Arc::new(wake_tx),
        },
        clip_rx,
    ))
}

enum DeviceHandle {
    Ext(ExtDataControlDeviceV1),
    Wlr(ZwlrDataControlDeviceV1),
}

enum SourceHandle {
    Ext(ExtDataControlSourceV1),
    Wlr(ZwlrDataControlSourceV1),
}

impl SourceHandle {
    fn destroy(self) {
        match self {
            Self::Ext(s) => s.destroy(),
            Self::Wlr(s) => s.destroy(),
        }
    }
}

struct ClipboardState {
    seat: Option<wl_seat::WlSeat>,
    ext_mgr: Option<ExtDataControlManagerV1>,
    wlr_mgr: Option<ZwlrDataControlManagerV1>,
    device: Option<DeviceHandle>,
    using_ext: bool,

    offers: HashMap<ObjectId, Vec<String>>,
    active_source: Option<SourceHandle>,
    active_payload: Option<(String, Vec<u8>)>,
    clip_tx: mpsc::UnboundedSender<LocalClipboardClip>,
}

impl ClipboardState {
    fn setup_device(&mut self, qh: &QueueHandle<Self>) {
        if self.device.is_some() {
            return;
        }
        let Some(ref seat) = self.seat else {
            return;
        };
        if let Some(ref mgr) = self.ext_mgr {
            let dev = mgr.get_data_device(seat, qh, ());
            self.device = Some(DeviceHandle::Ext(dev));
            self.using_ext = true;
            info!("wayland clipboard active via ext_data_control_v1");
        } else if let Some(ref mgr) = self.wlr_mgr {
            let dev = mgr.get_data_device(seat, qh, ());
            self.device = Some(DeviceHandle::Wlr(dev));
            self.using_ext = false;
            info!("wayland clipboard active via zwlr_data_control_manager_v1");
        }
    }

    fn apply_selection(&mut self, qh: &QueueHandle<Self>, mime_type: String, data: Vec<u8>) {
        let mut offered = vec![mime_type.clone()];
        if mime_type == "text/plain" {
            offered.push("text/plain;charset=utf-8".into());
            offered.push("UTF8_STRING".into());
            offered.push("STRING".into());
            offered.push("TEXT".into());
        }
        self.active_payload = Some((mime_type, data));

        match (&self.device, &self.ext_mgr, &self.wlr_mgr) {
            (Some(DeviceHandle::Ext(dev)), Some(mgr), _) => {
                let src = mgr.create_data_source(qh, ());
                for m in &offered {
                    src.offer(m.clone());
                }
                dev.set_selection(Some(&src));
                if let Some(old) = self.active_source.replace(SourceHandle::Ext(src)) {
                    old.destroy();
                }
            }
            (Some(DeviceHandle::Wlr(dev)), _, Some(mgr)) => {
                let src = mgr.create_data_source(qh, ());
                for m in &offered {
                    src.offer(m.clone());
                }
                dev.set_selection(Some(&src));
                if let Some(old) = self.active_source.replace(SourceHandle::Wlr(src)) {
                    old.destroy();
                }
            }
            _ => {}
        }
    }

    fn handle_offer_selection<F>(
        &mut self,
        offer_id: Option<ObjectId>,
        receive_fn: F,
    ) where
        F: FnOnce(&str, OwnedFd),
    {
        let Some(id) = offer_id else {
            return;
        };
        let Some(mimes) = self.offers.remove(&id) else {
            return;
        };

        if mimes.iter().any(|m| {
            m.eq_ignore_ascii_case("x-kde-passwordManagerHint")
                || m.to_ascii_lowercase().contains("password")
        }) {
            let _ = self.clip_tx.send(LocalClipboardClip {
                mime_type: "text/plain".into(),
                data: Vec::new(),
                sensitive: true,
            });
            return;
        }

        let Some(chosen) = choose_preferred_mime(&mimes) else {
            return;
        };
        let Ok((read_fd, write_fd)) = pipe() else {
            return;
        };
        receive_fn(&chosen, write_fd);

        let tx = self.clip_tx.clone();
        std::thread::spawn(move || {
            if let Ok(bytes) = read_fd_bounded(read_fd, MAX_CLIPBOARD_BYTES) {
                if !bytes.is_empty() {
                    let _ = tx.send(LocalClipboardClip {
                        mime_type: chosen,
                        data: bytes,
                        sensitive: false,
                    });
                }
            }
        });
    }

    fn serve_source_send(&self, mime_type: &str, fd: OwnedFd) {
        let Some((ref active_mime, ref data)) = self.active_payload else {
            return;
        };
        let compatible = mime_type == active_mime
            || (active_mime == "text/plain"
                && (mime_type.starts_with("text/plain")
                    || mime_type == "UTF8_STRING"
                    || mime_type == "STRING"
                    || mime_type == "TEXT"));
        if !compatible {
            return;
        }
        let bytes = data.clone();
        std::thread::spawn(move || {
            let mut file = std::fs::File::from(fd);
            let _ = file.write_all(&bytes);
        });
    }
}

fn choose_preferred_mime(mimes: &[String]) -> Option<String> {
    for target in [
        "image/png",
        "image/jpeg",
        "image/webp",
        "text/plain;charset=utf-8",
        "text/plain",
        "UTF8_STRING",
    ] {
        if let Some(found) = mimes.iter().find(|m| m.eq_ignore_ascii_case(target)) {
            return Some(found.clone());
        }
    }
    None
}

fn read_fd_bounded(fd: OwnedFd, max_bytes: usize) -> Result<Vec<u8>> {
    let mut file = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        if out.len() + n > max_bytes {
            anyhow::bail!("clipboard payload exceeds limit");
        }
        out.extend_from_slice(&chunk[..n]);
    }
    Ok(out)
}

fn run_clipboard_loop(
    conn: Connection,
    wake_rx: OwnedFd,
    cmd_rx: std_mpsc::Receiver<ClipboardCmd>,
    clip_tx: mpsc::UnboundedSender<LocalClipboardClip>,
) -> Result<()> {
    let mut event_queue = conn.new_event_queue::<ClipboardState>();
    let qh = event_queue.handle();
    let display = conn.display();
    let _registry = display.get_registry(&qh, ());

    let mut state = ClipboardState {
        seat: None,
        ext_mgr: None,
        wlr_mgr: None,
        device: None,
        using_ext: false,
        offers: HashMap::new(),
        active_source: None,
        active_payload: None,
        clip_tx,
    };

    event_queue.roundtrip(&mut state).context("initial roundtrip")?;
    state.setup_device(&qh);
    event_queue.roundtrip(&mut state).context("device roundtrip")?;

    if state.device.is_none() {
        anyhow::bail!("compositor offers neither ext_data_control_v1 nor zwlr_data_control_manager_v1");
    }

    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                ClipboardCmd::SetSelection { mime_type, data } => {
                    state.apply_selection(&qh, mime_type, data);
                }
            }
        }
        let _ = event_queue.dispatch_pending(&mut state);
        let _ = conn.flush();

        if let Some(read_guard) = conn.prepare_read() {
            let wl_raw = read_guard.connection_fd().as_raw_fd();
            let borrowed_wl = unsafe { std::os::fd::BorrowedFd::borrow_raw(wl_raw) };
            let mut fds = [
                PollFd::new(borrowed_wl, PollFlags::POLLIN),
                PollFd::new(wake_rx.as_fd(), PollFlags::POLLIN),
            ];
            let _ = poll(&mut fds, PollTimeout::from(500u16));
            if fds[0]
                .revents()
                .is_some_and(|r| r.contains(PollFlags::POLLIN))
            {
                let _ = read_guard.read();
            } else {
                drop(read_guard);
            }
            if fds[1]
                .revents()
                .is_some_and(|r| r.contains(PollFlags::POLLIN))
            {
                let mut drain = [0u8; 64];
                let _ = nix_read(wake_rx.as_raw_fd(), &mut drain);
            }
        }
        event_queue.dispatch_pending(&mut state)?;
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for ClipboardState {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(reg.bind(name, version.min(9), qh, ()));
                }
                "ext_data_control_manager_v1" if state.ext_mgr.is_none() => {
                    state.ext_mgr = Some(reg.bind(name, 1, qh, ()));
                }
                "zwlr_data_control_manager_v1" if state.wlr_mgr.is_none() => {
                    state.wlr_mgr = Some(reg.bind(name, version.min(2), qh, ()));
                }
                _ => {}
            }
        }
    }
}

delegate_noop!(ClipboardState: ignore wl_seat::WlSeat);
delegate_noop!(ClipboardState: ignore ExtDataControlManagerV1);
delegate_noop!(ClipboardState: ignore ZwlrDataControlManagerV1);

impl Dispatch<ExtDataControlDeviceV1, ()> for ClipboardState {
    fn event(
        state: &mut Self,
        _proxy: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
            }
            ext_data_control_device_v1::Event::Selection { id } => {
                if let Some(offer) = id {
                    let oid = offer.id();
                    state.handle_offer_selection(Some(oid), |mime, fd| {
                        offer.receive(mime.to_string(), fd.as_fd());
                    });
                    offer.destroy();
                }
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(ClipboardState, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for ClipboardState {
    fn event(
        state: &mut Self,
        proxy: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            if let Some(list) = state.offers.get_mut(&proxy.id()) {
                list.push(mime_type);
            }
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for ClipboardState {
    fn event(
        state: &mut Self,
        proxy: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                state.serve_source_send(&mime_type, fd);
            }
            ext_data_control_source_v1::Event::Cancelled => {
                proxy.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for ClipboardState {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        _: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_device_v1::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
            }
            zwlr_data_control_device_v1::Event::Selection { id } => {
                if let Some(offer) = id {
                    let oid = offer.id();
                    state.handle_offer_selection(Some(oid), |mime, fd| {
                        offer.receive(mime.to_string(), fd.as_fd());
                    });
                    offer.destroy();
                }
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(ClipboardState, ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for ClipboardState {
    fn event(
        state: &mut Self,
        proxy: &ZwlrDataControlOfferV1,
        event: zwlr_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event {
            if let Some(list) = state.offers.get_mut(&proxy.id()) {
                list.push(mime_type);
            }
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for ClipboardState {
    fn event(
        state: &mut Self,
        proxy: &ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                state.serve_source_send(&mime_type, fd);
            }
            zwlr_data_control_source_v1::Event::Cancelled => {
                proxy.destroy();
            }
            _ => {}
        }
    }
}
