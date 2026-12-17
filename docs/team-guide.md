# Team Adoption Guide

This guide covers how to introduce Devcontainer Bridge (`dbr`) to a team that
uses shared `devcontainer.json` files, where some developers use VS Code and
others use the devcontainer CLI with terminal workflows.

---

## Adding the Devcontainer Feature

Add the `dbr` feature to your shared `devcontainer.json`:

```jsonc
{
  "features": {
    "ghcr.io/bradleybeddoes/devcontainer-bridge/dbr:latest": {}
  }
}
```

This installs the following inside the container:

- `/usr/local/bin/dbr` -- the main binary
- `/usr/local/bin/dbr-open` -- a hardlink used for browser integration

The feature declares an `entrypoint` that starts the container daemon
on every container start.

The feature does not:

- Set any user environment variables (terminal developers set `BROWSER=dbr-open`
  in their personal dotfiles)
- Listen on any ports (the container daemon only initiates outbound connections)
- Interfere with VS Code's port forwarding

---

## Impact on VS Code Users

VS Code has its own built-in port forwarding and browser opening. The `dbr`
feature still starts a container daemon in the background. Its port forwarding
uses separate host listeners, and browser integration requires a developer to
set `BROWSER=dbr-open` in their shell.

Specifically:

- **No required VS Code changes** -- the container daemon runs in the
  background and initiates outbound TCP connections to the host. It binds no
  TCP ports in the container. A configured socket forward creates a local
  mirror Unix socket.
- **Separate port forwarding** -- VS Code uses its own tunnel; `dbr` creates
  host loopback listeners for detected container ports. Both can expose a
  service, and `dbr` selects another host port if its preferred port is busy.
- **No environment changes from the feature** -- It does not set `BROWSER` or
  other user variables. Developers can set `BROWSER=dbr-open` in their own
  shell profiles if they want browser opening.
- **Background connection** -- The container daemon starts at container boot.
  If no host daemon is running, it reconnects with exponential backoff.
- **No network changes** -- The feature does not modify Docker networking,
  published ports, or `forwardPorts` in `devcontainer.json`.

VS Code developers do not need to configure `BROWSER` or start the host daemon
to use VS Code's own forwarding.

---

## How Terminal Developers Activate It

Terminal developers who use the devcontainer CLI and tmux add two things to
their personal setup (not shared config):

1. **Shell integration** -- calling `dbr ensure` before `devcontainer up` to
   start the host daemon. See the [CLI Guide](cli-guide.md) for details. The
   container daemon starts automatically via the feature.

2. **Dotfiles** with `export BROWSER=dbr-open` in their shell profile for
   browser integration.

Both are personal -- they live in the developer's dotfiles repo and local shell
configuration, not in any shared project file.

---

## Authentication Setup

`dbr` uses a shared-secret token to authenticate container daemon registrations
and, since v0.6.0, the `dbr open`, `dbr status`, and `dbr unforward` commands.
The token is generated automatically on first run and stored at
`~/.config/dbr/auth-token`.

### Upgrading to v0.6.0

Upgrade each developer's host binary and the binary in the devcontainer
together. Across the version boundary, port forwarding keeps working but
`dbr-open` (and so `BROWSER=dbr-open`), `dbr status`, and `dbr unforward` fail
until both sides match.

`dbr-open` now needs the token, and it runs as the developer's container user
rather than as the container daemon. Check that this user can read the token:
an environment variable always works; a bind-mounted `0600` file works only if
the container user owns it.

### When using the devcontainer feature

If the host token file is available at `~/.config/dbr/auth-token` inside the
container, the daemon reads it automatically. Check your devcontainer's home
mounts; the feature does not copy or mount the token.

### When home directories are not shared

Pass the token via environment variable in `devcontainer.json`:

```jsonc
{
  "containerEnv": {
    "DCBRIDGE_AUTH_TOKEN": "${localEnv:DCBRIDGE_AUTH_TOKEN}"
  }
}
```

