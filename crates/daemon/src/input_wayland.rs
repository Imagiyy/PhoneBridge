//! Virtual pointer and keyboard injector on Linux:
//! primary `zwlr_virtual_pointer_v1` + `zwp_virtual_keyboard_v1`,
//! with `/dev/uinput` (`evdev`) fallback.
//!
//! Tracks all held keys and buttons and releases them cleanly on disconnect.
//! Keystrokes are NEVER logged.

use std::{
    collections::HashSet,
    ffi::CString,
    io::{Read, Seek, SeekFrom, Write},
    os::fd::{AsFd, AsRawFd, OwnedFd},
    sync::mpsc as std_mpsc,
    time::Instant,
};

use anyhow::Result;
use evdev::{
    AttributeSet, EventType, InputEvent, KeyCode, RelativeAxisCode, uinput::VirtualDevice,
};
use nix::{
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::memfd::{MemFdCreateFlag, memfd_create},
    unistd::{pipe, read as nix_read, write as nix_write},
};
use phonebridge_core::proto::{KeyEvent, KeyEventKind, PointerEvent, PointerEventKind};
use tracing::{info, warn};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    protocol::{wl_keyboard, wl_pointer, wl_registry, wl_seat},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

// Linux evdev keycodes used by modifier tracking and UTF-8 ASCII fallback.
const KEY_ESC: u32 = 1;
const KEY_1: u32 = 2;
const KEY_MINUS: u32 = 12;
const KEY_EQUAL: u32 = 13;
const KEY_BACKSPACE: u32 = 14;
const KEY_TAB: u32 = 15;
const KEY_Q: u32 = 16;
const KEY_W: u32 = 17;
const KEY_E: u32 = 18;
const KEY_R: u32 = 19;
const KEY_T: u32 = 20;
const KEY_Y: u32 = 21;
const KEY_U: u32 = 22;
const KEY_I: u32 = 23;
const KEY_O: u32 = 24;
const KEY_P: u32 = 25;
const KEY_LEFTBRACE: u32 = 26;
const KEY_RIGHTBRACE: u32 = 27;
const KEY_ENTER: u32 = 28;
const KEY_LEFTCTRL: u32 = 29;
const KEY_A: u32 = 30;
const KEY_S: u32 = 31;
const KEY_D: u32 = 32;
const KEY_F: u32 = 33;
const KEY_G: u32 = 34;
const KEY_H: u32 = 35;
const KEY_J: u32 = 36;
const KEY_K: u32 = 37;
const KEY_L: u32 = 38;
const KEY_SEMICOLON: u32 = 39;
const KEY_APOSTROPHE: u32 = 40;
const KEY_GRAVE: u32 = 41;
const KEY_LEFTSHIFT: u32 = 42;
const KEY_BACKSLASH: u32 = 43;
const KEY_Z: u32 = 44;
const KEY_X: u32 = 45;
const KEY_C: u32 = 46;
const KEY_V: u32 = 47;
const KEY_B: u32 = 48;
const KEY_N: u32 = 49;
const KEY_M: u32 = 50;
const KEY_COMMA: u32 = 51;
const KEY_DOT: u32 = 52;
const KEY_SLASH: u32 = 53;
const KEY_RIGHTSHIFT: u32 = 54;
const KEY_LEFTALT: u32 = 56;
const KEY_SPACE: u32 = 57;
const KEY_CAPSLOCK: u32 = 58;
const KEY_RIGHTCTRL: u32 = 97;
const KEY_RIGHTALT: u32 = 100;
const KEY_LEFTMETA: u32 = 125;
const KEY_RIGHTMETA: u32 = 126;

#[derive(Debug)]
enum InputCmd {
    Pointer(PointerEvent),
    Key(KeyEvent),
    ReleaseAll,
}

#[derive(Clone)]
pub struct VirtualInputHandle {
    cmd_tx: std_mpsc::Sender<InputCmd>,
    wake_fd: std::sync::Arc<OwnedFd>,
}

