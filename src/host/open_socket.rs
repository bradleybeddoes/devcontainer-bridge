//! Owner-only Unix socket that accepts `OpenUrl` and nothing else.
//!
//! File permissions authenticate the peer, so no token is involved. The
//! socket is deliberately narrow: it can be forwarded to a machine the user
//! logs in to (`ssh -R`) without handing that machine the rest of the control
//! protocol or the token.

use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tokio::io::BufReader;
use tokio::net::{UnixListener, UnixStream};
use tracing::{info, warn};

use super::{DaemonContext, FIRST_MSG_TIMEOUT};
use crate::control::{self, ControlError};
use crate::protocol::Message;

/// A bound open socket. The socket file is removed when this is dropped.
pub(super) struct OpenSocket {
    listener: UnixListener,
    path: PathBuf,
}

impl OpenSocket {
    /// Bind the open socket at `path`, or return `None` (after logging why)
    /// when it cannot be served. The daemon runs without it in that case.
    pub(super) async fn bind(path: &Path) -> Option<Self> {
        if UnixStream::connect(path).await.is_ok() {
            warn!(path = %path.display(), "open socket belongs to another running daemon, not serving it");
            return None;
        }
        match Self::bind_unserved(path) {
            Ok(socket) => {
                info!(path = %path.display(), "open socket bound");
                Some(socket)
            }
            Err(e) => {
                warn!(path = %path.display(), error = %e, "could not bind open socket, continuing without it");
                None
            }
        }
    }

    /// Bind at a path nothing is listening on, replacing a socket file left
    /// behind by a daemon that did not exit cleanly.
    ///
    /// The mode is tightened just after the bind, so a path outside an
    /// owner-only directory is briefly governed by the process umask.
    fn bind_unserved(path: &Path) -> io::Result<Self> {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_socket() => std::fs::remove_file(path)?,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "path exists and is not a socket",
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if let Some(parent) = path.parent() {
                    std::fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(parent)?;
                }
            }
            Err(e) => return Err(e),
        }
        let listener = UnixListener::bind(path)?;
        let socket = Self {
            listener,
            path: path.to_path_buf(),
        };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(socket)
    }
}

impl Drop for OpenSocket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Accept the next connection, or wait forever when there is no open socket.
pub(super) async fn accept(socket: Option<&OpenSocket>) -> io::Result<UnixStream> {
    match socket {
        Some(socket) => socket.listener.accept().await.map(|(stream, _)| stream),
        None => std::future::pending().await,
    }
}

/// Serve one connection: a single `OpenUrl`, answered with `OpenUrlAck`.
pub(super) async fn serve(stream: UnixStream, ctx: &DaemonContext) -> Result<(), ControlError> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let first_msg = tokio::time::timeout(FIRST_MSG_TIMEOUT, control::read_message(&mut reader))
        .await
        .map_err(|_| {
            ControlError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "first message timeout",
            ))
        })??;

    match first_msg {
        Message::OpenUrl { url, .. } => {
            let success = ctx.open_url(&url, "open socket").await;
            control::write_message(&mut write_half, &Message::OpenUrlAck { success }).await
        }
        _ => {
            warn!("open socket accepts only OpenUrl, closing connection");
            Ok(())
        }
    }
}
