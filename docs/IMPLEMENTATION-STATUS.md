# Implementation status

Checkpoint of 2026-12-20; the platforms' table and the URL layer of 2026-12-26. Update it when
the state changes.

## Phase

Implementation complete and checked locally. Not published, not deployed, no frontend
instance chosen. The next steps are the operator's (below).

## Milestones

| Milestone | State |
|---|---|
| Independent review of the first design | done: `design/ARCHITECTURE-REVIEW.md` |
| Frontend research in source | done: `FRONTEND-RECOMMENDATIONS.md` |
| URL layer: 11 platforms, 16 frontends (`mxbot_common::frontends`) | done |
| Extraction (plain text, Matrix HTML) | done |
| Configuration: services, modes, rooms | done |
| Matrix handling: answers, threads, edits, deletions, `!link` | done |
| Store: ledger of answers (SQLite) | done |
| Share links (`[links.share]`, `mxbot_common::share`), 2026-12-26 | done, tested against a mocked gate; not run against the real one |
| Private chats (`[links.private]`, a share of one page), 2026-12-27 | done, tested against the mock homeserver and a mocked gate; the gate and the frontends' rules in a browser (operator's repository); no live client yet |
| Image (`Dockerfile`), example configuration | written; image **not built** (no Docker daemon on the build machine that day) |
| Fleet configuration (operator's repository) | prepared and switched off, on a branch |
| Live checks (homeserver, clients, frontends) | **not done** |

## Branches and commits

This repository: `main`, local only, no remote. `git log --oneline` is the list; the first
commit is the first investigation's documents, unchanged.

The operator's configuration repository: branch `link-bot` (a worktree), one commit: registry
entry with `enabled: false` and no image, config template outside the rendered set, validation,
go-live steps. Not merged.

mxbot-common: unchanged. `Cargo.lock` pins its published commit `c9d2cf8`.

## Platforms

| Platform | Frontends | Transformations tested | Frontend checked live | Configured in production |
|---|---|---|---|---|
| Instagram | Kittygram | yes (table) | Kittygram, 2026-12-20 | no |
| X/Twitter | Nitter, Teapawt, teapot | yes | teapot, 2026-12-20 | no |
| YouTube | Invidious, Piped | yes | Invidious, 2026-12-20 | no |
| Reddit | Redlib | yes | Redlib (Nachtalb fork), 2026-12-20 | no |
| TikTok | ProxiTok, Tokai | yes | Tokai, 2026-12-20 | no |
| Imgur | Rimgo | yes | Rimgo, 2026-12-20 | no |
| Twitch | SafeTwitch, lurk | yes | lurk, 2026-12-20 | no |
| Bluesky | Skylib | yes | Skylib, 2026-12-26 | no |
| Threads | Shoelace | yes | Shoelace, 2026-12-26 | no |
| Pinterest | pinless | yes | pinless, 2026-12-26 | no |
| SoundCloud | soundcloak | yes | soundcloak, 2026-12-26 | no |

"Tested" means: the address the bot writes equals the route read in the frontend's source.
"Checked live": a locally run instance of that frontend showed real content at the addresses
the bot writes (docs/FRONTEND-RECOMMENDATIONS.md "Checked against running instances"). Nitter,
Teapawt, Piped, ProxiTok and SafeTwitch were not run. Two corrections came out of it: the
frontend `teapot` was added, and Tokai gets all three of TikTok's short-link forms. The
mappings Instagram `/tv/` → `/p/` and Reddit `/gallery/` → `/comments/` were confirmed.

## Decisions

See `design/ARCHITECTURE-REVIEW.md`. In short: ledger instead of a JSON index; the answer
follows edits; short links only through frontends that resolve them; one command `!link`;
services with modes and per-room overrides; no rate limiter; no HTTP client in the bot (since
2026-12-26 one, for the operator's share gate only).

## Checks run (2026-12-20)

- `cargo test`: 46 passed (URL tables for all 11 frontends, a 40 000-link mutation test,
  extraction, configuration incl. the example and a fleet-rendered file, 19 Matrix scenarios
  against mxbot-common's mock homeserver incl. restart, failed send, repeated delivery,
  out-of-order edits).
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`: clean.
- The fleet's release gate (`check-bots.sh`: fmt, clippy, tests, cargo-deny advisories) against
  the published mxbot-common: passed.
- Configuration repository: validation 0 errors, unit tests passed, yamllint, secret scan.

Not run: image build, a real homeserver, E2EE with real clients, any frontend.

## Remaining work, in order

1. Decide per platform: frontend, instance (self-hosted or a named public one), mode
   (`FRONTEND-RECOMMENDATIONS.md`). X needs the decision on accounts first.
2. Check each chosen instance by hand ("Before enabling a service" there).
3. Publish this repository and build the image.
4. Follow the go-live steps in the configuration repository's bot documentation (account,
   image pin, template, rooms).
5. In one room first: watch a share link from a phone for each platform, an edit, a deletion,
   `!link`, and how the notice looks in the clients in use.

## Known gaps

- `/tv/` → `/p/` (Kittygram) and `/gallery/ID` → `/comments/ID` (Redlib) are assumptions.
- ProxiTok is stale; its `vm.`/`vt.` convention is from its source, not from a running instance.
- German texts only.
- An answer deleted by a moderator is not reposted when the message is edited; `!link` about
  the message posts a new one.
