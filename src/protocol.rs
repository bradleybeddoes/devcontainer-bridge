//! Protocol message types for the devcontainer-bridge control channel.
//!
//! All messages are serialized as JSON lines (newline-delimited JSON) and
//! tagged with a `"type"` field for discrimination.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Image representation requested from the host clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardFormat {
    /// Prefer PNG, falling back to JPEG when PNG is unavailable.
    Auto,
    /// PNG image data.
    Png,
    /// JPEG image data.
    Jpeg,
}

/// Clipboard credential whose debug representation never exposes the token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClipboardToken(pub String);

impl std::fmt::Debug for ClipboardToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Errors that can occur during protocol message handling.
#[derive(Debug, Error)]
pub enum ProtocolError {
    /// Failed to serialize a message to JSON.
    #[error("failed to serialize message: {0}")]
    Serialization(#[from] serde_json::Error),

    /// Message exceeds the maximum allowed size.
    #[error("message exceeds maximum size of {max} bytes (got {actual})")]
    MessageTooLarge {
        /// Maximum allowed size in bytes.
        max: usize,
        /// Actual size in bytes.
        actual: usize,
    },
}

/// Maximum allowed URL length in characters for [`Message::OpenUrl`].
pub const MAX_URL_LENGTH: usize = 2048;

/// Maximum allowed socket path length in characters.
pub const MAX_SOCKET_PATH_LENGTH: usize = 4096;

/// Errors from URL validation for [`Message::OpenUrl`].
#[derive(Debug, Error)]
pub enum UrlValidationError {
    /// The URL is empty.
    #[error("URL is empty")]
    Empty,

    /// The URL scheme is not `http://` or `https://`.
    #[error("invalid URL scheme: only http:// and https:// are allowed")]
    InvalidScheme,

    /// The URL exceeds [`MAX_URL_LENGTH`] characters.
    #[error("URL too long: {len} chars exceeds {max} char limit")]
    TooLong {
        /// Actual length of the URL.
        len: usize,
        /// Maximum allowed length.
        max: usize,
    },

    /// The URL contains ASCII control characters.
    #[error("URL contains invalid characters (control characters are not allowed)")]
    InvalidCharacters,
}

/// Validate that a URL is safe for the [`Message::OpenUrl`] protocol.
///
/// Checks that the URL is non-empty, uses `http://` or `https://`,
/// does not exceed [`MAX_URL_LENGTH`], and contains no ASCII control
/// characters.
///
/// # Errors
///
/// Returns [`UrlValidationError`] describing the first violated constraint.
pub fn validate_open_url(url: &str) -> Result<(), UrlValidationError> {
    if url.is_empty() {
        return Err(UrlValidationError::Empty);
    }

    if url.len() > MAX_URL_LENGTH {
        return Err(UrlValidationError::TooLong {
            len: url.len(),
            max: MAX_URL_LENGTH,
        });
    }

    if url.chars().any(|c| c.is_ascii_control()) {
        return Err(UrlValidationError::InvalidCharacters);
    }

    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(UrlValidationError::InvalidScheme);
    }

    Ok(())
}

/// Transport protocol for a forwarded port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Protocol {
    /// TCP protocol (the only supported protocol in v1).
    Tcp,
}

/// Information about a single active port forward, used in [`Message::ListResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForwardInfo {
    /// The container that owns this forward.
    pub container_id: String,
    /// Human-readable hostname of the container.
    pub hostname: String,
    /// The port being forwarded inside the container.
    pub port: u16,
    /// The port bound on the host.
    pub host_port: u16,
    /// The transport protocol.
    pub protocol: Protocol,
    /// Name of the process listening on the port, if known.
    pub process_name: Option<String>,
    /// PID of the process listening on the port, if known.
    pub pid: Option<u32>,
    /// Unix epoch seconds when the forward was established.
    pub since: String,
}

