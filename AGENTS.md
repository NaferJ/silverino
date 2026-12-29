# Silverino

Native desktop chat client for moderators, written in Rust. Kick and Twitch in one fast window, correct 7TV/BTTV/FFZ emotes everywhere.

See `.devin/rules/silverino.md` for complete repository conventions.

## Before starting any task

Read these files at the start of every session:

- `.github/pull_request_template.md`
- `.github/ISSUE_TEMPLATE/feature.md`
- `.github/ISSUE_TEMPLATE/bug.md`
- `.github/ISSUE_TEMPLATE/tooling.md`
- `.devin/rules/silverino.md`
- `AGENTS.md`

Do not invent issue or PR formats. The assistant never commits, pushes, rewrites Git history, or creates pull requests. The repository owner handles those operations.

## Commands

- `cargo build` — build the debug binary
- `cargo run` — run the application
- `cargo test` — run the test suite
- `cargo fmt --check` — verify formatting
- `cargo clippy --all-targets -- -D warnings` — lint
- `cargo build --release` — optimized build

## Code conventions

- English only in code, comments, logs, identifiers, and commit messages.
- No emojis in code, logs, comments, or documentation.
- Idiomatic Rust: errors propagated with context, no `unwrap` in production paths, no unjustified `unsafe`.
- Platform logic (Kick, Twitch) isolated behind traits; no platform types in shared code.
- Never commit secrets. Every environment variable must have a safe placeholder in `.env.example`.

## Local verification

Before handing work back, all commands must pass:

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`
- `cargo build`

## Issue tracking (Linear)

The backlog lives in Linear — workspace `NaferJ`, team key `NAF`. Issues are created in Linear only, never on GitHub. Follow the global workflow ("Issue tracking (Linear)") and the `new-issue` skill.

- Exactly one category label per issue: `feature` `bug` `ops` `content` `tooling`.
- Assign every issue to `NaferJ` at creation.
- Branch names embed the lowercase issue id (e.g. `feat/sil-3-short-slug`). Use `Closes SIL-N` in the PR body for completed work or `Refs SIL-N` for partial work.
- The GitHub Issues tab stays enabled for external reports only.

## Product scope

- v1 platforms: Kick and Twitch. Nothing else without an explicit owner decision.
- v1 is a chat client: no video, no overlay editor, no sync service.
- Moderator-first: every feature is judged by whether it helps someone moderate, read, or respond faster.
