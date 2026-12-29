# Copilot Instructions — Silverino

This repository is a native desktop chat client for moderators, written in Rust. Kick and Twitch in one fast window, correct 7TV/BTTV/FFZ emote rendering.

- Use English only in code, comments, logs, identifiers, and commit messages.
- Use Conventional Commits with an imperative English title and an English body explaining what changed and why.
- Do not add emojis.
- Write idiomatic Rust: no `unwrap` in production paths, errors propagated with context, no `unsafe` without a comment justifying it.
- Keep platform logic (Kick, Twitch) isolated behind traits; never let one platform's types leak into shared UI or state code.
- Never commit secrets, tokens, or client IDs. Document safe placeholders in `.env.example` if configuration is added.
- Never commit, push, rewrite history, or work directly on `main`.
- Run `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, and `cargo build` before handoff.