Set `DCBRIDGE_AUTH_TOKEN` in the host environment that launches the
devcontainer CLI before building or starting the container. The feature does
not populate this variable for you.

Or share the token file via a bind mount. The token is per-developer (stored in
their home directory), not per-project.

### Disabling authentication

For development environments where security is not a concern:

```bash
dbr ensure --no-auth
```

This starts the host daemon without token validation.

---

## FAQ

### How does authentication work?

Each developer has a unique token at `~/.config/dbr/auth-token`, generated on
first run. The container daemon presents this token when registering with the
host. If the token does not match, the connection is rejected. The token is
personal -- it is not committed to the repository or shared in `devcontainer.json`.

### Can we forward Unix sockets into containers?

Yes. Socket forwarding is an optional feature configured per-developer in
`~/.config/dbr/config.toml`. Add glob patterns for the sockets you want to
forward:

```toml
[socket_forwarding]
watch_paths = ["/tmp/*.sock"]
```

This is personal configuration -- it does not affect shared project files or
other team members.

### Does this conflict with VS Code port forwarding?

No. VS Code uses its own internal mechanism to forward ports (over its Remote
Development tunnel). `dbr` uses a separate TCP control channel on
the host control port (19285 by default). That listener uses `0.0.0.0` when
Docker is detected, or `127.0.0.1` otherwise. The two forwarding mechanisms
are separate.

If both VS Code and `dbr` forward the same container port, each creates its own
path to the service. The feature starts the `dbr` container daemon for VS Code
containers too.

### Does this add latency to container startup?

The feature downloads the binary during `devcontainer build` (cached in the
Docker layer). On each container start, its entrypoint launches the daemon in
the background.

### What if the devcontainer already publishes ports via Docker?

If `devcontainer.json` includes `forwardPorts` or Docker Compose publishes
ports (e.g., `ports: ["8080:8080"]`), `dbr` handles this gracefully:

- `dbr` detects that the host port is already in use and assigns an alternative
  host port automatically.
- `dbr status` shows the mapping so you can see which host port to use.
- The Docker-published port continues to work as before.

This means existing port configurations are not disrupted.

### What if two containers use the same port?

When multiple containers are running and both listen on the same port (e.g.,
port 8080):

- The first container to register gets the matching host port (8080 on host).
- Subsequent containers are assigned the next available port (e.g., 8081).
- `dbr status` shows all mappings clearly.

### Can I use a different control port?

Yes. If port 19285 conflicts with something in your environment:

```bash
# Host side
dbr ensure --control-port 19300 --data-port 19301

# Container side (via environment variable)
export DCBRIDGE_HOST_PORT=19300
```

### Do I need to modify Docker networking?

No. All `dbr` connections are initiated from the container to the host (via
`host.docker.internal`), which works out of the box with Docker Desktop and
Docker Engine 20.10+. No additional Docker networking configuration is needed.

### Is this secure?

Forwarded service ports bind to loopback. The control and data ports bind to
`0.0.0.0` when Docker is detected so containers can reach the host. Container
registration, CLI requests, and opt-in clipboard reads require a token; only a
health-check ping does not. Keep these ports on a trusted network. See
[security.md](security.md) for the threat model and limits.

### What happens if a developer removes the feature?

The next rebuild no longer installs or starts `dbr`. Terminal developers who
still need the bridge must install and start the container daemon another way.
VS Code's built-in forwarding does not depend on it.

### What container images does it support?

`dbr` is a static binary with no runtime dependencies. It works in any Linux
container, including minimal images like `alpine`, `debian-slim`, and
`ubuntu`. The devcontainer feature provides both `amd64` and `arm64` binaries
and selects the correct one automatically.

Documentation update written by Codex; exact model unavailable. v0.6.0 upgrade notes written by Claude (claude-fable-5-2).
