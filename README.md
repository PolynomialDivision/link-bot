# link-bot

A Matrix bot that answers a link to a social network with the same post, video or profile on a
privacy frontend the operator chose.

```
Alice   look at this https://www.instagram.com/reel/ABC123/?igsh=…
link-bot  ↳ Instagram via Our House ↗            (→ https://kittygram.example.org/reel/ABC123)
```

The bot rewrites addresses and does nothing else. It fetches no page, opens no link, resolves
no short link, makes no preview and has no account on any platform. Its only network peers are
the Matrix homeserver and, if configured, the operator's share gate.

- Eleven platforms: Instagram, X/Twitter, YouTube, Reddit, TikTok, Imgur, Twitch, Bluesky,
  Threads, Pinterest, SoundCloud.
- Sixteen frontends: Kittygram; Nitter, Teapawt, teapot; Invidious, Piped; Redlib; ProxiTok,
  Tokai; Rimgo; SafeTwitch, lurk; Skylib; Shoelace; pinless; soundcloak.
- Per platform one service: frontend, instance, mode (`automatic`, `on_demand`, `disabled`),
  with overrides per room. Nothing has a destination by default.
- One quiet notice per message; it follows the message's edits and goes when the message is
  deleted.
- Optional: in a private chat, two messages made to be forwarded, one of them a link that opens
  without an account for some days ("Private chats").

Which frontend to choose, and what each needs to run:
[docs/FRONTEND-RECOMMENDATIONS.md](docs/FRONTEND-RECOMMENDATIONS.md). Where this differs from
the first design: [docs/design/ARCHITECTURE-REVIEW.md](docs/design/ARCHITECTURE-REVIEW.md).
State of the work: [docs/IMPLEMENTATION-STATUS.md](docs/IMPLEMENTATION-STATUS.md).

## What a user sees

A message with a known link gets one reply from the bot, an `m.notice` without mentions, in
the message's thread if it has one:

- one link: `Instagram via Our House ↗`
- two: `Instagram via Our House ↗ · YouTube via Our House ↗`; the same platform twice is
  numbered, `Instagram 1 via Our House ↗ · Instagram 2 via Our House ↗`
- three and more (at most `max_links`): the name once in front, so the line stays short on a
  phone, `Via Our House: Instagram 1 ↗ · Instagram 2 ↗ · Reddit ↗`

Each label is one link, the whole of it to tap. "Our House" is the operator's name for their
frontends (`[links] instance_name`); without it the labels are `Instagram ↗`. The plain-text
form has a line per link, the label and the address. The bot promises nothing about the
frontend: whether a post opens without an account there depends on the instance and on the
platform that day. Everything the bot says is English.

`!link` asks for the services that answer `on_demand`:

- as a reply to a message: the alternatives for that message's links;
- `!link <link>`: the alternative for that link.

Without a link it knows it answers `🔗 No alternative for that here.`; when the answer is
already there, `🔗 The alternative is already below the message.`; alone, how it is used. In a room where every service is off it stays silent.

The message is edited: the answer is edited in place, taken away (no link left) or posted (the
first link came with the edit). The message is deleted: the answer is deleted. Only the
sender's own edits count.

Not answered: other bots and bridges named in `ignore_users`, notices, the bot itself, quoted
text (a reply's fallback, `>` lines, `<blockquote>`), code, spoilers, links that already point
at the configured instance, and anything sent more than ten minutes before the bot saw it (it
reads no history).

## Private chats

With `[links.private]`, someone of the operator's rooms sends the bot a link in their private chat
with it. No command, no prefix. Two messages come back:

```
🔒 Instagram via Our House ↗
Requires an Our House account

🌍 Instagram via Our House ↗
No account required · Expires in 7 days (3 Jan)
```

Each is there to be forwarded with the client's own "forward", or copied. So each is an ordinary
text message (a forwarded notice would stay a notice, and many clients do not notify about one),
replies to nothing (a forwarded reply can bring along what it answers) and never repeats the
original link. The first line is the link, all of it. The plain text has the address on a line of
its own.

- Several links in one message: still two messages, a line per link, numbered as in rooms.
- Every service that is not `disabled` answers, `on_demand` ones too.
- A link to a page of one of the operator's own frontends counts as well.
- Where no public link can be made (the gate is away, or knows no single pages of that site), the
  🔒 message is there and the other says so.
- An edit changes both in place. Deleting the message takes both away and ends the public link;
  deleting the 🌍 message ends it too. `!link` as a reply to the message tries again.
- A message without a link gets one line about what the bot is for, at most once an hour.

**Who may.** The members of `[security] dm_rooms`: rooms, or a space, by their ID. They may invite
the bot, and the bot asks the homeserver again for every link:

- Only a current member (`join`) counts. Invited, left, a member of a room inside the space, on the
  same server, in some room with the bot, an admin of the bot: none of these is enough.
- The bot must be in the room or space itself. One it is not in vouches for nobody.
- An unanswered question is no "yes": no link, and the message is looked at again some minutes later.
- Someone who left gets no new link, and one line that says why. Links they made run out, and go when
  they delete their message.

**What is a private chat.** The bot's own direct chat with that person (its `m.direct`, set when it
accepts their direct invitation), the two of them and nobody invited, invite-only, encrypted. A
group that happens to have two members is none. As soon as somebody else is invited it is a room
like any other, with the one notice of a room.