/// Information about an active Unix socket forward, used in [`Message::ListResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocketForwardInfo {
    /// Unique identifier for this socket forward.
    pub socket_id: String,
    /// Absolute path on the host.
    pub host_path: String,
    /// Path inside the container.
    pub container_path: String,
}

/// A control channel message exchanged between host and container daemons.
///
/// Messages are serialized as JSON with an internally-tagged `"type"` field.
///
/// # Examples
///
/// ```
/// use dbr::protocol::Message;
///
/// let msg = Message::Ping;
/// let json = serde_json::to_string(&msg).unwrap();
/// assert_eq!(json, r#"{"type":"Ping"}"#);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum Message {
    /// One-shot authenticated clipboard request on the data port.
    ClipboardRead {
        /// Desired image representation.
        format: ClipboardFormat,
        /// Host authentication token; clipboard reads require authentication.
        auth_token: ClipboardToken,
    },

    /// Announces that `count` `ClipboardReady` responses follow on this connection.
    ///
    /// Sent only for multi-image transfers so single-image responses stay
    /// readable by clients that predate batch support.
    ClipboardBatchReady {
        /// Number of images that follow.
        count: u32,
    },

    /// Clipboard response header followed immediately by exactly `size` raw bytes.
    ClipboardReady {
        /// Actual representation; never `auto`.
        format: ClipboardFormat,
        /// Length of the image in bytes.
        size: u64,
    },

    /// Clipboard request failed; no image bytes follow.
    ClipboardError {
        /// Human-readable reason, without clipboard contents or credentials.
        error: String,
    },
    /// Container registers itself with the host daemon.
    Register {
        /// Unique identifier for the container.
        container_id: String,
        /// Human-readable hostname.
        hostname: String,
        /// Authentication token. Empty string when no token is provided
        /// (e.g., old clients that predate authentication support).
        #[serde(default)]
        auth_token: String,
    },

    /// Host acknowledges a container registration.
    RegisterAck {
        /// Whether the registration succeeded.
        success: bool,
    },

    /// Container requests a port to be forwarded to the host.
    Forward {
        /// The port to forward.
        port: u16,
        /// The transport protocol.
        protocol: Protocol,
        /// Name of the process listening on the port, if known.
        process_name: Option<String>,
        /// PID of the listening process, if known.
        pid: Option<u32>,
    },

    /// Host acknowledges a forward request.
    ForwardAck {
        /// The container port that was requested.
        port: u16,
        /// Whether the forward succeeded.
        success: bool,
        /// The actual port bound on the host (may differ if there was a conflict).
        host_port: u16,
    },

    /// Requests removal of a port forward.
    ///
    /// Sent by a registered container for its own forward, or as a one-shot
    /// first message by `dbr unforward`.
    Unforward {
        /// The port to stop forwarding.
        port: u16,
        /// Authentication token. Required on a one-shot request unless the
        /// daemon runs with `--no-auth`; unused on a registered connection.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        auth_token: String,
    },

    /// Host asks the container to open a reverse data connection for a client.
    ConnectRequest {
        /// The container port the client wants to reach.
        port: u16,
        /// Unique identifier for this connection (UUID format).
        conn_id: String,
    },

    /// Container signals that a reverse data connection is ready.
    ///
    /// Sent on the **data channel** (port 19286), not the control channel.
    ConnectReady {
        /// The connection identifier matching the original [`Message::ConnectRequest`].
        conn_id: String,
    },

    /// Container reports that it could not fulfil a connect request.
    ConnectFailed {
        /// The connection identifier matching the original [`Message::ConnectRequest`].
        conn_id: String,
        /// Human-readable error description.
        error: String,
    },

    /// Asks the host to open a URL in the host browser.
    ///
    /// Sent by a registered container, or as a one-shot first message by
    /// `dbr open`.
    OpenUrl {
        /// The URL to open (must be http:// or https://).
        url: String,
        /// Authentication token. Required on a one-shot request over TCP
        /// unless the daemon runs with `--no-auth`; unused on a registered
        /// connection and on the open socket.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        auth_token: String,
    },

    /// Host acknowledges a URL open request.
    OpenUrlAck {
        /// Whether the URL was successfully opened.
        success: bool,
    },

    /// Keepalive ping (either direction).
    Ping,

    /// Keepalive pong response (either direction).
    Pong,

    /// CLI requests a list of all active forwards.
    ListRequest {
        /// Authentication token. Required unless the daemon runs with `--no-auth`.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        auth_token: String,
    },

    /// Host responds with all active forwards.
    ListResponse {
        /// All currently active port forwards across all containers.
        forwards: Vec<ForwardInfo>,
        /// All currently active Unix socket forwards.
        ///
        /// Defaults to empty for backwards compatibility with older hosts
        /// that do not include this field.
        #[serde(default)]
        socket_forwards: Vec<SocketForwardInfo>,
    },

    /// Host tells a container to create a mirror of a host-side Unix socket.
    ///
    /// The container should create a `UnixListener` at `container_path` and
    /// forward connections back to the host via `SocketConnectRequest`.
    #[cfg(unix)]
    SocketForward {
        /// Unique identifier for this socket forward.
        socket_id: String,
        /// Absolute path of the socket on the host.
        host_path: String,
        /// Absolute path where the mirror socket should be created in the container.
        container_path: String,
    },

    /// Host tells a container that a previously forwarded socket is gone.
    ///
    /// The container should stop listening and remove the mirror socket file.
    #[cfg(unix)]
    SocketUnforward {
        /// The socket forward identifier from the original [`Message::SocketForward`].
        socket_id: String,
    },

    /// Container tells the host that a client connected to a mirror socket.
    ///
    /// The host should connect to the original Unix socket and prepare for
    /// a reverse data connection (reuses `ConnectReady`/`ConnectFailed` on
    /// the data channel, keyed by `conn_id`).
    #[cfg(unix)]
    SocketConnectRequest {
        /// The socket forward identifier.
        socket_id: String,
        /// Unique connection identifier (UUID).
        conn_id: String,
    },

    /// Request the host daemon to shut down gracefully.
    ///
    /// Sent as the first (and only) message on a control connection.
    /// Requires a valid auth token unless the daemon is running with `--no-auth`.
    Shutdown {
        /// Authentication token. Validated against the host's token.
        #[serde(default)]
        auth_token: String,
    },
}