impl VirtualInputHandle {
    pub fn send_pointer(&self, ev: PointerEvent) -> Result<()> {
        self.cmd_tx
            .send(InputCmd::Pointer(ev))
            .map_err(|_| anyhow::anyhow!("virtual input thread stopped"))?;
        let _ = nix_write(&*self.wake_fd, &[1u8]);
        Ok(())
    }

    pub fn send_key(&self, ev: KeyEvent) -> Result<()> {
        self.cmd_tx
            .send(InputCmd::Key(ev))
            .map_err(|_| anyhow::anyhow!("virtual input thread stopped"))?;
        let _ = nix_write(&*self.wake_fd, &[1u8]);
        Ok(())
    }

    pub fn release_all(&self) {
        let _ = self.cmd_tx.send(InputCmd::ReleaseAll);
        let _ = nix_write(&*self.wake_fd, &[1u8]);
    }
}

pub fn spawn_virtual_input() -> Option<VirtualInputHandle> {
    let (wake_rx, wake_tx) = pipe().ok()?;
    let (cmd_tx, cmd_rx) = std_mpsc::channel();

    std::thread::Builder::new()
        .name("pb-virtual-input".into())
        .spawn(move || {
            if let Err(err) = run_wayland_input(wake_rx, &cmd_rx) {
                warn!("wayland virtual input unavailable ({err}), trying uinput fallback");
                if let Err(uerr) = run_uinput_fallback(&cmd_rx) {
                    warn!("uinput fallback unavailable: {uerr}");
                }
            }
        })
        .ok()?;

    Some(VirtualInputHandle {
        cmd_tx,
        wake_fd: std::sync::Arc::new(wake_tx),
    })
}

struct WaylandInputState {
    seat: Option<wl_seat::WlSeat>,
    wl_kbd: Option<wl_keyboard::WlKeyboard>,
    ptr_mgr: Option<ZwlrVirtualPointerManagerV1>,
    kbd_mgr: Option<ZwpVirtualKeyboardManagerV1>,
    vptr: Option<ZwlrVirtualPointerV1>,
    vkbd: Option<ZwpVirtualKeyboardV1>,

    keymap_bytes: Option<Vec<u8>>,
    keymap_sent: bool,

    held_keys: HashSet<u32>,
    held_buttons: HashSet<u32>,
    mods_depressed: u32,
    t0: Instant,
}

impl WaylandInputState {
    fn now_ms(&self) -> u32 {
        self.t0.elapsed().as_millis() as u32
    }

    fn setup_devices(&mut self, qh: &QueueHandle<Self>) {
        if let (Some(seat), Some(mgr)) = (&self.seat, &self.ptr_mgr)
            && self.vptr.is_none()
        {
            self.vptr = Some(mgr.create_virtual_pointer(Some(seat), qh, ()));
        }
        if let (Some(seat), Some(mgr)) = (&self.seat, &self.kbd_mgr)
            && self.vkbd.is_none()
        {
            self.vkbd = Some(mgr.create_virtual_keyboard(seat, qh, ()));
        }
        if self.wl_kbd.is_none()
            && let Some(seat) = &self.seat
        {
            self.wl_kbd = Some(seat.get_keyboard(qh, ()));
        }
    }

    fn ensure_keymap(&mut self) {
        if self.keymap_sent {
            return;
        }
        let Some(ref vkbd) = self.vkbd else {
            return;
        };
        let bytes = self
            .keymap_bytes
            .clone()
            .unwrap_or_else(|| MINIMAL_US_KEYMAP.as_bytes().to_vec());
        if let Ok(fd) = create_keymap_memfd(&bytes) {
            vkbd.keymap(
                wl_keyboard::KeymapFormat::XkbV1 as u32,
                fd.as_fd(),
                bytes.len() as u32,
            );
            self.keymap_sent = true;
        }
    }

