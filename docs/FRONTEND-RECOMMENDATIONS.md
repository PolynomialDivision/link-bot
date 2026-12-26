# Frontend recommendations

Which privacy frontend to point each platform at, and what that takes. State of 2026-12-20.

**How this was established.** Each frontend's router and README were read in its source
repository on 2026-12-20; "last commit" is the default branch's newest commit that day. No
frontend was installed or called, and no public instance was used: whether a frontend
currently gets content out of its platform is **not verified** here and changes without
notice. Check a candidate by hand before enabling it ("Before enabling a service" below).

The bot supports every frontend in this table. Supporting one says nothing about running one:
that is the operator's decision per platform, entered as `url` and `mode`.

## Checked against running instances (2026-12-20)

The tables below were first written from the frontends' sources. On 2026-12-20 the operator's
deployment was built and each frontend asked for real content (pages, media bytes, a video
played in a headless browser). What that changed:

| Platform | Result |
|---|---|
| Instagram | Kittygram works without an account. `/tv/CODE` is 404 there; every shortcode opens at `/p/CODE`, which is what the bot writes. |
| X/Twitter | **teapot** (github.com/amaanq/teapot) added and recommended: Nitter's addresses, no database, media always proxied, and it works **without an account** through guest tokens (profiles, single posts, media; no replies, threads or search). Teapawt is not recommended for self-hosting: its author says it is not meant for personal use, it keeps account cookies in clear text in PostgreSQL and sends media to the browser from X's servers by default. |
| YouTube | Invidious with its companion plays through the instance (SABR player). Piped was not run (unmaintained). |
| Reddit | Upstream Redlib 0.40.0 is refused by Reddit (403). The fork ghcr.io/nachtalb/redlib works, same routes. `/gallery/ID` is 404 in Redlib; Reddit itself redirects it to `/comments/ID`, which is what the bot writes. |
| TikTok | Tokai works (videos and short links; no byte ranges). The three short-link forms carry the same codes, so the bot now sends all three to Tokai's `/CODE`. ProxiTok was not run (unmaintained since 2025). |
| Imgur | Rimgo works as described. |
| Twitch | lurk plays live channels (no recordings, no clips) and needs no account; its page opens Twitch's chat from the browser unless the instance forbids it with a content policy. SafeTwitch stays archived. |

On 2026-12-26 the same was done for four more platforms, none with an account:

| Platform | Result |
|---|---|
| Bluesky | Skylib shows posts with their replies, profiles, pictures and videos (HLS). A feed's address there needs the author's `did:`; lists and starter packs have no page. |
| Threads | Shoelace shows posts with their replies, and profiles (404 with a slash at the end); videos as still pictures only. |
| Pinterest | pinless shows pins, boards, profiles and searches; `pin.it` is not resolved, and `/pin/ID/sent/…` is 404, so the bot cuts it to `/pin/ID`. |
| SoundCloud | soundcloak plays tracks, shows profiles, and resolves `on.soundcloud.com` codes at `/on/CODE`. A private track gives an error page. Playlists: the route exists, none was opened. |

Not checked for want of a real link: an IGTV link, a YouTube clip, a Reddit share link.

## Recommendation

| Platform | Recommended | Why | Suggested mode | Instance |
|---|---|---|---|---|
| Reddit | **Redlib** | Maintained, no account, broadest route coverage incl. the apps' share links | `automatic` | self-host |
| Instagram | **Kittygram** | The only maintained option; no operator account | `automatic` | self-host |
| Imgur | **Rimgo** | Maintained, no account, small | `on_demand` | self-host |
| YouTube | **Invidious** | Maintained, full route coverage incl. time and playlists | `on_demand` | self-host |
| TikTok | **Tokai** | Maintained; shows videos only. ProxiTok covers more and is unmaintained | `automatic` | self-host |
| X/Twitter | **teapot** | Works without an account (guest tokens); an account adds replies and search. Nitter is archived, Teapawt needs accounts | `automatic` | self-host |
| Twitch | **lurk**, live channels only | SafeTwitch is archived; lurk is days old but needs no account | `on_demand` | self-host |
| Bluesky | **Skylib** | Maintained, no account | `on_demand` | self-host |
| Threads | **Shoelace** | The only one, no account; no commit since 2024 | `automatic` | self-host |
| Pinterest | **pinless** | Maintained, has pages for pins; Pinterest itself asks for a login | `automatic` | self-host |
| SoundCloud | **soundcloak** | Maintained, resolves the app's short links | `on_demand` | self-host |

