//! Browser URL opening from inside a devcontainer.
//!
//! Provides [`open_url`], which connects to the host daemon's control channel,
//! sends an [`OpenUrl`](crate::protocol::Message::OpenUrl) message, and waits
//! for an [`OpenUrlAck`](crate::protocol::Message::OpenUrlAck) response.
//!
//! This powers the `dbr open <URL>` subcommand and the `dbr-open` hardlink
//! used as `BROWSER=dbr-open` inside devcontainers.
//!
//! [`open_url_via_socket`] sends the same request through a host daemon's
//! open socket instead, which is how a machine reached over SSH opens URLs on
//! the desktop it was reached from.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use thiserror::Error;
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tracing::info;

use crate::config::Config;
use crate::container::resolve_host_addr;
use crate::control::{self, ControlError};
use crate::protocol::{self, Message};

/// Errors that can occur when opening a URL via the host daemon.
#[derive(Debug, Error)]
pub enum BrowserError {
    /// The URL failed validation (empty, bad scheme, too long, or control chars).
    #[error(transparent)]
    Validation(#[from] protocol::UrlValidationError),

    /// Failed to connect to the host daemon's control channel.
    #[error("could not connect to host daemon at {addr}: {source}. Is the host daemon running?")]
    Connect {
        /// The address we attempted to connect to.
        addr: SocketAddr,
        /// The underlying connection error.
        source: ControlError,
    },

    /// Failed to send the OpenUrl message.
    #[error("failed to send OpenUrl: {0}")]
    Send(ControlError),

    /// Failed to receive a response from the host daemon.
    #[error("failed to receive response: {0}")]
    Recv(ControlError),

    /// The host daemon reported that it did not open the URL.
    #[error(
        "host daemon did not open the URL: it rejected the auth token, hit its rate limit, \
         or could not launch a browser (see the host daemon log)"
    )]
    OpenFailed,

    /// Received an unexpected message type instead of OpenUrlAck.
    #[error("unexpected response from host daemon: {0:?}")]
    UnexpectedResponse(Message),

    /// Failed to resolve the host daemon address.
    #[error("could not resolve host address: {0}")]
    HostResolution(String),

    /// No host daemon answered through the open socket.
    #[error(
        "no host daemon answered through {}: {source}. Is the socket forwarded and the daemon running?",
        path.display()
    )]
    OpenSocket {
        /// The socket path we attempted to use.
        path: PathBuf,
        /// The underlying connection or protocol error.
        source: ControlError,
    },
}

/// How long to wait for an answer through an open socket.
///
/// A socket forwarded over SSH can outlive its connection and then accepts
/// without ever answering. Longer than the host's own browser timeout, so a
/// slow browser is reported by the host rather than cut off here.
const OPEN_SOCKET_TIMEOUT: Duration = Duration::from_secs(15);

/// Open a URL in the host browser by sending it to the host daemon.
///
/// Validates the URL (scheme and length), resolves the host daemon address
/// using the same chain as the container daemon (`host.docker.internal`,
/// gateway IP, etc.), sends [`Message::OpenUrl`], and waits for
/// [`Message::OpenUrlAck`].
///
/// # Arguments
///
/// * `url` — The URL to open (must be `http://` or `https://`, max 2048 chars).
/// * `control_port` — The host daemon's control channel port.
/// * `auth_token` — Authentication token for the control channel. Empty when
///   none is available (the host may be running with `--no-auth`).
///
/// # Errors
///
/// Returns [`BrowserError`] if the URL is invalid, the host daemon is
/// unreachable, or the host daemon fails to open the URL.
pub async fn open_url(url: &str, control_port: u16, auth_token: &str) -> Result<(), BrowserError> {
    protocol::validate_open_url(url)?;

    let config = Config::from_env().map_err(|e| BrowserError::HostResolution(e.to_string()))?;
    let host = resolve_host_addr(&config)
        .await
        .map_err(|e| BrowserError::HostResolution(e.to_string()))?;
    let addr: SocketAddr = format!("{host}:{control_port}")
        .parse()
        .map_err(|e: std::net::AddrParseError| BrowserError::HostResolution(e.to_string()))?;
    let mut conn = control::connect(addr)
        .await
        .map_err(|e| BrowserError::Connect { addr, source: e })?;

    conn.send(&Message::OpenUrl {
        url: url.to_owned(),
        auth_token: auth_token.to_owned(),
    })
    .await
    .map_err(BrowserError::Send)?;

    check_ack(url, conn.recv().await.map_err(BrowserError::Recv)?)
}

/// Open a URL in the host browser through a host daemon's open socket.
///
/// The socket's file permissions authenticate the request, so no token is
/// sent. `socket` is either the daemon's own socket or one forwarded to it.
///
/// # Errors
///
/// Returns [`BrowserError`] if the URL is invalid, no daemon answers through
/// the socket within the timeout, or the host daemon fails to open the URL.
pub async fn open_url_via_socket(url: &str, socket: &Path) -> Result<(), BrowserError> {
    protocol::validate_open_url(url)?;

    let exchange = async {
        let stream = UnixStream::connect(socket).await?;
        let (read_half, mut write_half) = stream.into_split();
        let request = Message::OpenUrl {
            url: url.to_owned(),
            auth_token: String::new(),
        };
        control::write_message(&mut write_half, &request).await?;
        control::read_message(&mut BufReader::new(read_half)).await
    };
    let response = tokio::time::timeout(OPEN_SOCKET_TIMEOUT, exchange)
        .await
        .unwrap_or_else(|_| {
            Err(ControlError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out waiting for an answer",
            )))
        })
        .map_err(|source| BrowserError::OpenSocket {
            path: socket.to_path_buf(),
            source,
        })?;

    check_ack(url, response)
}

/// Turn the host daemon's answer to an `OpenUrl` into a result.
fn check_ack(url: &str, response: Message) -> Result<(), BrowserError> {
    match response {
        Message::OpenUrlAck { success: true } => {
            info!(url, "URL opened successfully on host");
            Ok(())
        }
        Message::OpenUrlAck { success: false } => Err(BrowserError::OpenFailed),
        other => Err(BrowserError::UnexpectedResponse(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn open_url_validates_before_connecting() {
        // Should fail validation without ever trying to connect
        let result = open_url("ftp://bad", 19285, "").await;
        assert!(matches!(result, Err(BrowserError::Validation(_))));

        let result = open_url("", 19285, "").await;
        assert!(matches!(result, Err(BrowserError::Validation(_))));
    }

    #[tokio::test]
    async fn open_url_via_socket_reports_a_missing_socket() {
        let dir = tempfile::tempdir().unwrap();
        let result = open_url_via_socket("https://example.com", &dir.path().join("absent")).await;
        assert!(
            matches!(result, Err(BrowserError::OpenSocket { .. })),
            "expected OpenSocket error, got {result:?}"
        );
    }

    #[tokio::test]
    async fn open_url_connection_refused() {
        // Use a high port unlikely to be in use. Depending on the environment,
        // this may fail with Connect (host resolved but port closed) or
        // HostResolution (host.docker.internal not available).
        let result = open_url("https://example.com", 19199, "").await;
        assert!(
            matches!(
                result,
                Err(BrowserError::Connect { .. }) | Err(BrowserError::HostResolution(_))
            ),
            "expected Connect or HostResolution error, got {result:?}"
        );
    }
}