    fn handle_pointer(&mut self, ev: PointerEvent) {
        let Some(ref vptr) = self.vptr else {
            return;
        };
        let t = self.now_ms();
        match PointerEventKind::try_from(ev.kind).unwrap_or(PointerEventKind::Unspecified) {
            PointerEventKind::MoveRel => {
                vptr.motion(t, ev.dx, ev.dy);
                vptr.frame();
            }
            PointerEventKind::Button => {
                if ev.pressed {
                    self.held_buttons.insert(ev.button);
                } else {
                    self.held_buttons.remove(&ev.button);
                }
                let st = if ev.pressed {
                    wl_pointer::ButtonState::Pressed
                } else {
                    wl_pointer::ButtonState::Released
                };
                vptr.button(t, ev.button, st);
                vptr.frame();
            }
            PointerEventKind::AxisVertical => {
                vptr.axis_source(wl_pointer::AxisSource::Finger);
                vptr.axis(t, wl_pointer::Axis::VerticalScroll, ev.delta);
                vptr.frame();
            }
            PointerEventKind::AxisHorizontal => {
                vptr.axis_source(wl_pointer::AxisSource::Finger);
                vptr.axis(t, wl_pointer::Axis::HorizontalScroll, ev.delta);
                vptr.frame();
            }
            PointerEventKind::SwipeThree => {
                trigger_three_finger_swipe(ev.dx, ev.dy);
            }
            PointerEventKind::Unspecified => {}
        }
    }

    fn emit_key(&mut self, keycode: u32, pressed: bool) {
        self.ensure_keymap();
        let Some(ref vkbd) = self.vkbd else {
            return;
        };
        let t = self.now_ms();
        if pressed {
            self.held_keys.insert(keycode);
        } else {
            self.held_keys.remove(&keycode);
        }
        vkbd.key(t, keycode, if pressed { 1 } else { 0 });

        if let Some(bit) = modifier_mask(keycode) {
            if pressed {
                self.mods_depressed |= bit;
            } else {
                self.mods_depressed &= !bit;
            }
            vkbd.modifiers(self.mods_depressed, 0, 0, 0);
        }
    }

    fn handle_key(&mut self, ev: KeyEvent) {
        match KeyEventKind::try_from(ev.kind).unwrap_or(KeyEventKind::Unspecified) {
            KeyEventKind::KeyLinux => {
                self.emit_key(ev.keycode, ev.pressed);
            }
            KeyEventKind::Utf8Text => {
                for ch in ev.text.chars() {
                    if let Some((shift, code)) = ascii_to_evdev(ch) {
                        if shift {
                            self.emit_key(KEY_LEFTSHIFT, true);
                        }
                        self.emit_key(code, true);
                        self.emit_key(code, false);
                        if shift {
                            self.emit_key(KEY_LEFTSHIFT, false);
                        }
                    }
                }
            }
            KeyEventKind::ReleaseAll => {
                self.release_all();
            }
            KeyEventKind::Unspecified => {}
        }
    }

    fn release_all(&mut self) {
        let keys: Vec<u32> = self.held_keys.drain().collect();
        if !keys.is_empty() {
            let t = self.now_ms();
            if let Some(ref vkbd) = self.vkbd {
                for code in keys {
                    vkbd.key(t, code, 0);
                }
                self.mods_depressed = 0;
                vkbd.modifiers(0, 0, 0, 0);
            }
        }
        let btns: Vec<u32> = self.held_buttons.drain().collect();
        if !btns.is_empty() {
            let t = self.now_ms();
            if let Some(ref vptr) = self.vptr {
                for b in btns {
                    vptr.button(t, b, wl_pointer::ButtonState::Released);
                }
                vptr.frame();
            }
        }
    }
}

