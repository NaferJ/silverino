# Silverino

Native desktop chat client for moderators, written in Rust. Kick and Twitch in one window, with 7TV, BTTV and FFZ emotes.

Issue templates, the pull request template, and the security policy are inherited from the account-level repository [NaferJ/.github](https://github.com/NaferJ/.github). Do not copy them into this repository, and do not invent other issue or PR formats.

## Commands

- `cargo build`: build the debug binary
- `cargo run`: run the application
- `cargo test`: run the test suite
- `cargo fmt --check`: verify formatting
- `cargo clippy --all-targets -- -D warnings`: lint
- `cargo build --release`: optimized build

## Working branch

- Never work directly on `main`. One logical concern per branch.
- Branch prefixes: `feat/`, `fix/`, `refactor/`, `chore/`, `test/`, `docs/`. Branch names embed the lowercase Linear issue id, e.g. `feat/naf-60-kick-chat-connection`.
- Commit, push, or open a pull request only after the owner explicitly authorizes that action.
- A pull request that changes anything visible is merged only after the owner has run that build and approved its look, animations and speed.

## Code conventions

- English only in code, comments, logs, identifiers, and commit messages. No emojis.
- Idiomatic Rust: propagate errors with context, no `unwrap`/`expect` in production paths, no `unsafe` without a comment stating the invariant it relies on.
- Platform code (Kick, Twitch) lives behind traits in its own modules. Platform types never leak into shared state or UI code.
- A busy chat is the normal case. Rendering and scrollback must stay correct under high message rates.
- Never commit secrets, tokens, or client IDs. Every environment variable needs a safe placeholder in `.env.example`.

## Verification

All of these must pass before handing work back:

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`
- `cargo build`

## Issue tracking (Linear)

The backlog lives in Linear (workspace `NaferJ`, team `NAF`). Follow the global "Issue tracking (Linear)" workflow and the `new-issue` skill. One category label per issue (`feature` `bug` `ops` `content` `tooling`), assigned to `NaferJ`. PR bodies use `Closes NAF-N` for completed work or `Refs NAF-N` for partial work. GitHub Issues stays open for external reports only.

## Product scope

- v1 platforms: Kick and Twitch. Nothing else without an explicit owner decision.
- v1 is a chat client: no video player, no stream overlay editor, no sync service.
- Moderator-first: every feature is judged by whether it helps someone moderate, read, or respond faster.
