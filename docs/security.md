# Security Model

This document describes the threat model, security guarantees, and audit guidance for Devcontainer Bridge (`dbr`).

## Threat Model

### What we protect against

- **Network exposure of forwarded ports.** Forwarded service listeners bind to loopback only (`127.0.0.1` / `[::1]`). Control and data listeners may bind to all interfaces when Docker is detected.
- **Arbitrary command execution from containers.** The host daemon accepts a fixed set of protocol messages. A container cannot instruct the host to run arbitrary commands. Host-side actions include managing loopback port forwards, opening validated URLs, and opt-in authenticated clipboard image reads.
- **URL-based attacks.** Only `http://` and `https://` URLs are accepted. Schemes like `file://`, `javascript:`, and `ftp://` are rejected. URLs are length-capped and rate-limited.
- **Resource exhaustion.** Control messages are capped at 64 KB. Per-container forward limits (128), total container limits (64), and rate limiting on URL opens (5/sec) prevent a runaway or malicious container from overwhelming the host.
- **Protocol abuse.** Malformed JSON, oversized messages, and unexpected message types are handled gracefully without crashing.
- **Unauthenticated control requests.** With authentication enabled, a client that can reach the control port cannot register, list or remove forwards, open URLs, or stop the daemon without the token. `Ping` is the only request answered without one.

### What is out of scope

- **Malicious code on the host.** If an attacker has code execution on the host, they can already access anything on loopback. `dbr` does not make this worse.
- **Container-to-container isolation.** Containers are isolated by Docker networking. `dbr` does not create cross-container communication paths.
- **Encrypted transport.** Control and data channels use plaintext TCP and may bind to all host interfaces when Docker is detected. Keep those ports within a trusted network; a token does not prevent eavesdropping.
- **Running without authentication.** `--no-auth` disables every token check, so any client able to reach the control port can register, list or remove forwards, open validated URLs, and stop the daemon. It is intended only for local development and testing.
- **Processes running as the host user.** They can read the token file and connect to the open socket. This is the same boundary as malicious code on the host.

## Two-Tier Binding Model

`dbr` uses a two-tier binding model that balances container reachability with host security:

### Tier 1: Control and Data ports (container-reachable)

| Listener | Default bind | Port | Source |
|----------|-------------|------|--------|
| Control channel | auto-detected | 19285 | `src/control.rs` |
| Data channel | auto-detected | 19286 | `src/host/mod.rs` |

The bind address for control and data ports is **auto-detected** at startup:

1. **`--bind-addr` explicitly set** -- uses the specified address, no auto-detection.
2. **`--no-docker-detect` flag set** -- binds to `127.0.0.1`, no auto-detection.
3. **Docker detected** (via `docker info`) -- binds to `0.0.0.0` (all interfaces) so containers can reach the host via Docker Desktop's gateway IP (`host.docker.internal`).
4. **No Docker detected** -- binds to `127.0.0.1` (loopback only).

This auto-detection means the daemon only exposes ports on all interfaces when Docker is actually running, minimizing unnecessary network exposure. Binding to `0.0.0.0` is **required** for Docker Desktop on macOS, where containers reach the host via a gateway IP (`host.docker.internal` resolves to an address like `192.168.65.254`), not via `127.0.0.1`.

When bound to `0.0.0.0`, keep the control and data ports within a trusted
network. The implementation also limits exposure in these ways:

- The control protocol is designed for **untrusted clients**: all messages are validated, bounded (64 KB), and parsed strictly. Unknown message types, oversized fields, and malformed JSON are rejected.
- **Resource limits** prevent abuse: max 64 containers, max 128 forwards per container, max 1024 pending connections, 5 URL opens/sec rate limit.
- **Limited host actions** are exposed: managing loopback port forwards, opening validated HTTP/HTTPS URLs, and reading clipboard images when the authenticated clipboard feature is enabled.
- The `--bind-addr` and `--no-docker-detect` flags allow explicit control over the bind address.

### Tier 2: Forwarded ports (loopback-only)

| Listener | Bind address | Port | Source |
|----------|-------------|------|--------|
| Forwarded ports | `[::1]` then `127.0.0.1` | per-port | `src/host/listener.rs:48-62` |

Forwarded ports **always** bind to loopback only (`[::1]` with `127.0.0.1` fallback), regardless of the `--bind-addr` setting. These ports expose container services to the host user and must never be network-accessible.

### Configuring the bind address

Use `--bind-addr` or `--no-docker-detect` to control which interfaces the control and data ports listen on:

