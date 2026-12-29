# Devin Rules — Silverino

Silverino is a native desktop chat client for moderators, written in Rust. One fast window for Kick and Twitch chat, correct 7TV/BTTV/FFZ emote rendering, built for the person who moderates rather than the person who watches.

## Working branch

- Never work directly on `main`.
- Use one logical concern per branch.
- Branch prefixes: `feat/`, `fix/`, `refactor/`, `chore/`, `test/`, `docs/`.
- Branch names embed the lowercase Linear issue id, e.g. `feat/sil-3-short-slug`.
- Never commit or push. The repository owner handles Git writes.

## Language and style

- English only in code, comments, logs, identifiers, and commit messages.
- Do not add emojis.
- Write idiomatic Rust. No `unwrap`/`expect` in production paths — propagate errors with context. No `unsafe` without a comment justifying the invariant.
- Platform code (Kick, Twitch) lives behind traits in its own modules. Platform types never leak into shared state or UI code.
- Chat rendering must stay correct under load: a busy chat is the normal case, not the edge case.

## Product scope guardrails

- v1 platforms: Kick and Twitch only. Do not add YouTube, TikTok, or other platforms without an explicit owner decision.
- v1 is a chat client: no video player, no stream overlay editor, no account sync service.
- Moderator-first: features are judged by whether they help someone moderate, read, or respond faster.

## Scope discipline

- Make only the requested change.
- Present options when a product or design decision materially changes the application.

## Verification

Before handoff, run:

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`
- `cargo build`