/// Serialize a message to a JSON string (without trailing newline).
///
/// # Errors
///
/// Returns [`ProtocolError::Serialization`] if the message cannot be serialized.
pub fn serialize_message(msg: &Message) -> Result<String, ProtocolError> {
    serde_json::to_string(msg).map_err(ProtocolError::Serialization)
}

/// Deserialize a message from a JSON string.
///
/// # Errors
///
/// Returns [`ProtocolError::Serialization`] if the string is not valid JSON
/// or does not match any known message type.
pub fn deserialize_message(s: &str) -> Result<Message, ProtocolError> {
    serde_json::from_str(s).map_err(ProtocolError::Serialization)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_messages_roundtrip_without_debug_token_disclosure() {
        let messages = [
            Message::ClipboardRead {
                format: ClipboardFormat::Auto,
                auth_token: ClipboardToken("secret-token".into()),
            },
            Message::ClipboardBatchReady { count: 3 },
            Message::ClipboardReady {
                format: ClipboardFormat::Png,
                size: 100_000,
            },
            Message::ClipboardReady {
                format: ClipboardFormat::Jpeg,
                size: 200_000,
            },
            Message::ClipboardError {
                error: "clipboard sharing is disabled".into(),
            },
        ];
        for message in messages {
            assert!(!format!("{message:?}").contains("secret-token"));
            let encoded = serialize_message(&message).unwrap();
            assert_eq!(deserialize_message(&encoded).unwrap(), message);
        }
    }

    #[test]
    fn roundtrip_register() {
        let msg = Message::Register {
            container_id: "abc123".into(),
            hostname: "dev".into(),
            auth_token: "a".repeat(64),
        };
        let json = serialize_message(&msg).unwrap();
        assert!(json.contains(r#""type":"Register""#));
        assert!(json.contains(r#""container_id":"abc123""#));
        assert!(json.contains(r#""auth_token""#));
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_register_empty_token() {
        let msg = Message::Register {
            container_id: "abc123".into(),
            hostname: "dev".into(),
            auth_token: String::new(),
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn register_without_auth_token_deserializes_with_default() {
        // Simulates an old client that doesn't send auth_token
        let json = r#"{"type":"Register","container_id":"old","hostname":"legacy"}"#;
        let msg = deserialize_message(json).unwrap();
        match msg {
            Message::Register {
                container_id,
                hostname,
                auth_token,
            } => {
                assert_eq!(container_id, "old");
                assert_eq!(hostname, "legacy");
                assert_eq!(auth_token, ""); // default empty string
            }
            _ => panic!("expected Register"),
        }
    }

    #[test]
    fn roundtrip_register_ack() {
        let msg = Message::RegisterAck { success: true };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_forward() {
        let msg = Message::Forward {
            port: 8080,
            protocol: Protocol::Tcp,
            process_name: Some("node".into()),
            pid: Some(1234),
        };
        let json = serialize_message(&msg).unwrap();
        assert!(json.contains(r#""type":"Forward""#));
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_forward_no_optional_fields() {
        let msg = Message::Forward {
            port: 3000,
            protocol: Protocol::Tcp,
            process_name: None,
            pid: None,
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_forward_ack() {
        let msg = Message::ForwardAck {
            port: 8080,
            success: true,
            host_port: 8081,
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_unforward() {
        let msg = Message::Unforward {
            port: 8080,
            auth_token: String::new(),
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn one_shot_token_is_carried_only_when_set() {
        // A registered container sends these without a token, and a host that
        // predates the field rejects it as unknown, so empty must mean absent.
        for (with_token, without_token, bare_json) in [
            (
                Message::Unforward {
                    port: 8080,
                    auth_token: "a".repeat(64),
                },
                Message::Unforward {
                    port: 8080,
                    auth_token: String::new(),
                },
                r#"{"type":"Unforward","port":8080}"#,
            ),
            (
                Message::OpenUrl {
                    url: "https://example.com".into(),
                    auth_token: "a".repeat(64),
                },
                Message::OpenUrl {
                    url: "https://example.com".into(),
                    auth_token: String::new(),
                },
                r#"{"type":"OpenUrl","url":"https://example.com"}"#,
            ),
            (
                Message::ListRequest {
                    auth_token: "a".repeat(64),
                },
                Message::ListRequest {
                    auth_token: String::new(),
                },
                r#"{"type":"ListRequest"}"#,
            ),
        ] {
            let json = serialize_message(&with_token).unwrap();
            assert!(json.contains(r#""auth_token""#), "{json}");
            assert_eq!(deserialize_message(&json).unwrap(), with_token);

            assert_eq!(serialize_message(&without_token).unwrap(), bare_json);
            assert_eq!(deserialize_message(bare_json).unwrap(), without_token);
        }
    }

    #[test]
    fn roundtrip_connect_request() {
        let msg = Message::ConnectRequest {
            port: 8080,
            conn_id: "uuid-1234".into(),
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_connect_ready() {
        let msg = Message::ConnectReady {
            conn_id: "uuid-1234".into(),
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_connect_failed() {
        let msg = Message::ConnectFailed {
            conn_id: "uuid-1234".into(),
            error: "connection refused".into(),
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_open_url() {
        let msg = Message::OpenUrl {
            url: "http://localhost:8080/auth/callback".into(),
            auth_token: String::new(),
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_open_url_ack() {
        let msg = Message::OpenUrlAck { success: true };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_ping_pong() {
        for msg in [Message::Ping, Message::Pong] {
            let json = serialize_message(&msg).unwrap();
            let decoded = deserialize_message(&json).unwrap();
            assert_eq!(msg, decoded);
        }
    }

    #[test]
    fn roundtrip_list_request() {
        let msg = Message::ListRequest {
            auth_token: String::new(),
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_list_response() {
        let msg = Message::ListResponse {
            forwards: vec![ForwardInfo {
                container_id: "abc123".into(),
                hostname: "dev".into(),
                port: 8080,
                host_port: 8080,
                protocol: Protocol::Tcp,
                process_name: Some("node".into()),
                pid: Some(1234),
                since: "2026-01-01T00:00:00Z".into(),
            }],
            socket_forwards: vec![],
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_list_response_with_socket_forwards() {
        let msg = Message::ListResponse {
            forwards: vec![],
            socket_forwards: vec![SocketForwardInfo {
                socket_id: "sock-abc".into(),
                host_path: "/tmp/host/test.sock".into(),
                container_path: "/run/host-sockets/test.sock".into(),
            }],
        };
        let json = serialize_message(&msg).unwrap();
        assert!(json.contains(r#""socket_forwards""#));
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn list_response_without_socket_forwards_field_deserializes_with_empty_vec() {
        // Backwards compatibility: an old host that only sends `forwards`
        // should deserialize with an empty `socket_forwards`.
        let json = r#"{"type":"ListResponse","forwards":[]}"#;
        let msg = deserialize_message(json).unwrap();
        match msg {
            Message::ListResponse {
                forwards,
                socket_forwards,
            } => {
                assert!(forwards.is_empty());
                assert!(
                    socket_forwards.is_empty(),
                    "socket_forwards should default to empty vec"
                );
            }
            _ => panic!("expected ListResponse"),
        }
    }

    #[test]
    fn list_response_empty_forwards() {
        let msg = Message::ListResponse {
            forwards: vec![],
            socket_forwards: vec![],
        };
        let json = serialize_message(&msg).unwrap();
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn tagged_format_is_correct() {
        let json = serialize_message(&Message::Ping).unwrap();
        assert_eq!(json, r#"{"type":"Ping"}"#);

        let json = serialize_message(&Message::Pong).unwrap();
        assert_eq!(json, r#"{"type":"Pong"}"#);
    }

    #[test]
    fn unknown_type_returns_error() {
        let result = deserialize_message(r#"{"type":"Unknown"}"#);
        assert!(result.is_err());
    }

    #[test]
    fn invalid_json_returns_error() {
        let result = deserialize_message("not json");
        assert!(result.is_err());
    }

    #[test]
    fn missing_type_field_returns_error() {
        let result = deserialize_message(r#"{"port": 8080}"#);
        assert!(result.is_err());
    }

    #[test]
    fn unknown_fields_rejected() {
        // With deny_unknown_fields, extra fields in a known message type
        // should cause a deserialization error.
        let result = deserialize_message(
            r#"{"type":"Forward","port":8080,"protocol":"Tcp","process_name":null,"pid":null,"extra_field":"bad"}"#,
        );
        assert!(result.is_err(), "unknown fields should be rejected");
    }

    #[test]
    fn negative_port_rejected() {
        // u16 cannot be negative — serde should reject this
        let result = deserialize_message(
            r#"{"type":"Forward","port":-1,"protocol":"Tcp","process_name":null,"pid":null}"#,
        );
        assert!(result.is_err(), "negative port should be rejected");
    }

    #[test]
    fn oversized_port_rejected() {
        // Port > 65535 should not fit in u16
        let result = deserialize_message(
            r#"{"type":"Forward","port":70000,"protocol":"Tcp","process_name":null,"pid":null}"#,
        );
        assert!(result.is_err(), "port > 65535 should be rejected");
    }

    // --- validate_open_url tests ---

    #[test]
    fn validate_http_url() {
        assert!(validate_open_url("http://localhost:8080/path").is_ok());
    }

    #[test]
    fn validate_https_url() {
        assert!(validate_open_url("https://example.com/auth/callback").is_ok());
    }

    #[test]
    fn validate_case_insensitive_scheme() {
        assert!(validate_open_url("HTTP://localhost:8080").is_ok());
        assert!(validate_open_url("Https://example.com").is_ok());
        assert!(validate_open_url("hTtP://example.com/path").is_ok());
    }

    #[test]
    fn validate_rejects_empty() {
        assert!(matches!(
            validate_open_url(""),
            Err(UrlValidationError::Empty)
        ));
    }

    #[test]
    fn validate_rejects_ftp() {
        assert!(matches!(
            validate_open_url("ftp://example.com/file"),
            Err(UrlValidationError::InvalidScheme)
        ));
    }

    #[test]
    fn validate_rejects_file() {
        assert!(matches!(
            validate_open_url("file:///etc/passwd"),
            Err(UrlValidationError::InvalidScheme)
        ));
    }

    #[test]
    fn validate_rejects_javascript() {
        assert!(matches!(
            validate_open_url("javascript:alert(1)"),
            Err(UrlValidationError::InvalidScheme)
        ));
    }

    #[test]
    fn validate_rejects_control_characters() {
        assert!(matches!(
            validate_open_url("http://example.com/path\nHeader: injected"),
            Err(UrlValidationError::InvalidCharacters)
        ));
        assert!(matches!(
            validate_open_url("http://example.com/\0null"),
            Err(UrlValidationError::InvalidCharacters)
        ));
    }

    #[test]
    fn validate_rejects_too_long() {
        let long_url = format!("http://example.com/{}", "a".repeat(MAX_URL_LENGTH));
        assert!(matches!(
            validate_open_url(&long_url),
            Err(UrlValidationError::TooLong { .. })
        ));
    }

    #[test]
    fn validate_accepts_max_length() {
        let url = format!("http://x.co/{}", "a".repeat(MAX_URL_LENGTH - 12));
        assert_eq!(url.len(), MAX_URL_LENGTH);
        assert!(validate_open_url(&url).is_ok());
    }

    // --- Socket forwarding message tests ---

    #[cfg(unix)]
    #[test]
    fn roundtrip_socket_forward() {
        let msg = Message::SocketForward {
            socket_id: "sock-1234".into(),
            host_path: "/tmp/claude-mcp-browser-bridge-user/12345.sock".into(),
            container_path: "/tmp/claude-mcp-browser-bridge-vscode/12345.sock".into(),
        };
        let json = serialize_message(&msg).unwrap();
        assert!(json.contains(r#""type":"SocketForward""#));
        assert!(json.contains(r#""socket_id":"sock-1234""#));
        assert!(json.contains(r#""host_path""#));
        assert!(json.contains(r#""container_path""#));
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[cfg(unix)]
    #[test]
    fn roundtrip_socket_unforward() {
        let msg = Message::SocketUnforward {
            socket_id: "sock-1234".into(),
        };
        let json = serialize_message(&msg).unwrap();
        assert!(json.contains(r#""type":"SocketUnforward""#));
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn roundtrip_shutdown() {
        let msg = Message::Shutdown {
            auth_token: "a".repeat(64),
        };
        let json = serialize_message(&msg).unwrap();
        assert!(json.contains(r#""type":"Shutdown""#));
        assert!(json.contains(r#""auth_token""#));
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn shutdown_without_auth_token_deserializes_with_default() {
        let json = r#"{"type":"Shutdown"}"#;
        let msg = deserialize_message(json).unwrap();
        match msg {
            Message::Shutdown { auth_token } => {
                assert_eq!(auth_token, "");
            }
            _ => panic!("expected Shutdown"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn roundtrip_socket_connect_request() {
        let msg = Message::SocketConnectRequest {
            socket_id: "sock-1234".into(),
            conn_id: "conn-uuid-5678".into(),
        };
        let json = serialize_message(&msg).unwrap();
        assert!(json.contains(r#""type":"SocketConnectRequest""#));
        assert!(json.contains(r#""socket_id":"sock-1234""#));
        assert!(json.contains(r#""conn_id":"conn-uuid-5678""#));
        let decoded = deserialize_message(&json).unwrap();
        assert_eq!(msg, decoded);
    }
}