```bash
# Default: auto-detect (0.0.0.0 if Docker running, 127.0.0.1 otherwise)
dbr host-daemon

# Explicit bind address (overrides auto-detection)
dbr host-daemon --bind-addr 0.0.0.0

# Restrict to loopback only (skip Docker detection)
dbr host-daemon --no-docker-detect

# Restrict to loopback only (explicit)
dbr host-daemon --bind-addr 127.0.0.1
```

### Why this model is sufficient

The two-tier approach follows established patterns:

- **Docker Desktop** — publishes container ports to `localhost` only, but its own API socket listens on all interfaces within the VM
- **kubectl port-forward** — binds to `127.0.0.1` by default for user-facing ports
- **SSH local forwarding (`-L`)** — binds to loopback by default, but `GatewayPorts` allows binding to all interfaces when needed

On a typical developer workstation, the control and data ports accept only the `dbr` protocol (not arbitrary user traffic), making network exposure low-risk. Forwarded ports, which expose actual container services, remain loopback-only.

## Token Authentication

Every request on the control port that acts on the daemon requires a
shared-secret token: container registration, shutdown, and the one-shot
status (`ListRequest`), `Unforward`, and `OpenUrl` requests sent by the CLI.
`Ping` needs no token, so `dbr ensure` can check health without one.

One-shot requests have required the token since **v0.6.0**. Earlier hosts
served them to any client that could reach the control port.

### Token lifecycle

1. **Generation** — On first run, `dbr ensure` (or `dbr host-daemon`) generates a random 64-character hex token using the OS CSPRNG (`getrandom`).
2. **Storage** — The token is written to `~/.config/dbr/auth-token` with file mode `0600` (owner read/write only).
3. **Validation** — The host daemon compares the `auth_token` carried by a request against its own token in constant time. A mismatch on `Register` results in `RegisterAck{success: false}`, on `OpenUrl` in `OpenUrlAck{success: false}`, and on `ListRequest`, `Unforward`, or `Shutdown` in the connection being closed without an answer.

### Token resolution chain

Both daemons and CLI commands resolve the token using the same precedence:

| Priority | Source |
|----------|--------|
| 1 | `--auth-token <TOKEN>` CLI flag |
| 2 | `--auth-token-file <PATH>` CLI flag |
| 3 | `DCBRIDGE_AUTH_TOKEN` environment variable |
| 4 | `DCBRIDGE_AUTH_TOKEN_FILE` environment variable |
| 5 | Default file: `~/.config/dbr/auth-token` |

The container daemon and the CLI commands (`open`, `status`, `forward`,
`unforward`, `stop`, `paste`) also check `/run/secrets/dbr-auth-token` before
the default file when no explicit source is configured.

### Disabling authentication

Pass `--no-auth` to `dbr host-daemon` or `dbr ensure` to accept every request regardless of token. This is intended for local development and testing only.

### Devcontainer feature integration

The devcontainer feature's entrypoint starts the container daemon; the daemon reads the token. If the host token file is also available at the container's default path, no additional token configuration is needed. The feature itself does not mount or copy that file.

`dbr open` and `dbr-open` send the token too, and they run as whichever user
invokes them. That user must be able to read the token: a token file mounted
`0600` and owned by a different user serves the container daemon but not a
developer's shell. An environment variable reaches every process.

For containers without a shared home directory, pass the token via environment variable:

```bash
# In devcontainer.json or docker-compose.yml
"containerEnv": {
  "DCBRIDGE_AUTH_TOKEN": "${localEnv:DCBRIDGE_AUTH_TOKEN}"
}
```

## Open Socket Security

The host daemon listens on a Unix socket at `~/.config/dbr/open.sock`
(`--open-socket` overrides the path). It exists so that URL opens can be
authorized by file permissions instead of the token.

- **Permissions are the authentication.** The socket is mode `0600` in the
  `0700` config directory, so only the host user can connect. No token is
  read from requests on it.
- **Only `OpenUrl` is served.** Any other message, including `Register`,
  `ListRequest`, and `Shutdown` carrying a valid token, closes the connection
  without an answer. URL validation and the 5/sec rate limit apply as on the
  control port.
- **It is meant to be forwarded.** `ssh -R` can expose it on a machine the user
  logs in to. That machine can then open `http`/`https` URLs in the host
  browser and do nothing else; it never holds the token. Its root user can use
  the forwarded socket. See [remote-hosts.md](remote-hosts.md).
- **Lifecycle.** A socket file left by a daemon that did not exit cleanly is
  replaced at startup; a socket another running daemon is serving is left
  alone. The file is removed on shutdown. If the socket cannot be bound the
  daemon logs a warning and runs without it.
- **Custom paths.** The mode is set immediately after the bind, so a path
  outside an owner-only directory is governed by the process umask for that
  moment. Keep the socket in a directory only the host user can enter.

## Clipboard Read Security

