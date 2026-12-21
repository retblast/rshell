# Session appearance

`rshell` consumes `org.meniscus.Appearance1` on the session bus. `rcomp`
publishes the interface at `/org/meniscus/Appearance1` using the schema
defined in `meniscus-core` (`meniscus_core::appearance`).

```sh
gdbus call --session --dest org.meniscus.Appearance1 \
  --object-path /org/meniscus/Appearance1 --method org.meniscus.Appearance1.GetSnapshot
```

`GetSnapshot` returns a JSON string matching `AppearanceSnapshot`:
`version`, `generation`, optional `accent`, `reducedMotion`, `highContrast`,
`reducedTransparency`, and `powerSaver`. The `Changed` signal emits the same
JSON payload when the snapshot changes.

`rshell` subscribes to `Changed` before calling `GetSnapshot`, passes each
snapshot through `AppearanceState::apply` to reject stale generations or
unsupported schema versions, and applies accepted snapshots to `Tokens`.
When `org.meniscus.Appearance1` is unavailable, `rshell` keeps its local
defaults and last valid snapshot.

`rshell` no longer exports `org.rshell.Appearance1` or the
`org.freedesktop.impl.portal.Settings` accent backend.
