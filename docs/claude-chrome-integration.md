# Claude Code with Chrome in a devcontainer

Claude Code's Chrome integration is documented by Anthropic at
[Use Claude Code with Chrome](https://code.claude.com/docs/en/chrome). The
current CLI entry point is `claude --chrome`, and `/chrome` shows connection
status and reconnect options. Install and sign in to Claude Code and the
browser extension using that guide first.

`dbr` can forward a host Unix socket into a devcontainer if Claude Code on the
host creates one and the container version can use it. The repository tests
socket forwarding, but does not test Claude Code's Chrome integration. Anthropic's
current guide does not specify a socket path or promise that forwarding one
will connect a container session. Treat the steps below as a way to inspect a
local socket setup, not as a guaranteed Chrome integration recipe.

## Forward a discovered socket

If your host installation creates a socket beneath
`/tmp/claude-mcp-browser-bridge-*/`, add a narrow watch pattern to the host's
`~/.config/dbr/config.toml`:

```toml
[socket_forwarding]
watch_paths = ["/tmp/claude-mcp-browser-bridge-*/*.sock"]
```

Restart the host daemon with `dbr restart` so it loads the new setting. `dbr`
scans matching host sockets, forwards them through its reverse data channel,
and creates mirror sockets in the container. A socket created after Chrome
starts can appear on the next scan; a removed socket is unforwarded.

Check the mapping with `dbr status` on the host. The `Socket Forwards` section
shows the actual host and container paths. If it is empty, check the real socket
path and your `watch_paths` pattern before changing any Claude Code settings.

Inside the container, use the current Claude Code interface:

```sh
claude --chrome
```

Run `/chrome` to inspect the connection and follow Anthropic's troubleshooting
steps if the extension is not detected. Seeing a mirror socket in `dbr status`
proves only that `dbr` forwarded it; it does not prove that the installed Claude
Code version uses that socket. Avoid editing cached feature flags in
`~/.claude.json`: those keys and connection modes are internal and can change
between releases.

Written by Codex; exact model unavailable.
