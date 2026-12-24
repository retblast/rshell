# rshell repository instructions

This repository inherits the shared R-suite engineering guide from `retblast/meniscus` on `main` (Rust, Nix, PR stack review, SemVer/release checks, HTML-mock-first, and verification rules). Meniscus design language, tokens, materials, controls, and motion are owned by the `retblast/meniscus` repository/library. For HTML mocks, reuse the shared kit in `../meniscus/docs/mocks/kit/` (see `../meniscus/docs/mocks/kit/README.md`) instead of rebuilding control styles from scratch. Local instructions below extend or override the shared guide for `rshell`.

<!-- rsuite-agent-layers:start -->
## Agent knowledge layers

This guide is one layer of the R-suite instructions. Load the layers in this
order. A later layer adds local rules and overrides an earlier layer only where
it says so.

1. **Shared R-suite guide** — `retblast/meniscus` `AGENTS.md` on `main`. It
   applies to Meniscus and every R-suite application.
2. **Shared topic notes** — `retblast/meniscus` `agents/*.md` on `main`. Read
   `agents/README.md` for the index, then load the notes for the current task.
3. **Repository guide** — `AGENTS.md` in the current repository. It holds entry
   points, local rules, and overrides.
4. **Repository topic notes** — `agents/*.md` in the current repository. Read
   `agents/README.md` for the index, then load the notes for the current task.
5. **Project documents** — `PLAN.md`, `STATUS.md`, `docs/`, and ADRs remain
   canonical for their subjects.

Read shared layers from the `main` branch of `retblast/meniscus`. Use a sibling
checkout at `../meniscus` when it is on `main`. Otherwise read the file from
GitHub `main`:
`https://raw.githubusercontent.com/retblast/meniscus/main/AGENTS.md` and
`https://raw.githubusercontent.com/retblast/meniscus/main/agents/<name>.md`.
Do not use a feature-branch copy or a vendored copy, and do not copy shared
text into another repository.

Shared files can change during a session when `main` moves. Re-read a shared
file when the task touches its topic. Reloading mid-session is safe and
expected.

To add knowledge, put a Markdown file in `agents/` and list it in
`agents/README.md`. Keep the guidance agnostic to the coding tool and model.
<!-- rsuite-agent-layers:end -->

## Start here

These instructions apply across coding tools and models. Use the same acceptance criteria for every model. The sections below give the detailed rules.

1. Run `git rev-parse --show-toplevel`, `git status --short --branch`, `git rev-parse HEAD` and `git worktree list`. Match the task to its branch and worktree. Check local edits before writing. A running binary, a package pin and the current checkout can all differ.
2. Identify the requested outcome, constraints and one observable check for each behaviour. For a bug, trace one input from its source through state to the visible result. Locate the nearest existing test before editing.
3. Read the relevant sections below and inspect the actual files. Use targeted searches and line ranges. If a path or API is missing, find its current definition. Do not invent a replacement based on a previous session.
4. Make one coherent change at a time. Check the diff and run the smallest relevant test first. Preserve unrelated edits and public behaviour. Follow the release rules once per pull request.
5. Run the verification gates below on the combined tree. Report changed behaviour, evidence, failures and remaining gaps. Distinguish implemented, tested, pushed, merged and running.

### Find the right layer

| Task | Start with | Verify |
| --- | --- | --- |
| Compositor events | `src/services/hyprland.rs`, `src/services/state_sync.rs`, `src/domain.rs` | Startup, duplicate events, reconnects and output changes |
| Service integration | Owning worker in `src/services/` and its consumer in `src/ui/shell/` | Pending, success, unavailable, cancellation and stale replies |
| Appearance or input | Meniscus, HIG, `src/theme/` and the shared control builder | Keyboard, pointer, reduced motion, contrast and native captures |
| Panel flow | Panel view, shell routing and `src/ui/scenario_tests/` | Open, focus, act, dismiss, reopen and failure |
| CLI or socket | `src/cli/`, `src/services/command_server.rs` and shell command handlers | Arguments, replies, exit codes and isolated runtime |

### Parallel work and handoff

- When parallel work is available and authorized, give each worker a distinct responsibility and file set. Useful roles include UI, service behaviour, performance and regression testing. A single agent can perform the same passes in sequence.
- Agree on interfaces first. One integrator owns shared files, manifests, lockfiles and version changes. Workers report changed paths, tests and open questions. Review their actual diffs before integration.
- Use repository commands when a tool has no dedicated skill interface. Read the verification recipe directly. If a required tool, permission or fixture is missing, record the gap and complete independent checks. Never use the owner's desktop as a fallback.
- Before changing models or losing context, leave a short handoff in the conversation. Record the worktree, branch, HEAD, goal, constraints, changed files, verified results, active job handles and next step. Keep secrets and private configuration out of logs and commits.
- On resumption, verify the handoff against current files and live job status. Poll a running build instead of starting a duplicate. Check exit codes and test totals. A test filter that ran zero tests gives no evidence.