fn run_wayland_input(wake_rx: OwnedFd, cmd_rx: &std_mpsc::Receiver<InputCmd>) -> Result<()> {
    let conn = Connection::connect_to_env()?;
    let mut eq = conn.new_event_queue::<WaylandInputState>();
    let qh = eq.handle();
    let _reg = conn.display().get_registry(&qh, ());

    let mut state = WaylandInputState {
        seat: None,
        wl_kbd: None,
        ptr_mgr: None,
        kbd_mgr: None,
        vptr: None,
        vkbd: None,
        keymap_bytes: None,
        keymap_sent: false,
        held_keys: HashSet::new(),
        held_buttons: HashSet::new(),
        mods_depressed: 0,
        t0: Instant::now(),
    };

    eq.roundtrip(&mut state)?;
    state.setup_devices(&qh);
    eq.roundtrip(&mut state)?;
    eq.roundtrip(&mut state)?;

    if state.vptr.is_none() || state.vkbd.is_none() {
        anyhow::bail!("compositor lacks virtual pointer or virtual keyboard protocol");
    }

    info!("wayland virtual input active (zwlr_virtual_pointer_v1 + zwp_virtual_keyboard_v1)");
    state.ensure_keymap();
    let _ = conn.flush();

    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                InputCmd::Pointer(ev) => state.handle_pointer(ev),
                InputCmd::Key(ev) => state.handle_key(ev),
                InputCmd::ReleaseAll => state.release_all(),
            }
        }
        let _ = eq.dispatch_pending(&mut state);
        let _ = conn.flush();

        if let Some(guard) = conn.prepare_read() {
            let wl_raw = guard.connection_fd().as_raw_fd();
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
                let _ = guard.read();
            } else {
                drop(guard);
            }
            if fds[1]
                .revents()
                .is_some_and(|r| r.contains(PollFlags::POLLIN))
            {
                let mut buf = [0u8; 64];
                let _ = nix_read(wake_rx.as_raw_fd(), &mut buf);
            }
        }
        eq.dispatch_pending(&mut state)?;
    }
}

fn run_uinput_fallback(cmd_rx: &std_mpsc::Receiver<InputCmd>) -> Result<()> {
    let mut keys = AttributeSet::<KeyCode>::new();
    for code in 1..=248u16 {
        keys.insert(KeyCode::new(code));
    }
    keys.insert(KeyCode::BTN_LEFT);
    keys.insert(KeyCode::BTN_RIGHT);
    keys.insert(KeyCode::BTN_MIDDLE);

    let mut axes = AttributeSet::<RelativeAxisCode>::new();
    axes.insert(RelativeAxisCode::REL_X);
    axes.insert(RelativeAxisCode::REL_Y);
    axes.insert(RelativeAxisCode::REL_WHEEL);
    axes.insert(RelativeAxisCode::REL_HWHEEL);

    let mut vdev = VirtualDevice::builder()?
        .name("PhoneBridge Virtual Input")
        .with_keys(&keys)?
        .with_relative_axes(&axes)?
        .build()?;

    info!("uinput fallback virtual input active");
    let mut held_keys: HashSet<u16> = HashSet::new();

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            InputCmd::Pointer(ev) => {
                let mut batch = Vec::new();
                match PointerEventKind::try_from(ev.kind).unwrap_or(PointerEventKind::Unspecified) {
                    PointerEventKind::MoveRel => {
                        if ev.dx != 0.0 {
                            batch.push(InputEvent::new(
                                EventType::RELATIVE.0,
                                RelativeAxisCode::REL_X.0,
                                ev.dx.round() as i32,
                            ));
                        }
                        if ev.dy != 0.0 {
                            batch.push(InputEvent::new(
                                EventType::RELATIVE.0,
                                RelativeAxisCode::REL_Y.0,
                                ev.dy.round() as i32,
                            ));
                        }
                    }
                    PointerEventKind::Button => {
                        let code = ev.button as u16;
                        if ev.pressed {
                            held_keys.insert(code);
                        } else {
                            held_keys.remove(&code);
                        }
                        batch.push(InputEvent::new(
                            EventType::KEY.0,
                            code,
                            if ev.pressed { 1 } else { 0 },
                        ));
                    }
                    PointerEventKind::AxisVertical => {
                        let step = if ev.delta > 0.0 { -1 } else { 1 };
                        batch.push(InputEvent::new(
                            EventType::RELATIVE.0,
                            RelativeAxisCode::REL_WHEEL.0,
                            step,
                        ));
                    }
                    PointerEventKind::AxisHorizontal => {
                        let step = if ev.delta > 0.0 { 1 } else { -1 };
                        batch.push(InputEvent::new(
                            EventType::RELATIVE.0,
                            RelativeAxisCode::REL_HWHEEL.0,
                            step,
                        ));
                    }
                    PointerEventKind::SwipeThree => {
                        trigger_three_finger_swipe(ev.dx, ev.dy);
                    }
                    PointerEventKind::Unspecified => {}
                }
                if !batch.is_empty() {
                    let _ = vdev.emit(&batch);
                }
            }
            InputCmd::Key(ev) => {
                match KeyEventKind::try_from(ev.kind).unwrap_or(KeyEventKind::Unspecified) {
                    KeyEventKind::KeyLinux => {
                        let c = ev.keycode as u16;
                        if ev.pressed {
                            held_keys.insert(c);
                        } else {
                            held_keys.remove(&c);
                        }
                        let _ = vdev.emit(&[InputEvent::new(
                            EventType::KEY.0,
                            c,
                            if ev.pressed { 1 } else { 0 },
                        )]);
                    }
                    KeyEventKind::Utf8Text => {
                        for ch in ev.text.chars() {
                            if let Some((shift, code)) = ascii_to_evdev(ch) {
                                let mut batch = Vec::new();
                                if shift {
                                    batch.push(InputEvent::new(
                                        EventType::KEY.0,
                                        KEY_LEFTSHIFT as u16,
                                        1,
                                    ));
                                }
                                batch.push(InputEvent::new(EventType::KEY.0, code as u16, 1));
                                batch.push(InputEvent::new(EventType::KEY.0, code as u16, 0));
                                if shift {
                                    batch.push(InputEvent::new(
                                        EventType::KEY.0,
                                        KEY_LEFTSHIFT as u16,
                                        0,
                                    ));
                                }
                                let _ = vdev.emit(&batch);
                            }
                        }
                    }
                    KeyEventKind::ReleaseAll => {
                        let batch: Vec<_> = held_keys
                            .drain()
                            .map(|c| InputEvent::new(EventType::KEY.0, c, 0))
                            .collect();
                        if !batch.is_empty() {
                            let _ = vdev.emit(&batch);
                        }
                    }
                    KeyEventKind::Unspecified => {}
                }
            }
            InputCmd::ReleaseAll => {
                let batch: Vec<_> = held_keys
                    .drain()
                    .map(|c| InputEvent::new(EventType::KEY.0, c, 0))
                    .collect();
                if !batch.is_empty() {
                    let _ = vdev.emit(&batch);
                }
            }
        }
    }
    Ok(())
}

