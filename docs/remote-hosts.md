# Remote Hosts over SSH

Open a URL from a machine you are logged in to over SSH in the browser on the
desktop you logged in from. This covers a tmux URL picker, and any command
that opens pages through `BROWSER`, on a headless server where there is no
browser to launch.

It opens the page and nothing more. A sign-in that finishes by redirecting the
browser to a `localhost` port needs that port forwarded as well: see
[Limits](#limits).

Requires `dbr` **v0.6.0** or later on both machines.

## How it works

1. The host daemon on your desktop listens on an **open socket** at
   `~/.config/dbr/open.sock`. It is mode `0600`, answers `OpenUrl` and nothing
   else, and needs no token.
2. `ssh` forwards a socket on the remote machine to it.
3. `dbr open` on the remote machine sends the URL through that socket.

The remote machine never holds your token and cannot reach the rest of the
control protocol: it cannot list or remove forwards, register as a container,
read the clipboard or stop the daemon.

## Setup

### 1. Desktop: forward the socket

Add a forward to the host's entry in `~/.ssh/config` on the desktop. Use
absolute paths on both sides:

```
Host devbox
  RemoteForward /home/you/.config/dbr/desktop-open.sock /Users/you/.config/dbr/open.sock
```

The remote directory must exist before you connect. Keep it owner-only:

```bash
ssh devbox 'mkdir -p -m 700 ~/.config/dbr'
```

Name the remote socket something other than `open.sock` if the remote machine
runs its own host daemon, which binds that name.

The host daemon must be running on the desktop when a URL is sent. `dbr ensure`
starts it.

### 2. Remote machine: point `dbr` at the socket

```bash
export DCBRIDGE_OPEN_SOCKET="$HOME/.config/dbr/desktop-open.sock"
export BROWSER=dbr-open
```

`scripts/install.sh` creates the `dbr-open` hardlink next to `dbr`. Verify with:

```bash
dbr open https://example.com
```

### tmux URL pickers

Commands that tmux runs for a key binding do not inherit your shell's
environment, so name the socket with the flag instead. For
[tmux-fzf-url](https://github.com/wfxr/tmux-fzf-url):

```
set -g @fzf-url-open "dbr open --open-socket /home/you/.config/dbr/desktop-open.sock"
```

## Reconnecting

`sshd` leaves the remote socket file behind when a connection ends and will not
bind over an existing file, so the next login gets no forward. There are two
ways to handle it.

**On the server.** `sshd_config(5)` documents `StreamLocalBindUnlink yes`, which
removes an existing socket file before binding a forwarded one. It needs
administrator access to the remote machine. This has not been tested with `dbr`.

**On the client.** Remove the file before each interactive login. This replaces
the `RemoteForward` line from step 1, and needs an OpenSSH client whose
`ssh_config(5)` supports `Match sessiontype`:

```
Match originalhost devbox sessiontype shell exec "dbr ensure >/dev/null 2>&1; ssh devbox 'rm -f /home/you/.config/dbr/desktop-open.sock'"
  RemoteForward /home/you/.config/dbr/desktop-open.sock /Users/you/.config/dbr/open.sock
```

The block also starts the host daemon, and limits the forward to interactive
logins so that `scp`, `git` and one-off `ssh devbox <command>` sessions do not
take the socket over. It costs one extra SSH connection per login.

Either way the most recent login owns the socket. When it ends, earlier
sessions to the same machine have no forward until they reconnect.

## What the remote machine can do

- **Open `http://` and `https://` URLs in your desktop browser**, at most five a
  second. Anyone who can act as you on the remote machine can do this,
  including its root user.
- **Nothing else.** Every other request on the open socket is closed without an
  answer.

Other accounts on the remote machine cannot connect. `sshd` creates the
forwarded socket with mode `0600` by default (`StreamLocalBindMask 0177`).

## Limits

- **`localhost` URLs open against the desktop's `localhost`.** If the service
  listens on the remote machine, forward its port as well (`ssh -L`). The host
  daemon's port rewriting applies to container forwards only.
- **Sign-ins that redirect to `localhost` do not complete on their own.** Many
  command-line OAuth clients listen on a `localhost` port on the remote machine
  and wait for the browser to be redirected there. The desktop browser follows
  that redirect to the desktop's own `localhost`, so the client never hears
  back unless the port is forwarded (`ssh -L`). A flow that only needs a page
  opened, such as a device-code sign-in, has no such redirect.
- **Containers on the remote machine are not covered.** Their `dbr open` goes to
  the remote machine's own host daemon, which has no browser.
- **A dead forward takes 15 seconds to report.** A socket whose SSH connection
  has dropped without closing still accepts connections and never answers.

## Troubleshooting

| `dbr open` reports | Meaning |
|--------------------|---------|
| `No such file or directory` | The forward was not established. Check that the remote directory exists and run `ssh -v` to see whether the remote forward succeeded. |
| `Connection refused` | A socket file left by an earlier connection. See [Reconnecting](#reconnecting). |
| `timed out waiting for an answer` | The forwarding connection has died. Reconnect. |
| `host daemon did not open the URL` | The daemon was reached and refused: the URL is not `http`/`https`, the rate limit was hit, or the browser failed to start. See `~/.config/dbr/daemon.log` on the desktop. |

See [security.md](security.md#open-socket-security) for the trust model.

Written by Claude (claude-fable-5-2).