Host clipboard reads are disabled by default. The host must opt in with
`[clipboard] enabled = true` or `host-daemon --allow-clipboard`, and the
request on the data port must carry the host token. Clipboard access cannot be
enabled together with `--no-auth`. An authorized client can read a supported
image, including the contents of PNG/JPEG files currently copied in macOS
Finder, without a separate host prompt. Transfers use plaintext TCP; see the
[clipboard guide](clipboard.md) for transfer limits and retained-file behavior.

## Unix Socket Forwarding Security

Unix socket forwarding bridges host-side sockets into containers. Several controls limit the attack surface.

### Path allowlist

Only sockets matching the configured `watch_paths` glob patterns are forwarded. The default configuration has an empty `watch_paths` list, meaning **no sockets are forwarded unless explicitly configured**.

### Symlink protection

The socket scanner uses `lstat` (`symlink_metadata` in Rust) and never follows symlinks. A symlink pointing to a socket outside the watch path is ignored. This prevents symlink-based path traversal attacks.

### Path length limit

Socket paths are limited to 108 characters (the Unix `sun_path` limit). Paths exceeding this are rejected.

### Mirror socket permissions

Container-side mirror sockets are created with file mode `0600` (owner read/write only). Other users in the container cannot connect to forwarded sockets.

### Resource limits

| Limit | Default | Configurable |
|-------|---------|-------------|
| Max forwarded sockets | 16 | `max_socket_forwards` in config TOML |
| Scan interval | 2000ms | `scan_interval_ms` in config TOML |
| Socket path length | 108 chars | No (Unix kernel limit) |

## URL Validation

When a container sends an `OpenUrl` message, the host daemon validates the URL before passing it to `open` (macOS) or `xdg-open` (Linux).

### Validation rules

1. **Scheme whitelist:** Only `http://` and `https://` are accepted (case-insensitive on both the container client and host daemon). Other schemes are rejected.
2. **Length cap:** URLs longer than 2048 characters are rejected.
3. **Control character rejection:** URLs containing ASCII control characters (newlines, null bytes, tabs, etc.) are rejected. This prevents log injection and argument confusion.
4. **Rate limiting:** A sliding window allows at most 5 URL opens per second. Excess requests are rejected with `BrowserError::RateLimited`.

### Command injection prevention

The URL is passed as a single argument to the browser command, without a shell, so shell metacharacters in the URL cannot cause command injection. See `src/host/browser.rs`.

### Port rewriting

When a container port is forwarded to a different host port (due to conflicts), `localhost:PORT`, `127.0.0.1:PORT`, and `[::1]:PORT` in URLs are rewritten to use the correct host port. External hostnames are not modified.

## Control Channel Hardening

### Message size limits

Every control message is bounded to **64 KB** (`MAX_MESSAGE_SIZE` in `src/control.rs`). The `read_message` function uses a bounded read strategy, preventing memory exhaustion from a peer that sends data without a newline terminator.

### Protocol strictness

- Messages must be valid JSON matching a known `Message` variant (internally tagged with `"type"`).
- Unknown `"type"` values are deserialization errors.
- Unknown fields within a known message type are deserialization errors (`deny_unknown_fields` is enforced on the `Message` enum and `ForwardInfo`).
- Missing required fields are deserialization errors.
- Port values (`u16`) that are negative or exceed 65535 are rejected by serde deserialization.
- A reverse data connection starts with a bounded `ConnectReady` message, then switches to raw proxying. One-shot clipboard connections use a bounded `ClipboardRead` request and response headers before image bytes.

### Field length limits

- `container_id` and `hostname` in `Register` messages are limited to 256 characters. Oversized identifiers are rejected with `RegisterAck{success: false}`.
- `conn_id` values in `ConnectReady` and `ConnectFailed` are limited to 128 characters. Oversized values are silently dropped.

### Connection limits

| Limit | Value | Location |
|-------|-------|----------|
| Max containers | 64 | `src/host/mod.rs` |
| Max forwards per container | 128 | `src/host/mod.rs` |
| Max pending connections | 1024 | `src/host/proxy.rs` |
| Control message size | 64 KB | `src/control.rs` |
| Container ID / hostname length | 256 chars | `src/host/mod.rs` |
| Connection ID length | 128 chars | `src/host/mod.rs` |
| URL length | 2048 chars | `src/protocol.rs` |
| URL open rate | 5/sec | `src/host/browser.rs` |
| ConnectRequest timeout | 10 sec | `src/host/proxy.rs` |
| Heartbeat interval | 30 sec | `src/host/mod.rs` |
| Unanswered pings allowed | 3 (disconnect when exceeded) | `src/host/mod.rs` |
| Max forwarded sockets | 16 | `config.toml` `[socket_forwarding]` |
| Socket path length | 108 chars | Unix `sun_path` limit |