**What the public link opens.** One page: the address it was made for, what is beneath its path, and
what the page loads (the gate's rules for that site). Any other page of the frontend asks for the
login. Whoever has the link can open it until it expires. A link preview fetched by a homeserver
or an app opens the page like a visitor and uses nothing up; forwarded into a room that is not
encrypted, the link is readable for that room's servers.

```toml
[security]
dm_rooms = ["!our-space:example.org"]    # whose members may

[links.private]
public_links_per_hour = 20               # for one person; at least max_links
```

The public links need `[links.share]` (its `rooms` may be empty); without it only the 🔒 message
comes.

## Configuration

`config.toml` (see [config.toml.example](config.toml.example)); `[matrix]` and `[security]` are
[mxbot-common](https://github.com/PolynomialDivision/mxbot-common)'s.

```toml
[links]
ignore_users = ["@bridge:example.org"]   # never answered
max_links = 5                            # alternatives in one answer, 1 to 20
instance_name = "Our House"              # optional: "Instagram via Our House ↗"; without it "Instagram ↗"

[links.services.instagram]
frontend = "kittygram"                   # the software; the bot knows its routes
url = "https://kittygram.example.org"    # the instance's origin
mode = "automatic"                       # automatic | on_demand | disabled

[links.rooms."!room:example.org"]
default = "on_demand"                    # every service in this room
instagram = "automatic"                  # this one
```

| Key | Meaning |
|---|---|
| `links.services.<platform>` | `instagram`, `twitter`, `youtube`, `reddit`, `tiktok`, `imgur`, `twitch`, `bluesky`, `threads`, `pinterest`, `soundcloud`. A platform without a table is not answered. |
| `frontend` | `kittygram` · `nitter`, `teapawt`, `teapot` · `invidious`, `piped` · `redlib` · `proxitok`, `tokai` · `rimgo` · `safetwitch`, `lurk` · `skylib` · `shoelace` · `pinless` · `soundcloak`. Must be one for the platform. |
| `url` | `https://host[:port]`; `http://` for an instance inside a private network (logged as a warning). No path, query, fragment or credentials; not a platform's own host. |
| `mode` | `automatic`: every message with such a link. `on_demand`: only on `!link`. `disabled`: prepared, off. |
| `links.rooms."<room id>"` | `default` and/or a platform's name, each a mode. |
| `links.share` | Optional: `url`, `token` and `rooms` of the share gate ("Share links"). |
| `links.private` | Optional: links to forward, in private chats ("Private chats"). Needs `[security] dm_rooms`. `public_links_per_hour`: for one person, 20. |

Which mode applies in a room: the room's setting for the platform, else the room's `default`,
else the service's `mode`. A disabled service stays off under a room's `default`; only the
room's own setting for that platform switches it on there (a trial in one room).

Everything is checked before the bot connects; a mistake is refused with its place
(`[links.services.instagram]: frontend = "redlib" is a frontend of reddit, not of instagram`). Changing a
destination, a mode or a room is an edit of this file and a restart; nothing is compiled in.
Answers already posted keep the address they were posted with.

## Share links

For frontends behind the operator's login. A share link opens one frontend site for a short
session without that login; the operator's share gate makes it (`POST /v1/shares` with the
site's host) and says how long it is valid.

```toml
[links.share]
url = "http://share-gate:8080"
token = "…"                              # the bot's token at the gate
rooms = ["!friends:example.org"]         # whose answers may carry share links
```

- Only in the rooms named, and only while the room is closed: its join rule is `invite`, `knock`
  or `restricted`, it is encrypted, and its history is not world-readable. The bot asks the
  homeserver before every answer.
- One share per site and answer. Labels, layout and everything else about the answer stay.
- Everywhere else, and whenever the gate is away, refuses (its hourly limit) or does not know the
  site, the answer has the plain address, as without `[links.share]`.
- A share ends when the answer goes: the message or the answer is deleted, or an edit leaves no
  link. An edit to other links brings new shares and ends the old ones once it is out; an edit
  that changes no link changes nothing. What the gate does not end at once is tried again every
  ten minutes. Otherwise a share runs out at the gate; the answer is not renewed.
- Whoever gets a share link, forwarded for example, can open the site with it while it is valid.

## What is rewritten

"Local" below: the address is rewritten from its own text. The bot never asks a server what a
link means. Short and share links are handed on only to a frontend that resolves them itself.
Everything not listed is left unanswered. Tracking parameters (`igsh`, `si`, `utm_*`, `s`, `t`
on X, `share_id`, …) are dropped because only what the bot understood is written. Only a
search's words (Bluesky, Pinterest) are free text: at most 100 letters, digits, spaces and a
little punctuation, encoded into the query.

### Instagram → Kittygram

| Link | Becomes |
|---|---|
| `/p/ID`, `/USER/p/ID`, `/tv/ID` | `/p/ID` |
| `/reel/ID`, `/reels/ID`, `/USER/reel/ID` | `/reel/ID` |
| `/USER`, `/USER/reels` | `/USER`, `/USER/reels` |

Hosts: `instagram.com`, `www.`, `m.`, `instagr.am`. Not supported: stories and highlights
(Kittygram has no route), `/share/…` and `/s/…` share links (only Instagram can say which post
they mean; the bot does not ask), `explore`, tags, `tagged`, direct, accounts. `img_index` is
dropped (Kittygram shows the whole post).

### X/Twitter → Nitter, Teapawt or teapot (the same addresses)

| Link | Becomes |
|---|---|
| `/USER/status/ID`, `…/photo/N`, `…/video/N`, `/USER/statuses/ID` | `/USER/status/ID` |
| `/i/status/ID`, `/i/web/status/ID` | `/i/status/ID` |
| `/USER`, `/USER/with_replies`, `/USER/media` | `/USER` |

Hosts: `twitter.com`, `x.com`, each with `www.`, `mobile.`, `m.`. Not supported: `t.co` (a
redirect to anywhere; resolving it needs a request), lists, spaces, search, hashtags, intents,
media hosts.

### YouTube → Invidious or Piped (the same addresses)

| Link | Becomes |
|---|---|
| `/watch?v=ID`, `youtu.be/ID`, `/shorts/ID`, `/live/ID`, `/embed/ID`, `/v/ID`, `/e/ID` | `/watch?v=ID` |
| …with `t=`, `start=`, `time_continue=`, `#t=` (`90`, `90s`, `1m30s`, `1h2m3s`) | `&t=<seconds>` |
| …with `list=` (and `index=`) | `&list=…&index=…` |
| `/playlist?list=ID`, `/embed/videoseries?list=ID` | `/playlist?list=ID` |
| `/channel/UC…`, `/@handle`, `/c/NAME`, `/user/NAME` (any tab) | the same, without the tab |
| `/clip/ID` | `/clip/ID` |

Hosts: `youtube.com`, `www.`, `m.`, `music.`, `youtube-nocookie.com`, `youtu.be`. Not
supported: search, feeds, community posts, hashtags. Shorts open as ordinary videos. A
`music.youtube.com` link opens the video, not a music player.

### Reddit → Redlib

| Link | Becomes |
|---|---|
| `/r/SUB/comments/ID[/title]` | `/r/SUB/comments/ID` |
| `/r/SUB/comments/ID/title/COMMENT[?context=N]` | `/r/SUB/comments/ID/_/COMMENT[?context=N]` |
| `/comments/ID`, `redd.it/ID`, `/gallery/ID` | `/comments/ID` |
| `/user/NAME/comments/ID[/title]` | `/user/NAME/comments/ID` |
| `/r/SUB/s/CODE` (the apps' share link) | `/r/SUB/s/CODE` — Redlib resolves it |
| `/r/SUB`, `/user/NAME`, `/u/NAME` | `/r/SUB`, `/user/NAME` |
| `i.redd.it/FILE` (jpg, jpeg, png, gif, webp) | `/img/FILE` |

Hosts: `reddit.com` with `www.`, `old.`, `new.`, `np.`, `m.`, `amp.`, `sh.`; `redd.it`;
`i.redd.it`. Not supported: `v.redd.it` (Redlib has no page for a bare video ID),
`preview.redd.it` (signed addresses), `/u/NAME/s/CODE`, wiki, search, polls, listing sorts.

### TikTok → ProxiTok or Tokai

| Link | ProxiTok | Tokai |
|---|---|---|
| `/@USER/video/ID` | `/@USER/video/ID` | `/@USER/video/ID` |
| `/@USER` | `/@USER` | — (no profile pages) |
| `vm.tiktok.com/CODE` | `/@placeholder/video/CODE` | `/CODE` |
| `vt.tiktok.com/CODE` | `/@placeholder/video/CODE` | `/CODE` |
| `tiktok.com/t/CODE` | `/t/CODE` | `/CODE` |

The short codes are resolved by the frontend, not by the bot. `/@placeholder/video/CODE` is
ProxiTok's own convention for them. Tokai resolves every code at `vm.tiktok.com`; TikTok's
three short forms carry codes of one list (the same code gave the same video at all three,
2026-12-20), so all three go to `/CODE`. Not supported: photo posts, live, tags, music, discover.

### Imgur → Rimgo

| Link | Becomes |
|---|---|
| `/ID` | `/ID` |
| `/a/ID`, `/a/some-title-ID` | `/a/ID` |
| `/gallery/ID`, `/gallery/some-title-ID`, `/t/TAG/ID` | `/gallery/ID` |
| `i.imgur.com/ID.ext`, `imgur.com/ID.ext` (jpg, jpeg, png, gif, gifv, webp, mp4, webm) | `/ID.ext` |
| `/user/NAME` | `/user/NAME` |

Hosts: `imgur.com`, `www.`, `m.`, `i.imgur.com`. Not supported: `/r/SUB/ID`, search, upload,
`i.stack.imgur.com` (another service).

### Twitch → SafeTwitch or lurk

| Link | SafeTwitch | lurk |
|---|---|---|
| `/CHANNEL` (any tab) | `/CHANNEL` | `/CHANNEL` |
| `/videos/ID`, `/CHANNEL/v/ID` | `/videos/ID` (the `t=` position is lost) | — |
| `/CHANNEL/clip/SLUG` | `/CHANNEL/clip/SLUG` | — |
| `clips.twitch.tv/SLUG` | `/clip/SLUG` | — |

Hosts: `twitch.tv`, `www.`, `m.`, `clips.twitch.tv`. Not supported: directory, search,
settings, embeds.

### Bluesky → Skylib

| Link | Becomes |
|---|---|
| `/profile/NAME/post/ID` | the same |
| `/profile/NAME` | the same |
| `/search?q=…` | the same |

`NAME` is a handle or a `did:plc:` / `did:web:`. Host: `bsky.app`, `www.`. Not supported: feeds
(Skylib wants the author's `did:`, the link has a handle), lists, starter packs, followers, likes.

### Threads → Shoelace

| Link | Becomes |
|---|---|
| `/@NAME/post/CODE`, `/t/CODE` | `/t/CODE` |
| `/@NAME` | `/@NAME` |

Hosts: `threads.net`, `threads.com`, each with `www.`. Not supported: replies, search, tags.

### Pinterest → pinless

| Link | Becomes |
|---|---|
| `/pin/ID`, `/pin/ID/sent/…` (the app's), `/pin/some-title--ID` | `/pin/ID` |
| `/NAME`, `/NAME/_saved`, `/NAME/_created` | the same, with pinless' slash at the end |
| `/NAME/BOARD` | `/NAME/BOARD` |
| `/search/pins/?q=…` | the same |

Hosts: `pinterest.com`, `www.` and the country subdomains (`de.pinterest.com`), the country
domains (`pinterest.de`, `pinterest.co.uk` …). Not supported: `pin.it` (only Pinterest can say
which pin it means, and pinless does not ask), a board's sections, ideas, topics.

### SoundCloud → soundcloak

| Link | Becomes |
|---|---|
| `/NAME/TRACK` | the same |
| `/NAME`, `/NAME/tracks` | `/NAME` |
| `/NAME/sets`, `albums`, `reposts`, `likes`, `popular-tracks`, `followers`, `following` | the same |
| `/NAME/sets/LIST` | the same |
| `on.soundcloud.com/CODE` | `/on/CODE` — soundcloak resolves it |

Hosts: `soundcloud.com`, `www.`, `m.`, `on.soundcloud.com`. Not supported: private tracks and
playlists (`…/s-…`: soundcloak shows none, and the secret stays where it was posted), search,
tags, charts, `/TRACK/recommended`, embeds (`w.soundcloud.com`). The position (`#t=`) is lost.

### What every link must pass

`http` or `https`, the platform's exact host (no lookalike, no trailing dot, no port, no
credentials), a path of the listed shape, identifiers of the platform's alphabet and length.
Nothing percent-encoded is decoded into a path. The answer's address is built from the
configured origin and the validated identifiers; a test mangles 40 000 links and checks that
none leaves the instance.

## Privacy

- The operator of an instance sees who opens what there (address, time, browser). For an
  instance you run, that is you. A public instance is a third party you choose to trust; the
  bot never chooses one, has no list of them and no fallback.
- The bot's answer is a message in the room like any other: the homeserver and the room's
  members see it, encrypted in an encrypted room.
- The bot keeps, per answered message, two event IDs, the room, a time, two flags and a
  fingerprint (a number) of what the answer shows, for 30 days and at most 50 000 rows
  (`store/link-bot.sqlite3`, `secure_delete`). No text, no link, no sender. Of a share link it
  keeps the gate's ID and the end time until then, never the link itself.
- The share gate learns that the bot wants a share for a site, not which page or for whom. For a
  public link of a private chat it learns the page (it lets nothing else through) and keeps it
  until the link ends; never for whom.
- A private chat's messages are two rows of the same kind. How many public links a person made
  within the last hour is in memory only.
- The log names event IDs and rooms, never a message's text or a link. At the start it names
  each service's platform, frontend and instance.
- No platform credentials exist in the bot. A frontend that uses an account (Nitter, Teapawt,
  optionally teapot) holds it itself; that is the instance operator's matter.

## What is and is not guaranteed

- A message is answered at most once. The answer's transaction ID is derived from the
  message's event ID, so a crash between sending and noting it down ends with the same answer,
  not a second one. This is at-most-once per message, not exactly-once: a message the bot first
  sees more than ten minutes late (a long outage) is not answered.
- Edits and deletions reach the answer for 24 hours after they were sent and while the answer's
  row is kept (30 days).
- A failed send is tried again with the same transaction ID.
- An answer somebody deleted stays deleted: the bot ends its share links and changes nothing
  when the message is edited. `!link` about the message brings a new answer.
- In an encrypted room, events sent in the clear are ignored. A message that could not be
  decrypted at first is answered when its key arrives within ten minutes.
- The bot relies on the homeserver to accept only authorised edits and redactions.
- Whether the frontend can show the content is not checked. An instance that is down, rate
  limited or outdated gives the reader an error page.

## Running it

```sh
cp config.toml.example config.toml      # then edit
cargo run -- config.toml
```

The Matrix store and `link-bot.sqlite3` are kept in `./store` (`STORE_PATH`). `Dockerfile`
builds the image as the fleet's other bots do (config at `/app/config/config.toml`, store at
`/app/store`; run it as an unprivileged user with the config read-only). Health: `link-bot --healthcheck` (mxbot-common's).

## Development

```sh
cargo test          # extraction, config, Matrix behaviour (mock homeserver)
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

| Module | What it holds |
|---|---|
| `src/extract.rs` | the links of a message (plain text and Matrix HTML) |
| `src/config.rs` | `[links]`, checked; which service answers in which room |
| `src/answer.rs` | which alternatives a message gets, and the notice's text |
| `src/handlers.rs` | messages, `!link`, edits, deletions |
| `src/private.rs` | private chats: who may, the two messages, the limit |
| `src/store.rs` | the ledger of answers, and of their shares (`mxbot_common::share`) |

From a link to its address on a frontend is `mxbot_common::frontends` (shared with radar-bot):
`recognise(url) → Content`, `route(content, frontend) → Route`, one file per platform, no I/O.
Its tests are the URL tables per frontend.

**Another link format.** Add the case to the platform's table in `src/frontends/tests.rs` there
(source, expected path), then to `recognise` in the platform's file. Read the frontend's router
first; a route the frontend does not serve is a broken answer.

**Another frontend for a platform.** A variant in `Frontend` (`frontends/mod.rs`), its routes in
the platform's `route`, a table in `tests.rs`. Where it shares another frontend's addresses, it
shares the arm (Nitter/Teapawt/teapot, Invidious/Piped).

**Another platform.** A variant in `Platform`, a file with host table, `recognise` and `route`,
its `Content` variants, tables in `tests.rs`. Nothing changes in this repository but the
example configuration: extraction and Matrix handling work on `Platform` and `Frontend`.

## Limits

- The routes are read from the frontends' sources; which of them were checked against running
  instances is in [docs/FRONTEND-RECOMMENDATIONS.md](docs/FRONTEND-RECOMMENDATIONS.md).
- German texts only.
- One frontend per platform; no choice per room and no second instance to fall back on.
- No short-link resolution in the bot, by design (see "What is rewritten").
