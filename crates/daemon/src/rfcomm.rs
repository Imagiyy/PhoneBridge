//! BlueZ `org.bluez.Profile1` RFCOMM server and 4 KiB-chunked `AsyncFd` stream.
//!
//! Phase 0e showed that Linux BlueZ RFCOMM sockets stall in `sock_alloc_send_pskb`
//! when fed large contiguous writes, so [`RfcommStream`] caps every write to 4 KiB.

use std::{
    collections::HashMap,
    io,
    os::fd::{AsRawFd, OwnedFd},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use nix::fcntl::{FcntlArg, OFlag, fcntl};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf, unix::AsyncFd},
    sync::mpsc,
};
use tracing::{info, warn};
use zbus::{
    Connection, ObjectPath, OwnedFd as ZbusOwnedFd, OwnedVariant, Proxy, Variant, interface,
};

pub const PHONEBRIDGE_RFCOMM_UUID: &str = "7e3c9f10-4b2a-4d6e-9c1f-2a4b6c8d0e1f";
const RFCOMM_PROFILE_PATH: &str = "/com/phonebridge/rfcomm_profile";
const RFCOMM_WRITE_CHUNK: usize = 4096;

/// Non-blocking BlueZ RFCOMM stream wrapping an `OwnedFd` with 4 KiB write chunking.
pub struct RfcommStream {
    inner: AsyncFd<OwnedFd>,
}

impl RfcommStream {
    pub fn from_owned_fd(fd: OwnedFd) -> io::Result<Self> {
        let flags = fcntl(fd.as_raw_fd(), FcntlArg::F_GETFL)
            .map_err(|e| io::Error::from_raw_os_error(e as i32))?;
        let mut oflags = OFlag::from_bits_truncate(flags);
        oflags.insert(OFlag::O_NONBLOCK);
        fcntl(fd.as_raw_fd(), FcntlArg::F_SETFL(oflags))
            .map_err(|e| io::Error::from_raw_os_error(e as i32))?;
        #[allow(deprecated)]
        let inner = AsyncFd::new(fd)?;
        Ok(Self { inner })
    }
}

impl AsyncRead for RfcommStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            let mut guard = match self.inner.poll_read_ready(cx) {
                Poll::Ready(Ok(g)) => g,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            };
            let raw_fd = self.inner.get_ref().as_raw_fd();
            let unfilled = buf.initialize_unfilled();
            match nix::unistd::read(raw_fd, unfilled) {
                Ok(n) => {
                    buf.advance(n);
                    return Poll::Ready(Ok(()));
                }
                Err(nix::errno::Errno::EAGAIN) => {
                    guard.clear_ready();
                    continue;
                }
                Err(e) => return Poll::Ready(Err(io::Error::from_raw_os_error(e as i32))),
            }
        }
    }
}

impl AsyncWrite for RfcommStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let chunk = &buf[..buf.len().min(RFCOMM_WRITE_CHUNK)];
        loop {
            let mut guard = match self.inner.poll_write_ready(cx) {
                Poll::Ready(Ok(g)) => g,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            };
            match nix::unistd::write(self.inner.get_ref(), chunk) {
                Ok(n) => return Poll::Ready(Ok(n)),
                Err(nix::errno::Errno::EAGAIN) => {
                    guard.clear_ready();
                    continue;
                }
                Err(e) => return Poll::Ready(Err(io::Error::from_raw_os_error(e as i32))),
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

struct BluezProfile {
    tx: mpsc::UnboundedSender<RfcommStream>,
}

#[interface(name = "org.bluez.Profile1")]
impl BluezProfile {
    fn release(&self) {
        info!("BlueZ RFCOMM profile released");
    }

    fn new_connection(
        &self,
        device: ObjectPath<'_>,
        fd: ZbusOwnedFd,
        _fd_properties: HashMap<String, OwnedVariant>,
    ) {
        let owned: OwnedFd = fd.into();
        match RfcommStream::from_owned_fd(owned) {
            Ok(stream) => {
                info!(device = %device, "incoming BlueZ RFCOMM connection");
                let _ = self.tx.send(stream);
            }
            Err(err) => {
                warn!(device = %device, "failed wrapping RFCOMM fd: {err}");
            }
        }
    }

    fn request_disconnection(&self, device: ObjectPath<'_>) {
        info!(device = %device, "BlueZ RFCOMM RequestDisconnection");
    }
}

/// Registers PhoneBridge's `org.bluez.Profile1` RFCOMM profile on the system D-Bus
/// and forwards incoming connections to `tx` (retrying if `bluetoothd` restarts).
pub fn spawn_rfcomm_server(
    registered_flag: Arc<AtomicBool>,
) -> mpsc::UnboundedReceiver<RfcommStream> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut was_registered = false;
        loop {
            match run_profile_session(tx.clone(), &registered_flag).await {
                Ok(()) => {}
                Err(err) => {
                    if was_registered {
                        warn!("BlueZ RFCOMM profile loop ended: {err}");
                    } else {
                        info!("BlueZ RFCOMM profile unavailable ({err}); retrying");
                    }
                }
            }
            was_registered = false;
            registered_flag.store(false, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });
    rx
}

async fn run_profile_session(
    tx: mpsc::UnboundedSender<RfcommStream>,
    registered_flag: &AtomicBool,
) -> anyhow::Result<()> {
    let conn = Connection::system().await?;
    conn.object_server()
        .at(RFCOMM_PROFILE_PATH, BluezProfile { tx })
        .await?;

    let proxy = Proxy::new(
        &conn,
        "org.bluez",
        "/org/bluez",
        "org.bluez.ProfileManager1",
    )
    .await?;
    let mut opts: HashMap<&str, Variant<'_>> = HashMap::new();
    opts.insert("Name", Variant::from("PhoneBridge"));
    opts.insert("Role", Variant::from("server"));
    opts.insert("RequireAuthentication", Variant::from(true));
    opts.insert("RequireAuthorization", Variant::from(false));

    let path = ObjectPath::try_from(RFCOMM_PROFILE_PATH)?;
    let _: () = proxy
        .call("RegisterProfile", &(path, PHONEBRIDGE_RFCOMM_UUID, opts))
        .await?;

    registered_flag.store(true, Ordering::Relaxed);
    info!(
        uuid = PHONEBRIDGE_RFCOMM_UUID,
        "registered BlueZ RFCOMM profile"
    );

    // Keep connection alive while bluetoothd owns org.bluez; re-register if it disappears.
    let dbus_proxy = zbus::fdo::DBusProxy::new(&conn).await?;
    let mut stream = dbus_proxy.receive_name_owner_changed().await?;
    use futures_util::StreamExt;
    while let Some(sig) = stream.next().await {
        if let Ok(args) = sig.args()
            && args.name() == "org.bluez"
            && args.new_owner().is_none()
        {
            warn!("org.bluez disappeared from D-Bus; will re-register RFCOMM profile");
            break;
        }
    }
    Ok(())
}
