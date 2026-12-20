# Architecture review

Review of the first design (`HANDOVER.md`, `01`–`04` in this directory, kept unchanged) before
and during the implementation, 2026-12-20. What is not listed was taken over: a standalone bot
on mxbot-common, pure URL functions, validation before connecting, one quiet `m.notice` reply
with empty mentions in the message's thread, HTML-aware extraction that skips quotes, code and
spoilers, exact host tables, no network resolution, no credentials, no public defaults, logs
without text or links.

Each point: the proposal, the evidence, the decision, why, and what it changes.

## 1. Scope: seven platforms, not an Instagram pilot

**Proposed.** Instagram `/p` and `/reel` only; everything else deferred.
**Evidence.** The owner's requirements: all seven platforms from the start; support in the bot
is separate from which instances exist. The frontends' routers were read (see
`../FRONTEND-RECOMMENDATIONS.md`).
**Decision.** Seven platforms, eleven frontends, as typed adapters: `recognise(url) → Content`
per platform, `route(content, frontend) → Route` per frontend. Frontends with the same
addresses share an arm (Nitter/Teapawt, Invidious/Piped).
**Why.** What a link means is the platform's; where it goes is the frontend's. Two steps keep
"recognised", "transformable by this frontend" and "configured here" apart, as required.
**Impact.** A frontend that lacks a route returns none (Tokai profiles, lurk VODs); nothing is
guessed.

## 2. Configuration: services with modes, overridden per room

**Proposed.** Per service one origin and an explicit list of rooms; encrypted pilot rooms only.
**Evidence.** Required: `automatic` / `on_demand` / `disabled`, global defaults, overrides per
room, no deep hierarchy.
**Decision.** `[links.services.<platform>]` (frontend, url, mode) and `[links.rooms."<id>"]`
(`default`, per-platform mode). Order: room's platform setting, room's default, service's
mode; a disabled service is not switched on by a room's default. Which rooms the bot is in at
all stays mxbot-common's `[security]`.
**Why.** Three levels, one rule. A room list per service would have to be repeated seven times.
**Impact.** The bot answers in unencrypted rooms too; in an encrypted room it ignores cleartext
events (`require_encryption`).

## 3. Instance URL: ports and plain http are allowed

**Proposed.** HTTPS only, no port, no IP literal.
**Decision.** An origin with `https`, or `http` for an instance inside a private network
(logged as a warning); a port is allowed; no path, query, fragment or credentials; not a
platform's own host.
**Why.** The check exists to keep the answer on the operator's instance, and a port does not
weaken that. Self-hosted frontends on a house network are commonly `http://host:port`.
**Impact.** The operator is trusted to name a reachable instance.

## 4. Unknown query parameters are dropped, not a reason to reject

**Proposed.** Reject a link with any unrecognised parameter; keep `img_index` or skip.
**Evidence.** Share links from the apps carry changing tracking parameters (`igsh`, `si`,
`utm_*`, `rdt`, `share_id`, `is_from_webapp`, `pp`); rejecting them would miss most links
people actually paste.
**Decision.** The answer's address is built only from what was understood (typed identifiers
and the functional parameters `v`, `t`, `list`, `index`, `context`). Everything else is not
copied. A functional parameter that occurs twice makes the link ambiguous and is refused.
**Impact.** `img_index` is lost: Kittygram shows the whole post. Twitch `t=` is lost:
SafeTwitch has no such parameter.

## 5. Short links: passed to frontends that resolve them, never resolved here

**Proposed.** Reject all short and share links.
**Evidence.** Redlib serves `/r/SUB/s/CODE`, ProxiTok `/t/CODE` and `/@placeholder/video/CODE`,
Tokai `/CODE`: the frontend makes the request, from the instance, when a reader opens it.
**Decision.** Those are routed as they are. Instagram `/share/…` and `t.co` have no such route
and stay unsupported. The bot has no HTTP client of its own.
**Why.** Same privacy as any other answer, no fetcher, and the commonest mobile share forms of
Reddit and TikTok work.

## 6. The reply index: mxbot-common's ledger, not a JSON file

**Proposed.** `store/link-replies.json` (room, source, reply, expiry; 7 days, 4096 entries,
"stop new replies at capacity", a crash gap that leaves an orphan).
**Evidence.** `mxbot_common::ledger` is this register already (source → derived event, SQLite
table with `keep` and `max_rows`, a hold per source, transaction IDs derived from the source);
translate-bot uses it. `dispatch` hands an event whose handler was cut off over again.
**Decision.** One table `answers(source, room, event, created, asked, shows)` in
`link-bot.sqlite3`; 30 days, 50 000 rows, oldest go first.
**Why.**
- *Crash between send and record:* the handler runs again, sends with the same transaction ID,
  the homeserver returns the first event, the row is written. No orphan, no outbox.
