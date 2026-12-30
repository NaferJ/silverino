# silverino technical plan

Living document. Written before implementation (2026-12-30); corrected by evidence
as the spike lands. When this file and reality disagree, reality wins and the
file gets updated in the same PR that changes reality.

## 1. Platform facts

Checked 2026-12-30. "Docs" means the official documentation says so; "probed"
means we connected and saw it.

**Twitch**

- Two official ways to read chat. IRC over websocket
  (`wss://irc-ws.chat.twitch.tv:443`) can be read without an account (probed,
  not documented). EventSub over websocket needs a signed-in user, and is what
  Twitch recommends for new work (docs).
- The spike reads over IRC because it needs no login. The product decision
  between IRC and EventSub is open and belongs to M1.
- Send with `POST /helix/chat/messages`, scope `user:write:chat` (docs).
- Limits: 20 messages per 30 s, or 100 as broadcaster, moderator or VIP; 100
  joined channels, not counting channels the user moderates (docs).
- Sign-in: authorization code with PKCE as a Public client, no client secret.
  Public refresh tokens expire after 30 days (docs).

**Kick**

- Official reading is webhooks only, which need a public server (docs). A
  desktop app cannot receive them by itself.
- The spike reads the realtime feed kick.com uses. It is **undocumented and can
  change without notice**: it moved from Pusher to Centrifugo on 2026-10-13 and
  every third-party client lost Kick chat that day. The Pusher key in
  `luisardito-kick-bot` no longer works (probed).
- The feed works as a guest, identifying as silverino, without pretending to be
  a browser (probed). The server address is requested on every connect, never
  hardcoded.
- Send with `POST /public/v1/chat`, scope `chat:write`, 500 characters (docs).
- Moderation is official: delete message (`moderation:chat_message:manage`),
  ban and timeout (`moderation:ban`) (docs).
- Sign-in uses PKCE but **also requires the client secret**, for the first token
  and for every refresh (docs). A secret cannot ship inside a public desktop app,
  so a released silverino needs an answer here. See open decisions.

**History.** Neither platform documents a chat-history endpoint for third-party
apps. History in silverino would mean storing what the client itself saw, which
is the case for SQLite later. Until then there is no database.

### Spike results (NAF-75, 2026-12-30)

One 60 minute run on Windows, 3 Kick and 4 Twitch channels, checked message by
message against a second, independently written reader on the same channels.

| measure | result |
| ------- | ------ |
| Messages read | 54,614 Kick, 30,015 Twitch |
| Missing or duplicated against the second reader | 0 |
| Dropped connections | 0 |
| Kick guest token renewed on the open connection | yes, at 44 min |
| Memory, CPU | 13 MB, 10 s of CPU for the whole hour |
| Busiest minute, all channels of one platform | 2,232 messages (Kick) |

What this run does not show: no real connection dropped, so reconnecting is
covered only by tests against a local server. Messages sent while disconnected
are lost; the client does not know how many. A Kick channel lookup gives up
after 6 failed attempts. Sign-in storage exists for Windows and macOS only, and
only Windows was tested.

### Open decisions (owner)

| decision | options | needed by |
| -------- | ------- | --------- |
| Kick sign-in for other users | a small server that holds the secret; or each user registers their own Kick app | M4 |
| Kick reading fallback | rely on the realtime feed only; or a webhook relay server as backup | M1 |
| Twitch reading | IRC; or EventSub | M1 |

## 2. Target architecture (hypothesis — the spike validates or corrects it)

Layered, platform logic behind traits, nothing platform-specific above the line:

```
platform adapters   kick/ (realtime ws + official REST)   twitch/ (ws + Helix)
                         └──────────────┬────────────────┘
chat-core             normalized messages, connection manager, reconnect,
                      rate-limit awareness, event bus — no platform types here
app shell             UI + state (framework decided in NAF-76, not before)
```

- Async runtime: tokio. Websockets: tokio-tungstenite. HTTP: reqwest.
- Crate layout decided after the spike: single crate with modules first,
  split into workspace crates only when the boundary proves real.
- Errors propagated with context (anyhow in the spike binary, thiserror-style
  typed errors in chat-core once it is a library).

## 3. Milestones

| gate | what | proof |
| ---- | ---- | ----- |
| M0 spike (NAF-75) | one binary reads Kick + Twitch simultaneously, interleaved terminal output, sends a message as the owner on both | soak test 30+ min in a busy channel, findings written in the PR |
| M1 chat-core | spike graduates into a library: normalized model, reconnection, first real tests | cargo test green, no live network in CI |
| M2 UI framework (NAF-76) | benchmark scrolling image+text rows at real spike message rates in egui/iced/others | written decision record |
| M3 emote pipeline (NAF-77) | 7TV/BTTV/FFZ ingestion + cache design | written design note |
| M4 shell v0.1.0 | minimal real UI: channels, interleaved chat, send box | owner uses it live in a real stream and approves the release |

Parallel track, never blocking code: app UI art direction (silver liquid tones,
message-appear animations) documented the same way the brand was — direction
first, implementation after M2. The Penpot file is created when the M2 decision
record is written.

**UI gate:** a pull request that changes anything visible is merged only after
the owner has run that build and approved its look, animations and speed.
Passing CI is not enough.

## 4. Release and changelog discipline

- Semver 0.x: v0.1.0 is the first runnable shell (M4). Patch for fixes, minor
  for features. No releases before there is something a user can run.
- `CHANGELOG.md` in Keep-a-Changelog format — Added / Changed / Fixed per
  release, written for users, not for git. Every release documented, small ones
  included. Better than the luisardito changelog is the explicit bar.
- GitHub Releases with signed tags; binaries per platform when the shell exists.

## 5. Security (standing rules, not a phase)

- Users sign in with their own Twitch/Kick accounts via OAuth with PKCE — the
  app never sees a password, and requests the minimum scopes per feature.
- Tokens live in the OS keychain (`keyring` crate). Never plaintext files, never
  logged — tokens are redacted in every log, error, and debug print.
- TLS-only transport (wss/https), including the Kick realtime feed.
- All chat content is hostile untrusted input: never rendered as markup, never
  auto-followed links, never interpolated into shell commands or SQL,
  and stripped of terminal control characters before printing. This is
  the desktop equivalent of XSS discipline and it applies from the first spike.
- Few, mainstream dependencies — every crate is supply-chain surface. `cargo
  audit` in CI against the RustSec advisory database; dependabot already covers
  version bumps.
- `SECURITY.md` (inherited) is the disclosure channel; keep it accurate.

## 6. Quality bar

- CI gates: fmt, clippy -D warnings, test, build (already live), cargo audit.
- Chat parsing/normalization tested against recorded fixtures — never live
  network in CI. Fixtures captured during the spike soak test.
- Professional habits from day one: no `unwrap` in production paths, platform
  types never leak upward, secrets only via env with `.env.example` placeholders.
