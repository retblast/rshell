# Unified Authentication Prompt

`rshell` provides a unified authentication prompt anchored to the center of the top bar for:

- **Polkit authorization** (`org.freedesktop.PolicyKit1.AuthenticationAgent` on D-Bus)
- **SSH passphrase requests** (`SSH_ASKPASS` helper over the `rshell` Unix command socket)

## HTML Mock

The Meniscus HTML mock lives at:

- `docs/design/meniscus/auth-prompt-preview.html`

Open it in a browser to preview Polkit and SSH Askpass modes, invalid password feedback, queued request badges, locked deferral, reduced transparency, high contrast, and reduced motion.

## Enabling as the Session Polkit Agent

In `rcomp`'s NixOS module, disable `polkit-kde-agent-1` so `rshell` owns the `org.freedesktop.PolicyKit1.AuthenticationAgent` registration:

```nix
programs.rcomp.enablePolkitAgent = false;
```

Only one Polkit authentication agent should run per user session.

## Configuring `SSH_ASKPASS`

Point `SSH_ASKPASS` at the `rshell` askpass helper command and set `SSH_ASKPASS_REQUIRE` so `ssh` invokes it even when a TTY is not attached (or always):

```sh
export SSH_ASKPASS="rshell-ssh-askpass"
export SSH_ASKPASS_REQUIRE="prefer"
```

When using a direct flag on `rshell`:

```sh
export SSH_ASKPASS="rshell --ssh-askpass"
export SSH_ASKPASS_REQUIRE="prefer"
```

On submit, the helper prints the secret to `stdout` and exits `0`. On cancel, timeout, or disconnect, it exits with a non-zero status and prints nothing.

## Security Boundaries

- Secrets stay strictly inside the agent/askpass <-> `rshell` boundary.
- Secrets are redacted in `Debug` output and never logged or sent through compositor IPC or snapshots.
- Secret buffers are zeroed on `Drop`.
- Prompts are deferred while the session is locked and are not displayed on the lock screen.