### Heartbeat and dead connection detection

The host daemon sends `Ping` messages every 30 seconds on each container's control connection. If the unanswered-ping count exceeds 3, the container is considered dead and all its forwards are torn down. This prevents leaked listeners from accumulating when containers crash without a clean disconnect.

## No Elevated Privileges

Neither daemon requires root or elevated privileges:

- **Container daemon** reads `/proc/net/tcp` and `/proc/net/tcp6`, which are world-readable in Linux.
- **Container daemon** binds no ports — it only initiates outbound TCP connections.
- **Host daemon** uses unprivileged control and data ports (19285 and 19286 by default). It attempts to bind each forwarded service's port; binding a privileged port depends on the host user's OS permissions.
- **No Docker socket access.** The container daemon does not need `/var/run/docker.sock`. It communicates with the host daemon over TCP only.

## Auditability

All security-relevant events are logged with structured fields:

- Container registration and disconnection (with container ID and hostname)
- Port forward and unforward (with container ID, port, process name, PID)
- URL opens (with original and rewritten URL)
- Port conflicts and alternative port assignment
- Rate limit rejections
- Heartbeat timeouts
- Connection errors

### JSON log format

For integration with SIEM or log aggregation tools, use `--log-format json`:

```
dbr host-daemon --log-format json --log-file /var/log/dbr.json
```

Each log line is a JSON object with `timestamp`, `level`, `target`, `message`, and structured fields.

### Log levels

| Level | What is logged |
|-------|---------------|
| `error` | Unrecoverable failures (bind errors, internal errors) |
| `warn` | Rejected operations (rate limits, invalid URLs, oversized messages) |
| `info` | Normal operations (register, forward, unforward, URL open, disconnect) |
| `debug` | Connection-level details (accept, bridge, heartbeat) |
| `trace` | Raw protocol messages (for debugging) |

## Configuration Hardening

The TOML config file parser (`~/.config/dbr/config.toml`) uses `deny_unknown_fields` to reject unrecognized field names. This prevents silent misconfiguration from typos — a field like `contrl_port` (misspelled) will cause an error instead of being silently ignored with the default value taking effect.

## Supply Chain Security

- **Static binaries:** Release binaries are statically linked (musl on Linux), with no runtime dependencies.
- **SHA256 checksums:** Every release publishes checksums alongside the binaries for verification.
- **No unsafe code:** The project targets zero `unsafe` blocks. All memory safety is enforced by the Rust compiler.
- **Dependency auditing:** CI runs `rustsec/audit-check` to detect known Rust dependency vulnerabilities.

### Minimal dependency tree

The project uses a focused set of well-maintained crates:

| Crate | Purpose |
|-------|---------|
| `tokio` | Async runtime |
| `serde` + `serde_json` | Protocol serialization |
| `clap` | CLI parsing |
| `tracing` + `tracing-subscriber` | Structured logging |
| `thiserror` | Error types |
| `uuid` | Connection ID generation |
| `getrandom` | Cryptographic random token generation |
| `glob` | Unix socket path pattern matching |

## Verification Commands

### Verify binding addresses

After starting the host daemon, confirm the two-tier binding model:

**macOS:**
```bash
# Show all dbr listeners
lsof -iTCP -sTCP:LISTEN -P -n | grep dbr
```

**Linux:**
```bash
# Show all listeners bound by the dbr process
ss -tlnp | grep dbr
```

Expected output:
- **Control port (19285)** and **data port (19286)** should be on `*:PORT` or `0.0.0.0:PORT` (when Docker detected or `--bind-addr 0.0.0.0` used) or `127.0.0.1:PORT` (when no Docker detected, `--no-docker-detect` used, or `--bind-addr 127.0.0.1` used).
- **Forwarded ports** should always show `127.0.0.1:PORT` or `[::1]:PORT`. If you see `0.0.0.0` on a forwarded port, something is wrong.

### Verify no Docker socket access

```bash
# Inside the container — should NOT be present
ls -la /var/run/docker.sock
# Expected: No such file or directory
```

### Verify no unsafe code

```bash
# From the project root
cargo geiger
# Or search manually:
grep -r "unsafe" src/ --include="*.rs"
```

### Audit dependencies

```bash
cargo audit
cargo deny check
```

### Verify message size enforcement

```bash
# Send an oversized message to the control port — should be rejected
python3 -c "import socket; s=socket.socket(); s.connect(('127.0.0.1',19285)); s.send(b'x'*70000+b'\n'); print(s.recv(1024))"
```

The daemon should handle this gracefully without crashing or allocating excessive memory.

Documentation update written by Codex; exact model unavailable. One-shot authentication and open socket sections written by Claude (claude-fable-5-2).