- *Atomicity:* one SQLite row per answer instead of rewriting a file.
- *Concurrency:* the ledger's hold per source serialises a message, its edits and a `!link`.
- *Bound:* by age and by rows; at the bound the oldest answers lose edit-following, new
  messages are still answered.
- *Failed send:* nothing recorded; dispatch retries (three times in all) with the same
  transaction ID.
**Impact.** No second storage mechanism in the fleet. Not exactly-once: see the README.

## 7. Edits: the answer follows the message

**Proposed.** Any edit withdraws the answer; an edit that adds a link posts nothing.
**Decision.** On an edit the bot reads the message as the server has it now (the original and
the sender's newest edit) and sets the answer to match: posted, edited in place, withdrawn or
left. An edit of an unanswered message that brings no link costs no request. An unchanged
answer is not edited (a fingerprint of what it shows is kept).
**Why.** Fixing a typo should not delete a useful link, and a corrected link should not keep a
wrong answer. Reading the current state makes the handling idempotent, so edits arriving out
of order or twice converge without bookkeeping.
**Impact.** One or two requests to the homeserver per relevant edit. Only the original
sender's edits count; the sender is taken from the original event.

## 8. Withdrawal is keyed by the answer, not by the source

**Evidence.** `Ledger::redact` derives its transaction ID from source and part. After
withdraw → new answer → withdraw for one message, the second redaction would reuse the first
one's transaction ID and the homeserver could answer it without redacting.
**Decision.** `send::redact` with a key derived from the answer's event ID, then
`Ledger::forget`. A new answer after a withdrawal is sent with `Ledger::send_anew`.
**Impact.** None on mxbot-common; worth a look there for other users of `Ledger::redact`.

## 9. Start and replay: mxbot-common's ages, no wall-clock boundary

**Proposed.** A boundary taken after the initial sync, 120 s freshness, drop every resumed,
recovered or retried event, an in-memory suppression set for edits seen before their message.
**Decision.** Handlers are registered before the initial sync with `max_age` 10 minutes for
messages and commands, 24 hours for edits and deletions, and a 10-minute late-decryption
window. No history is read. A message that is not handed over live is read from the server as
it is now before it is answered, which covers an edit or deletion that passed first.
**Why.** A short restart loses nothing and cannot flood (ten minutes of one room's links);
answering twice is excluded by the ledger, not by dropping retries. The suppression set
becomes unnecessary.

## 10. No rate limiter

**Proposed.** Three answers per room and minute, in memory.
**Decision.** None. The bot posts at most one notice per human message and none for bots; a
flood needs a human flooding the room, which the notice does not make worse in kind.
`max_links` bounds one answer.
**Impact.** Revisit if a bridge is not in `ignore_users` and relays in bulk.

## 11. Extraction without three more crates

**Proposed.** `scraper`, `pulldown-cmark`, `linkify`.
**Decision.** `ruma-html` (already in the dependency tree through the SDK) for formatted
messages; a small scanner for plain text. An anchor counts by its `href`, never by its label,
so a label cannot misdirect the bot. A plain body is not parsed as Markdown: clients send
formatted text as HTML, and that is what is read.
**Impact.** Limits are 128 KiB per message, 64 links read, 2048 bytes per link.

## 12. On demand: one command

**Decision.** `!link` as a reply to a message, or with the link after it. Reactions were
rejected: they cannot carry a link and are not tied to a requester's intent as clearly; a
second mechanism has no benefit. An answer that was asked for keeps its on-demand services
when the message is edited (`asked`).

## Other projects looked at

LibRedirect's mappings were read in its source alongside the frontends' routers (redd.it,
i.redd.it, clips.twitch.tv, the tracking parameters it strips); they were not copied where a
frontend's own router disagreed. For the other projects this review relies on the first
investigation (`01-research.md`: `aosus/matrix-privacy-link-bot` in Python under AGPLv3 with
regex parsing and standalone `m.text` posts, the Discord/Matrix cleaner, ClearURLs' rules,
`url-cleaner`, `untrack-rs`) and did not re-read them: parameter cleaners keep the platform,
which is a different job, and since the answer is built only from understood parts (point 4)
no tracking-parameter dataset is needed. Nothing was found that fits the fleet's conventions
well enough to replace this small bot.
