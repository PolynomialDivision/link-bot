# link-bot · handover to Claude Fable

Research baseline 2026-12-20. Only design documents exist. There is no package, Git checkout for this bot, frontend installation or deployment authorization here. Preserve these files when setting up the independent repository. For about 34 residents, success means a useful account-free alternative with minimal room noise.

## Requirements

Standalone Rust Matrix bot using mxbot-common, deployment in house-infra. Keep original messages intact. Never impersonate users, embed local domains or room IDs, handle OIDC/Rauthy, host social credentials, purchase accounts or bypass access restrictions. Support configured house and external destinations. Transform locally, avoid needless third-party disclosure. One useful response at most per original, no restart floods, no loops or success chatter. Research authorization does not cover implementation, configuration changes, live messages or deployment.

## Recommended first implementation

1. Read [repository evidence and exact revisions](02-existing-infrastructure.md). Start from matrixbots/translate-bot/src/main.rs, its no-catch-up branch and inbound tests. Use matrixbots/mxbot-common/src/{bot,dispatch,format,send,persist}.rs unchanged. Infrastructure has its own AGENTS.md.
2. Review [frontend findings](01-research.md). First code target is Instagram /p and /reel to Kittygram, disabled until separately tested without platform login or operator cookies. Rimgo later if needed. YouTube only on future explicit demand. Defer Reddit, TikTok and Twitch. Avoid X account operations. No public defaults.
3. Follow [architecture and config](03-architecture.md). Explicit encrypted room opt-in, HTML-aware extraction, typed URL adapter, German m.notice reply with empty mentions in the existing conversation. Default to silence. Common inbound SQLite and stable transaction IDs handle ordinary replay. A bounded seven-day JSON index lets the bot withdraw its own reply after observed edits or deletions. No second database or resolver.
4. Follow [ordered commits, tests and commands](04-implementation-plan.md). Establish configuration, adapter, extraction and rendering before dispatch, cleanup, packaging and separate infrastructure preparation. Keep optional work out of the first release.

## Independent review before coding

Check baseline drift in the common library and SDK lock, especially encryption guards, initial sync ordering, admin bypass, retries and thread serialization. Try to invalidate the proposed policy with misleading anchors, a delayed key after a deletion, a crash after server acceptance and a replay after restart. Never promise exactly-once delivery, invisible notifications or complete erasure. Assess whether the proposed cleanup index is worth its retention and crash gap. Removing it sacrifices post-restart withdrawal.

No client/device tests or platform playback tests were performed. Recheck the selected release, terms, media origins, account requirements, rate limits, proxy return URL and preview requests before authorizing a destination. Stop if the only way forward needs social accounts or access-control workarounds.

**Operator decisions before rollout** — authorize a separately tested destination and consenting pilot room, or leave disabled. Any external host needs explicit trust review. The proposed conservative defaults need no expansion decision to begin an independently authorized implementation.