### Review a pull request stack

Compare each head with its declared base. Record dependencies, versions and open review threads. Check the combined behaviour at the tip as well. When authorized to merge, land dependencies first. Check the next base, head and CI after each change. Stop on unexpected commits or conflicts and inspect the new diff. Verify the resulting tree on the destination branch.

## Versions and releases

rshell follows Semantic Versioning 2.0.0 (<https://semver.org>) to the letter.

- A **release** is each change that lands on `main`: a merged pull request or a direct commit, documentation included. Every release carries a new version, so set the version once per pull request, not once per commit.
- rshell's **public API** is:
  - the command line: its subcommands, flags, exit codes, and the output of `rshell ping`, `rshell settings`, and `rshell launcher`
  - the command socket protocol
  - the configuration file format
  - the user-facing features: panels, settings, and integrations
- Pick the increment by the release's largest change to the public API:
  - A **breaking change** removes or changes something in the public API. While the major number is 0, it increments the minor number. From `1.0.0` on, it increments the major number. Lower numbers reset to 0.
  - A **feature** adds a panel, setting, flag, config key, or integration without breaking anything, or deprecates part of the public API. It increments the minor number and resets the patch number.
  - Everything else increments the patch number: a bug fix, a refinement of an existing feature, an internal change, or documentation. For example, `0.2.9` becomes `0.2.10`.
- rshell stays on `0.y.z` until the owner-session acceptance in `STATUS.md` (S12) passes. Then `1.0.0` declares the public API stable.
- Change the version only in the `[package]` table of `Cargo.toml`. `flake.nix` reads it from there. `cargo update -p rshell --offline` updates `Cargo.lock`, and builds with `--locked` fail while it is stale.
- Each release gets the tag `vX.Y.Z` and a GitHub Release page. `scripts/release` creates both, and the `release` CI job runs it after every push to `main`.

## Rust conventions

- Write new and rewritten Rust code in the rust10x style. Before you write error types, module layout, tests, or constructors, read the matching guide in <https://github.com/rust10x/rust10x/tree/main/pack/guide/base>: `best-practices-error.md`, `best-practices-code-structure.md`, `best-practices-test.md`, or `best-practices-general.md`.
- The whole codebase is moving to rust10x, one rule per pull request (`docs/adr/0001-rust10x-for-all-code.md`). Until a rule's restyle has landed, match the style around code you only touch lightly, so each restyle stays in its own pull request.
- rshell departs from rust10x in one place. An error's `Display` prints its readable message, such as the `Custom` string, instead of `{self:?}`, because Diagnostics and other panels show error text to the user.

## Design language

- Meniscus design language, tokens, materials, controls, and motion are handled by the `retblast/meniscus` repository/library. Make Meniscus changes there rather than duplicating them in `rshell`.
- Before you change how a surface looks or moves, read `meniscus-design-language.md` in `retblast/meniscus`. Section 1 decides which material an element gets, sections 2 to 5 hold the material, shape, droplet, colour, and type values, and section 6 holds the motion tokens.
- Section 7.1 holds rshell's own rules for the bar, dock, OSD, notifications, panels, workspace drag pane, and greeter. `src/theme/` re-exports the Meniscus values and controls as the `Tokens` views draw with, and `docs/tokens.md` documents `tokens.toml` and the appearance settings that override them. `meniscus-ui` holds the icons, fonts, controls, rows, calendar, and overlay presenters, and `meniscus-client` reads the live desktop appearance. rshell keeps only the `tokens.toml` path in `src/services/shell_config.rs` and its layer-surface hosts.
- Before you change how something opens, closes, takes focus, gives feedback, or is worded, read `docs/design/rshell-hig.md`. Its Rules bind. Its Proposals do not bind until the owner adopts them.

## Verify behavior in the real shell

- `.claude/skills/verify-rshell/` drives the built shell inside a disposable, off-screen nested Hyprland, and any agent can use it. Read its `SKILL.md`, run `.claude/skills/verify-rshell/bin/verify-rshell launch`, and follow `features/README.md` for the feature you are proving. Prove changes there, never in the owner's own session.

## Rules and what enforces them

Run `scripts/check` before you commit. CI runs the same script on every pull request and push to `main`.

Read [agents/rules.md](agents/rules.md) before changing code. It lists each rule and what enforces it.