fn trigger_three_finger_swipe(dx: f64, dy: f64) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    let horizontal = dx.abs() >= dy.abs();
    std::thread::spawn(move || {
        if horizontal {
            let ws = if dx < 0.0 { "r+1" } else { "r-1" };
            let lua_call = format!("hl.dsp.focus({{ workspace = '{ws}' }})");
            let ok = std::process::Command::new("hyprctl")
                .args(["dispatch", &lua_call])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                let _ = std::process::Command::new("hyprctl")
                    .args(["dispatch", "workspace", ws])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        } else if dy < 0.0 {
            let ok = std::process::Command::new("noctalia")
                .args(["msg", "window-switcher", "toggle"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                let _ = std::process::Command::new("noctalia")
                    .args(["msg", "window-switcher"])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        } else {
            let _ = std::process::Command::new("noctalia")
                .args(["msg", "panel-toggle", "launcher"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    });
}

fn create_keymap_memfd(bytes: &[u8]) -> Result<OwnedFd> {
    let name = CString::new("pb-keymap")?;
    let fd = memfd_create(&name, MemFdCreateFlag::MFD_CLOEXEC)?;
    let mut file = std::fs::File::from(fd);
    file.write_all(bytes)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(file.into())
}

fn modifier_mask(keycode: u32) -> Option<u32> {
    match keycode {
        KEY_LEFTSHIFT | KEY_RIGHTSHIFT => Some(1),
        KEY_CAPSLOCK => Some(2),
        KEY_LEFTCTRL | KEY_RIGHTCTRL => Some(4),
        KEY_LEFTALT | KEY_RIGHTALT => Some(8),
        KEY_LEFTMETA | KEY_RIGHTMETA => Some(64),
        _ => None,
    }
}

fn ascii_to_evdev(ch: char) -> Option<(bool, u32)> {
    Some(match ch {
        'a' => (false, KEY_A),
        'b' => (false, KEY_B),
        'c' => (false, KEY_C),
        'd' => (false, KEY_D),
        'e' => (false, KEY_E),
        'f' => (false, KEY_F),
        'g' => (false, KEY_G),
        'h' => (false, KEY_H),
        'i' => (false, KEY_I),
        'j' => (false, KEY_J),
        'k' => (false, KEY_K),
        'l' => (false, KEY_L),
        'm' => (false, KEY_M),
        'n' => (false, KEY_N),
        'o' => (false, KEY_O),
        'p' => (false, KEY_P),
        'q' => (false, KEY_Q),
        'r' => (false, KEY_R),
        's' => (false, KEY_S),
        't' => (false, KEY_T),
        'u' => (false, KEY_U),
        'v' => (false, KEY_V),
        'w' => (false, KEY_W),
        'x' => (false, KEY_X),
        'y' => (false, KEY_Y),
        'z' => (false, KEY_Z),
        'A'..='Z' => (true, ascii_to_evdev(ch.to_ascii_lowercase())?.1),
        '1' => (false, KEY_1),
        '2' => (false, KEY_1 + 1),
        '3' => (false, KEY_1 + 2),
        '4' => (false, KEY_1 + 3),
        '5' => (false, KEY_1 + 4),
        '6' => (false, KEY_1 + 5),
        '7' => (false, KEY_1 + 6),
        '8' => (false, KEY_1 + 7),
        '9' => (false, KEY_1 + 8),
        '0' => (false, KEY_1 + 9),
        '!' => (true, KEY_1),
        '@' => (true, KEY_1 + 1),
        '#' => (true, KEY_1 + 2),
        '$' => (true, KEY_1 + 3),
        '%' => (true, KEY_1 + 4),
        '^' => (true, KEY_1 + 5),
        '&' => (true, KEY_1 + 6),
        '*' => (true, KEY_1 + 7),
        '(' => (true, KEY_1 + 8),
        ')' => (true, KEY_1 + 9),
        ' ' => (false, KEY_SPACE),
        '\n' | '\r' => (false, KEY_ENTER),
        '\t' => (false, KEY_TAB),
        '\x08' => (false, KEY_BACKSPACE),
        '\x1b' => (false, KEY_ESC),
        '-' => (false, KEY_MINUS),
        '_' => (true, KEY_MINUS),
        '=' => (false, KEY_EQUAL),
        '+' => (true, KEY_EQUAL),
        '[' => (false, KEY_LEFTBRACE),
        '{' => (true, KEY_LEFTBRACE),
        ']' => (false, KEY_RIGHTBRACE),
        '}' => (true, KEY_RIGHTBRACE),
        ';' => (false, KEY_SEMICOLON),
        ':' => (true, KEY_SEMICOLON),
        '\'' => (false, KEY_APOSTROPHE),
        '"' => (true, KEY_APOSTROPHE),
        '`' => (false, KEY_GRAVE),
        '~' => (true, KEY_GRAVE),
        '\\' => (false, KEY_BACKSLASH),
        '|' => (true, KEY_BACKSLASH),
        ',' => (false, KEY_COMMA),
        '<' => (true, KEY_COMMA),
        '.' => (false, KEY_DOT),
        '>' => (true, KEY_DOT),
        '/' => (false, KEY_SLASH),
        '?' => (true, KEY_SLASH),
        _ => return None,
    })
}

impl Dispatch<wl_registry::WlRegistry, ()> for WaylandInputState {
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
                "zwlr_virtual_pointer_manager_v1" if state.ptr_mgr.is_none() => {
                    state.ptr_mgr = Some(reg.bind(name, version.min(2), qh, ()));
                }
                "zwp_virtual_keyboard_manager_v1" if state.kbd_mgr.is_none() => {
                    state.kbd_mgr = Some(reg.bind(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for WaylandInputState {
    fn event(
        state: &mut Self,
        _proxy: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Keymap { fd, size, .. } = event {
            let mut file = std::fs::File::from(fd);
            let mut buf = vec![0u8; (size as usize).min(256 * 1024)];
            if file.read_exact(&mut buf).is_ok() {
                state.keymap_bytes = Some(buf);
                if let Some(ref vkbd) = state.vkbd
                    && let Ok(mfd) = create_keymap_memfd(state.keymap_bytes.as_ref().unwrap())
                {
                    vkbd.keymap(wl_keyboard::KeymapFormat::XkbV1 as u32, mfd.as_fd(), size);
                    state.keymap_sent = true;
                }
            }
        }
    }
}

delegate_noop!(WaylandInputState: ignore wl_seat::WlSeat);
delegate_noop!(WaylandInputState: ignore ZwlrVirtualPointerManagerV1);
delegate_noop!(WaylandInputState: ignore ZwlrVirtualPointerV1);
delegate_noop!(WaylandInputState: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(WaylandInputState: ignore ZwpVirtualKeyboardV1);

const MINIMAL_US_KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "evdev" {
    minimum = 8; maximum = 255;
    <ESC> = 9; <AE01> = 10; <AE02> = 11; <AE03> = 12; <AE04> = 13; <AE05> = 14;
    <AE06> = 15; <AE07> = 16; <AE08> = 17; <AE09> = 18; <AE10> = 19; <AE11> = 20;
    <AE12> = 21; <BKSP> = 22; <TAB> = 23;
    <AD01> = 24; <AD02> = 25; <AD03> = 26; <AD04> = 27; <AD05> = 28; <AD06> = 29;
    <AD07> = 30; <AD08> = 31; <AD09> = 32; <AD10> = 33; <AD11> = 34; <AD12> = 35;
    <RTRN> = 36; <LCTL> = 37;
    <AC01> = 38; <AC02> = 39; <AC03> = 40; <AC04> = 41; <AC05> = 42; <AC06> = 43;
    <AC07> = 44; <AC08> = 45; <AC09> = 46; <AC10> = 47; <AC11> = 48; <TLDE> = 49;
    <LFSH> = 50; <BKSL> = 51;
    <AB01> = 52; <AB02> = 53; <AB03> = 54; <AB04> = 55; <AB05> = 56; <AB06> = 57;
    <AB07> = 58; <AB08> = 59; <AB09> = 60; <AB10> = 61; <RTSH> = 62;
    <LALT> = 64; <SPCE> = 65; <CAPS> = 66;
    <RCTL> = 105; <RALT> = 108; <LWIN> = 133; <RWIN> = 134;
    indicator 1 = "Caps Lock";
};
xkb_types "complete" {
    virtual_modifiers NumLock;
    type "ONE_LEVEL" {
        modifiers= none;
        level_name[Level1]= "Any";
    };
    type "TWO_LEVEL" {
        modifiers= Shift;
        map[Shift]= Level2;
        level_name[Level1]= "Base";
        level_name[Level2]= "Shift";
    };
    type "ALPHABETIC" {
        modifiers= Shift+Lock;
        map[Shift]= Level2;
        map[Lock]= Level2;
        level_name[Level1]= "Base";
        level_name[Level2]= "Caps";
    };
};
xkb_compatibility "complete" {
    interpret.useModMapMods= AnyLevel;
    interpret Shift_L+AnyOf(all) { action= SetMods(modifiers=Shift,clearLocks); };
    interpret Control_L+AnyOf(all) { action= SetMods(modifiers=Control,clearLocks); };
};
xkb_symbols "us" {
    key <ESC> { [ Escape ] };
    key <AE01> { [ 1, exclam ] }; key <AE02> { [ 2, at ] }; key <AE03> { [ 3, numbersign ] };
    key <AE04> { [ 4, dollar ] }; key <AE05> { [ 5, percent ] }; key <AE06> { [ 6, asciicircum ] };
    key <AE07> { [ 7, ampersand ] }; key <AE08> { [ 8, asterisk ] }; key <AE09> { [ 9, parenleft ] };
    key <AE10> { [ 0, parenright ] }; key <AE11> { [ minus, underscore ] }; key <AE12> { [ equal, plus ] };
    key <BKSP> { [ BackSpace ] }; key <TAB> { [ Tab ] };
    key <AD01> { [ q, Q ] }; key <AD02> { [ w, W ] }; key <AD03> { [ e, E ] }; key <AD04> { [ r, R ] };
    key <AD05> { [ t, T ] }; key <AD06> { [ y, Y ] }; key <AD07> { [ u, U ] }; key <AD08> { [ i, I ] };
    key <AD09> { [ o, O ] }; key <AD10> { [ p, P ] }; key <AD11> { [ bracketleft, braceleft ] };
    key <AD12> { [ bracketright, braceright ] }; key <RTRN> { [ Return ] };
    key <LCTL> { [ Control_L ] };
    key <AC01> { [ a, A ] }; key <AC02> { [ s, S ] }; key <AC03> { [ d, D ] }; key <AC04> { [ f, F ] };
    key <AC05> { [ g, G ] }; key <AC06> { [ h, H ] }; key <AC07> { [ j, J ] }; key <AC08> { [ k, K ] };
    key <AC09> { [ l, L ] }; key <AC10> { [ semicolon, colon ] }; key <AC11> { [ apostrophe, quotedbl ] };
    key <TLDE> { [ grave, asciitilde ] }; key <LFSH> { [ Shift_L ] }; key <BKSL> { [ backslash, bar ] };
    key <AB01> { [ z, Z ] }; key <AB02> { [ x, X ] }; key <AB03> { [ c, C ] }; key <AB04> { [ v, V ] };
    key <AB05> { [ b, B ] }; key <AB06> { [ n, N ] }; key <AB07> { [ m, M ] };
    key <AB08> { [ comma, less ] }; key <AB09> { [ period, greater ] }; key <AB10> { [ slash, question ] };
    key <RTSH> { [ Shift_R ] }; key <LALT> { [ Alt_L ] }; key <SPCE> { [ space ] }; key <CAPS> { [ Caps_Lock ] };
    key <RCTL> { [ Control_R ] }; key <RALT> { [ Alt_R ] }; key <LWIN> { [ Super_L ] }; key <RWIN> { [ Super_R ] };
    modifier_map Shift { <LFSH>, <RTSH> };
    modifier_map Lock { <CAPS> };
    modifier_map Control { <LCTL>, <RCTL> };
    modifier_map Mod1 { <LALT>, <RALT> };
    modifier_map Mod4 { <LWIN>, <RWIN> };
};
};
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    #[ignore = "requires active Wayland compositor (Hyprland) session"]
    fn wayland_virtual_pointer_moves_cursor_live() {
        let handle = spawn_virtual_input().expect("virtual input handle");
        std::thread::sleep(std::time::Duration::from_millis(150));

        let read_pos = || -> (i32, i32) {
            let out = Command::new("hyprctl").arg("cursorpos").output().unwrap();
            let s = String::from_utf8_lossy(&out.stdout);
            let mut parts = s.trim().split(',');
            let x: i32 = parts.next().unwrap().trim().parse().unwrap();
            let y: i32 = parts.next().unwrap().trim().parse().unwrap();
            (x, y)
        };

        let (x0, y0) = read_pos();
        handle
            .send_pointer(PointerEvent {
                kind: PointerEventKind::MoveRel as i32,
                dx: 30.0,
                dy: 20.0,
                button: 0,
                pressed: false,
                delta: 0.0,
            })
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(80));
        let (x1, y1) = read_pos();
        handle
            .send_pointer(PointerEvent {
                kind: PointerEventKind::MoveRel as i32,
                dx: -30.0,
                dy: -20.0,
                button: 0,
                pressed: false,
                delta: 0.0,
            })
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(80));
        assert!(
            x1 != x0 || y1 != y0,
            "expected Hyprland cursor to move from ({x0},{y0}), got ({x1},{y1})"
        );
    }
}