Modes: `automatic` where the platform shows a login wall to readers without an account
(Instagram, Reddit in the apps' browsers, TikTok, X); `on_demand` where the original opens
fine for most people and an automatic answer would mostly be noise (YouTube, Imgur).

## Per frontend

| Frontend | Source | Last commit | Operator account on the platform | Notes |
|---|---|---|---|---|
| Kittygram | codeberg.org/irelephant/kittygram | 2026-12-11 | none | Instagram rate-limits by address; no stories, no `/share/` links, `img_index` ignored. Proxigram (codeberg.org/proxigram/proxigram) is dead since 2024-02. |
| Nitter | github.com/zedeus/nitter | 2026-10-09, **archived** | X session tokens | Cease-and-desist from X Corp. 2026-08-24. Resolves `/t.co/CODE` itself, which the bot does not use. |
| Teapawt | github.com/4cuck/teapawt | 2026-12-20 | X account cookies (kept in its PostgreSQL) | Nitter-compatible addresses; very active; one author. |
| teapot | github.com/amaanq/teapot | 2026-12 | none needed; optional X account cookies (a file) | Nitter-compatible addresses; guest tokens without an account. |
| Invidious | github.com/iv-org/invidious | 2026-12-14 | none | `/watch` with `t`, `list`, `index`; redirects for shorts, live, embed; channels by ID, handle, `/c/`, `/user/`. |
| Piped | github.com/TeamPiped/Piped | 2026-12-01 | not established | Same addresses as Invidious for what the bot writes; three services to run (frontend, backend, proxy). |
| Redlib | github.com/redlib-org/redlib | 2026-10-22 | none | Posts, comments with `context`, users, subreddits, `/r/SUB/s/CODE` share links, `i.redd.it` images. No `/gallery/` route (the bot writes `/comments/ID`), no page for `v.redd.it`. |
| ProxiTok | github.com/pablouser1/ProxiTok | 2025-05-31, **stale** | none | Videos, profiles, `/t/CODE`, `vm.`/`vt.` codes through `/@placeholder/video/CODE`. |
| Tokai | github.com/brennoflavio/tokai | 2026-10-07 | none | Videos only: `/@user/video/ID` and `/CODE`, where it resolves the code at `vm.tiktok.com` (codes of `vt.` and `/t/` links resolve there too). No profiles. |
| Rimgo | codeberg.org/rimgo/rimgo | 2026-11-30 | none (built-in client ID) | Images, direct files, albums, galleries, users. |
| SafeTwitch | codeberg.org/SafeTwitch/safetwitch | 2025-09-30, **archived** | not established | Channels, VODs (no time position), clips. No maintained fork found. |
| lurk | github.com/wgnrd/lurk | created 2026-12-18 | none | Live channels only. New, one author. |
| Skylib | codeberg.org/bg443/skylib-backend | 2026-12-24 | none | Posts, profiles, search; no lists, no starter packs. |
| Shoelace | git.sr.ht/~nixgoat/shoelace | 2024-10-26, **stale** | none | `/t/CODE`, `/@NAME`; no videos. |
| pinless | github.com/bunk-im/pinless | 2026-12-12 | none | Pins, profiles, boards, pin search. |
| soundcloak | git.maid.zone/stuff/soundcloak | 2026-12-15 | none | SoundCloud's own paths, `/on/CODE`. |

## X/Twitter and accounts

teapot needs no account for profiles and single posts. Nitter and Teapawt work only with X
accounts held by the instance. The bot never handles such credentials, and nothing here
assumes the operator has or wants an account for this. Without teapot the choices were:

1. **Leave it disabled.** No answer for X links. The honest default.
2. **Name a public instance** as `url`, explicitly, knowing that its operator sees which
   address opens which post and can go away or change any day. The Teapawt author runs public
   instances; none is recommended or configured here.
3. **Self-host Teapawt with an account** the operator provides for it. Outside this project's
   scope; X's terms and the Nitter cease-and-desist are part of that decision.

## Self-hosting or a public instance

Self-hosted: only the operator sees who opens what; the instance's address is what the
platform sees, so a house's shared address may be rate-limited (Instagram, TikTok, YouTube).
Public: no operation, but a third party sees every opened link together with the reader's
address, availability is theirs, and the instance may inject or alter content. The bot treats
both the same: one `url`, no fallback, no list. Public instances must be named deliberately.

## Suggested order of commissioning

1. Redlib (one binary, no account, immediate use).
2. Rimgo (the same, small).
3. Kittygram (most wanted; watch for rate limits).
4. Invidious (heaviest to keep working against YouTube; on demand only).
5. TikTok: try Tokai and ProxiTok side by side before choosing.
6. X and Twitch: after the decisions above, or never.

Each is its own service to deploy, monitor (a probe on a fixed path, by the monitoring that
exists) and update; none belongs in the bot.

## Before enabling a service

1. Open the instance by hand with one link of every kind in the README's table for that
   platform (the right column is the address the bot writes). Include a share link from a
   phone where the table has one (Reddit `/s/`, TikTok `vm.`).
2. Check that the content shows without a login, from a resident's network.
3. Set `url`, keep the service `disabled`, and switch it on in one room
   (`[links.rooms."<id>"] <platform> = "on_demand"`); then widen.
4. A frontend that breaks later: set its service to `disabled` and restart. Answers already
   posted keep pointing at the instance.

## Open questions

- Whether `/tv/ID` shortcodes open as `/p/ID` on Kittygram (assumed: the same shortcode space).
- Whether a Reddit gallery's ID opens as `/comments/ID` on Redlib (assumed: a gallery is a post).
- Whether ProxiTok still resolves `vm.`/`vt.` codes and plays videos at all (stale since 2025-05).
- Whether Piped and SafeTwitch need an operator account today.
- Client rendering of the notice was not checked on real clients (Element, Element X,
  FluffyChat, Cinny).

## Other platforms looked at

Not implemented. None blocks adding an adapter later (README, "Another platform").

| Platform | Frontend | State | Why not now |
|---|---|---|---|
| Medium | Scribe | last commit 2026-05-08 | Articles live on many custom domains; recognising them needs a host list or the `-<hex id>` path heuristic, which is guesswork. |
| Tumblr | Priviblur | 2025-08-27 | Stale. |
| Facebook | — | — | No working frontend. |
| LinkedIn | — | — | No frontend. |
| Quora | Quetre | — | Not examined in source. |
| Bandcamp, Genius, IMDb, Stack Overflow, Fandom | Tent, Dumb, libremdb, AnonymousOverflow, BreezeWiki | varied | Outside the request. |
