# Unified Authentication Prompt

`rshell` provides a unified authentication prompt for:

- **Polkit authorization** (`org.freedesktop.PolicyKit1.AuthenticationAgent` on the system bus, backed by `polkit-agent-helper-1`)
- **SSH passphrase requests** (`rshell --ssh-askpass [prompt]` over the local command socket)
- **GPG and SSH key signing** (`rshell --pinentry` speaking the Assuan pinentry protocol for `gpg-agent`)

## Enabling as the Session Polkit Agent

Disable any competing Polkit agent in your session config so `rshell` can register `/org/rshell/PolicyKit1/AuthenticationAgent`:

```nix
programs.rcomp.enablePolkitAgent = false;
```

Only one Polkit authentication agent should run per user session. `rshell` approves a request only when `polkit-agent-helper-1` reports `SUCCESS`. If the helper binary is missing or the system bus is unavailable, `rshell` logs a warning and denies requests without crashing the shell.

## Configuring `SSH_ASKPASS`

Use the lightweight `rshell-ssh-askpass` helper (from the `rshell-pinentry` package, which links only `std`, `serde`, and `serde_json` without GPUI/Vulkan/Wayland/D-Bus):

```sh
export SSH_ASKPASS="rshell-ssh-askpass"
export SSH_ASKPASS_REQUIRE="prefer"
```

The built-in `rshell --ssh-askpass` flag also works directly.

On submit, the helper prints the passphrase to stdout and exits `0`. On cancel, timeout, or shutdown, it prints nothing and exits `1`.

## Configuring GPG and SSH Key Signing (`rshell-pinentry`)

Point `pinentry-program` in `~/.gnupg/gpg-agent.conf` at the standalone `rshell-pinentry` binary:

```text
pinentry-program /path/to/rshell-pinentry
enable-ssh-support
```

Reload `gpg-agent` with `gpgconf --kill gpg-agent`. Both GPG commit/tag signing and `gpg-agent`-backed SSH signing route through the unified prompt.

## Home Manager Module

This flake exports `homeManagerModules.default` to install the lightweight helper package and configure both `gpg-agent` and `SSH_ASKPASS`:

```nix
{
  imports = [ inputs.rshell.homeManagerModules.default ];

  programs.rshell.authPrompt.enable = true;
}
```

Both `pinentry.enable` and `sshAskpass.enable` default to `true`.

## Security Boundaries

- Secrets are wrapped in `Secret` with redacted `Debug` output and volatile zeroing on drop.
- The local UI input buffer is zeroed on backspace, submit, cancel, and drop.
- Prompts are deferred while the session is locked (`AuthPromptQueue::set_locked`).
- Secrets are never logged or sent over compositor IPC or snapshots.
