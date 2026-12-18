# v0.6.0

A security release with one breaking change. The devcontainer feature is
unchanged.

## One-shot control requests now require the token

`dbr open`, `dbr status`, and `dbr unforward` each send a single request on
the control port without registering first. The host served those requests to
any client that could reach the port, and the port binds to all interfaces
when Docker is detected. Anyone on the same network could open `http`/`https`
pages in your browser, list your forwards, or remove them. The CLI accepted
`--auth-token` for these commands and then did not send it.

The host now rejects all three unless they carry its token, and compares
tokens in constant time. A health-check `Ping` is the only request still
answered without one, so `dbr ensure` works as before.

⚠️ **Upgrade the host binary and the devcontainer binary together.** Across the
version boundary a v0.6.0 host does not serve these commands from an older
client, and an older host does not understand them from a v0.6.0 client. Port
forwarding is unaffected by the mismatch; `BROWSER=dbr-open` is not.

⚠️ **`dbr-open` now needs to read the token.** It runs as the developer's user
inside the container, not as the container daemon. A token passed through
`DCBRIDGE_AUTH_TOKEN` always works. A token file bind-mounted `0600` works only
if that user owns it. The CLI commands now also look for the token at
`/run/secrets/dbr-auth-token`, as the container daemon already did.

## Open URLs from a machine reached over SSH

The host daemon now listens on an owner-only Unix socket at
`~/.config/dbr/open.sock`. It answers `OpenUrl` and nothing else, and file
permissions take the place of the token.

Forward it with `ssh -R` and a headless server can open URLs in your desktop
browser: a link picked in tmux, or any command that opens pages through
`BROWSER`. The server never holds your token and cannot reach the rest of the
control protocol. Point `dbr open` at the forwarded socket with
`--open-socket` or `DCBRIDGE_OPEN_SOCKET`.

This opens the page and nothing more. A sign-in that finishes by redirecting
the browser to a `localhost` port on the server needs that port forwarded too.
See the [remote hosts guide](remote-hosts.md).

# v0.5.1

A fix-only release. No new commands, flags, or configuration, and the wire
protocol is unchanged, so a v0.5.1 host and a v0.5.0 container interoperate in
either direction.

## A container daemon with a rejected token no longer respawns forever

The devcontainer feature's entrypoint restarts the daemon whenever it exits
unexpectedly, but the daemon exits deliberately when the host rejects its
authentication token, because retrying cannot help. The two combined into a
five-second respawn loop that also re-registered with the host on every
attempt. The daemon now signals this as a permanent failure and the supervisor
stops.

⚠️ This one needs **both halves upgraded**: the v0.5.1 binary and devcontainer
feature **0.3.1**. A new binary under the old feature, or the new feature with
an old binary, still loops.

## Idle containers stop burning CPU

The container daemon resolved a process name for every listening port on every
scan, once a second, walking `/proc/{pid}/fd` from the start each time. It only
ever uses the name the first time it forwards a port, so in steady state all of
that work was discarded, and ports owned by another user could never resolve at
all. An idle container with four forwarded ports spent **4.2% of a CPU core**
on it permanently.

Ports whose names are already known, and sockets the daemon has no permission
to inspect, are now skipped before any walk happens. Measured floor is roughly
a 140x reduction. Port detection is unchanged and still runs every second.

## A slow browser no longer blocks port forwarding

Handling `OpenUrl` held the browser lock for as long as the browser process
ran. Forward, unforward and container cleanup take that same lock, so one slow
`open` or `xdg-open` stalled port forwarding for every connected container,
with no bound on the wait. The lock is now released before the browser runs,
the wait is capped at ten seconds, and a browser that outlasts the cap is
terminated instead of being left running.

## Upgrade

Install the v0.5.1 host binary and update the devcontainer feature, then
rebuild the container:

```bash
curl -fsSL https://github.com/bradleybeddoes/devcontainer-bridge/releases/download/v0.5.1/install.sh | DBR_VERSION=v0.5.1 bash
```

Feature references pinned to `dbr:0` or `dbr:latest` pick up **0.3.1** on the
next rebuild with no edit. A reference pinned to an exact feature version needs
updating to `0.3.1`.

Written by Claude (claude-opus-5). v0.6.0 notes written by Claude (claude-fable-5-2).
