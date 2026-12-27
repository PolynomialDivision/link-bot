//! What the bot answers and what not, against the mock homeserver, received as `main`
//! receives.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use mxbot_common::{
    dispatch::Inbound,
    matrix_sdk::ruma::{
        event_id,
        events::{room::message::RoomMessageEventContentWithoutRelation, AnySyncTimelineEvent},
        serde::Raw,
        EventId, MilliSecondsSinceUnixEpoch, RoomId, TransactionId, UserId,
    },
    testing::{closed_state, Homeserver, Sent, ShareGate, GATE_TOKEN},
    testing::{events, quick_retries, sdk_test::event_factory::EventFactory, security, wiremock},
};
use serde_json::{json, Value};

use crate::{config::LinksConfig, handlers::State, inbound, store::Store};

mod private;

const ROOM: &str = "!house:example.org";
const OFF: &str = "!off:example.org";
const ASKED: &str = "!asked:example.org";
const ALICE: &str = "@alice:example.org";
const BOB: &str = "@bob:example.org";

const REEL: &str = "https://www.instagram.com/reel/ABC123/?igsh=dHJhY2tpbmc=";
const REEL_ALT: &str = "https://ig.example.org/reel/ABC123";
const POST: &str = "https://www.instagram.com/p/XYZ789/";
const POST_ALT: &str = "https://ig.example.org/p/XYZ789";
const THREAD: &str = "https://www.reddit.com/r/rust/comments/1abcde/a_title/";
const THREAD_ALT: &str = "https://rd.example.org/r/rust/comments/1abcde";
const VIDEO: &str = "https://youtu.be/dQw4w9WgXcQ?si=abc&t=43";
const VIDEO_ALT: &str = "https://yt.example.org/watch?v=dQw4w9WgXcQ&t=43";

/// Instagram and Reddit answer on their own, YouTube when asked; one room is off, one
/// answers only when asked; a bridge is never answered.
const LINKS: &str = r#"
    ignore_users = ["@bridge:example.org"]
    max_links = 3

    [services.instagram]
    frontend = "kittygram"
    url = "https://ig.example.org"
    mode = "automatic"

    [services.reddit]
    frontend = "redlib"
    url = "https://rd.example.org"
    mode = "automatic"

    [services.youtube]
    frontend = "invidious"
    url = "https://yt.example.org"
    mode = "on_demand"

    [rooms."!off:example.org"]
    default = "disabled"

    [rooms."!asked:example.org"]
    default = "on_demand"
"#;

/// The edits the bench delivered, served at `/relations/<target>/m.replace` as a homeserver
/// serves them.
#[derive(Clone, Default)]
struct Edits(Arc<Mutex<HashMap<String, Vec<Value>>>>);

impl wiremock::Respond for Edits {
    fn respond(&self, request: &wiremock::Request) -> wiremock::ResponseTemplate {
        let path = request.url.path().replace("%24", "$");
        let target = path
            .split("/relations/")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default();
        let chunk = self
            .0
            .lock()
            .unwrap()
            .get(target)
            .cloned()
            .unwrap_or_default();
        wiremock::ResponseTemplate::new(200).set_body_json(json!({ "chunk": chunk }))
    }
}

struct Bench {
    server: Homeserver,
    state: State,
    inbound: Inbound,
    edits: Edits,
    store_dir: std::path::PathBuf,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store_dir);
    }
}

fn room(id: &str) -> &RoomId {
    <&RoomId>::try_from(id).unwrap()
}

fn from(sender: &str) -> EventFactory {
    from_in(ROOM, sender)
}

fn from_in(room_id: &str, sender: &str) -> EventFactory {
    events(room(room_id), &UserId::parse(sender).unwrap())
}

/// A text message of `sender` in the house's room.
fn said(sender: &str, id: &str, text: &str) -> Raw<AnySyncTimelineEvent> {
    from(sender)
        .text_msg(text)
        .event_id(<&EventId>::try_from(id).unwrap())
        .into_raw_sync()
}

/// `sender`'s edit `id` of `target` to `text`.
fn edit(sender: &str, id: &str, target: &str, text: &str) -> Raw<AnySyncTimelineEvent> {
    edit_from(from(sender), id, target, text)
}

fn edit_from(from: EventFactory, id: &str, target: &str, text: &str) -> Raw<AnySyncTimelineEvent> {
    from.text_msg(format!("* {text}"))
        .edit(
            <&EventId>::try_from(target).unwrap(),
            RoomMessageEventContentWithoutRelation::text_plain(text),
        )
        .event_id(<&EventId>::try_from(id).unwrap())
        .into_raw_sync()
}

fn redaction(sender: &str, id: &str, target: &str) -> Raw<AnySyncTimelineEvent> {
    from(sender)
        .redaction(<&EventId>::try_from(target).unwrap())
        .event_id(<&EventId>::try_from(id).unwrap())
        .into_raw_sync()
}

/// An event as its JSON (what the factory has no word for).
fn raw(id: &str, sender: &str, content: Value) -> Raw<AnySyncTimelineEvent> {
    serde_json::from_value(json!({
        "type": "m.room.message",
        "event_id": id,
        "sender": sender,
        "origin_server_ts": u64::from(MilliSecondsSinceUnixEpoch::now().0),
        "content": content,
    }))
    .unwrap()
}

async fn link_bot() -> Bench {
    link_bot_with("").await
}

/// The bot with `more` in its `[links]`.
async fn link_bot_with(more: &str) -> Bench {
    link_bot_as(
        "admin_users = [\"@admin:example.org\"]\nallowed_rooms = \"all\"",
        "",
        more,
    )
    .await
}

/// The bot with `rooms` in its `[security]`; in its `[links]` `keys`, and `more` tables.
async fn link_bot_as(rooms: &str, keys: &str, more: &str) -> Bench {
    let server = Homeserver::new().await;
    let store_dir = std::env::temp_dir().join(format!("link-inbound-{}", TransactionId::new()));
    let bot = server
        .start_bot(&store_dir, &security(rooms))
        .await
        .unwrap();
    for id in [ROOM, OFF, ASKED] {
        server.join(&bot, room(id)).await;
    }
    server.accept_sends().await;
    server.serves_what_it_made().await;
    let edits = Edits::default();
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(
            r"/relations/[^/]+/m\.replace",
        ))
        .respond_with(edits.clone())
        .mount(server.server().server())
        .await;
    // no direct chat the bot knows of (Homeserver::direct makes one)
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex("/account_data/m.direct$"))
        .respond_with(mxbot_common::testing::matrix_error(404, "M_NOT_FOUND"))
        .mount(server.server().server())
        .await;
    let links = toml::from_str::<LinksConfig>(&format!("{keys}\n{LINKS}\n{more}"))
        .unwrap()
        .checked()
        .unwrap();
    let state = State::new(bot, links, Store::in_memory());
    let inbound = inbound(&state).start().await.unwrap();
    Bench {
        server,
        state,
        inbound,
        edits,
        store_dir,
    }
}

impl Bench {
    /// `events` in the house's room, one sync, handled.
    async fn deliver(&self, events: Vec<Raw<AnySyncTimelineEvent>>) {
        self.deliver_in(ROOM, events).await;
    }

    async fn deliver_in(&self, room_id: &str, events: Vec<Raw<AnySyncTimelineEvent>>) {
        for event in &events {
            let mut event: Value = event.deserialize_as_unchecked().unwrap();
            let relation = &event["content"]["m.relates_to"];
            if relation["rel_type"] == "m.replace" {
                let target = relation["event_id"].as_str().unwrap().to_owned();
                event["room_id"] = Value::from(room_id);
                self.edits
                    .0
                    .lock()
                    .unwrap()
                    .entry(target)
                    .or_default()
                    .push(event);
            }
        }
        self.server
            .deliver(&self.state.bot.client, &self.inbound, room(room_id), events)
            .await;
    }

    async fn sent(&self) -> Vec<Sent> {
        self.server.sent().await
    }

    /// The bot's sends as `(type, relation, what it relates to or removes, body)`.
    async fn sends(&self) -> Vec<(String, String, String, String)> {
        self.sent()
            .await
            .iter()
            .map(|sent| {
                let about = sent
                    .redacts()
                    .or(sent.relates_to())
                    .or(sent.in_reply_to())
                    .unwrap_or_default();
                let body = sent.content["m.new_content"]["body"]
                    .as_str()
                    .unwrap_or(sent.body());
                (
                    sent.event_type.clone(),
                    sent.rel_type().unwrap_or_default().to_owned(),
                    about.to_owned(),
                    body.to_owned(),
                )
            })
            .collect()
    }

    /// The bot's process ended and started again on the same store.
    async fn restarted(mut self) -> Bench {
        self.inbound.abort();
        self.state = State::new(
            self.state.bot.clone(),
            (*self.state.links).clone(),
            self.state.store.clone(),
        );
        self.inbound = inbound(&self.state).start().await.unwrap();
        self
    }
}

fn one(alternative: &str, label: &str) -> String {
    format!("{label} ↗ {alternative}")
}

fn message(relation: &str, about: &str, body: &str) -> (String, String, String, String) {
    (
        "m.room.message".to_owned(),
        relation.to_owned(),
        about.to_owned(),
        body.to_owned(),
    )
}

fn removal(of: &str) -> (String, String, String, String) {
    (
        "m.room.redaction".to_owned(),
        String::new(),
        of.to_owned(),
        String::new(),
    )
}

#[tokio::test]
async fn a_link_gets_one_quiet_notice_in_reply() {
    let bench = link_bot().await;
    bench
        .deliver(vec![said(
            ALICE,
            "$m",
            &format!("Schaut euch mal diesen süßen Frosch an!\n{REEL}"),
        )])
        .await;
    let sent = bench.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        sent[0].content,
        json!({
            "msgtype": "m.notice",
            "body": format!("Instagram ↗ {REEL_ALT}"),
            "format": "org.matrix.custom.html",
            "formatted_body": format!("<a href=\"{REEL_ALT}\">Instagram ↗</a>"),
            "m.mentions": {},
            "m.relates_to": { "m.in_reply_to": { "event_id": "$m" } },
        })
    );
    // kept: the two events and the room, nothing of what was said
    assert_eq!(
        bench.state.store.rows(),
        [(
            "$m".to_owned(),
            ROOM.to_owned(),
            "$sent-1".to_owned(),
            false
        )]
    );
}

#[tokio::test]
async fn what_is_not_answered() {
    let bench = link_bot().await;
    let own = bench.state.bot.user_id.to_string();
    let two_days_ago = from(ALICE)
        .server_ts(u64::from(MilliSecondsSinceUnixEpoch::now().0) - 2 * 24 * 3600 * 1000);
    bench
        .deliver(vec![
            said(ALICE, "$none", "Guten Morgen zusammen!"),
            said(ALICE, "$other", "https://example.org/reel/ABC123/"),
            said(
                ALICE,
                "$unsupported",
                "https://www.instagram.com/stories/alice/123/",
            ),
            // the alternative itself, and a link together with its alternative
            said(ALICE, "$alternative", REEL_ALT),
            said(ALICE, "$both", &format!("{REEL} oder {REEL_ALT}")),
            // a service that answers on demand
            said(ALICE, "$on-demand", VIDEO),
            said("@bridge:example.org", "$ignored", REEL),
            said(&own, "$own", REEL),
            from(ALICE)
                .notice(REEL)
                .event_id(event_id!("$notice"))
                .into_raw_sync(),
            from(ALICE)
                .emote(REEL)
                .event_id(event_id!("$emote"))
                .into_raw_sync(),
            two_days_ago
                .text_msg(REEL)
                .event_id(event_id!("$old"))
                .into_raw_sync(),
            said(ALICE, "$quoted", &format!("> {REEL}\nstimmt")),
            from(ALICE)
                .text_html(
                    format!("`{REEL}`"),
                    format!("<code>{REEL}</code><blockquote>{POST}</blockquote>"),
                )
                .event_id(event_id!("$code"))
                .into_raw_sync(),
        ])
        .await;
    bench
        .deliver_in(
            OFF,
            vec![
                from_in(OFF, ALICE)
                    .text_msg(REEL)
                    .event_id(event_id!("$off"))
                    .into_raw_sync(),
                from_in(OFF, ALICE)
                    .text_msg(format!("!link {REEL}"))
                    .event_id(event_id!("$off-asked"))
                    .into_raw_sync(),
            ],
        )
        .await;
    bench
        .deliver_in(
            ASKED,
            vec![from_in(ASKED, ALICE)
                .text_msg(REEL)
                .event_id(event_id!("$asked-room"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(bench.sends().await, []);
    assert!(bench.state.store.rows().is_empty());
}

#[tokio::test]
async fn several_links_make_one_answer_each_once() {
    let bench = link_bot().await;
    bench
        .deliver(vec![said(
            ALICE,
            "$m",
            &format!(
                "{REEL} und {THREAD}, dann {POST} und nochmal {REEL} sowie https://redd.it/2zzzzz"
            ),
        )])
        .await;
    let sent = bench.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    // in the links' order, numbered per platform, at most max_links
    assert_eq!(
        sent[0].body(),
        format!("Instagram 1 ↗ {REEL_ALT}\nReddit ↗ {THREAD_ALT}\nInstagram 2 ↗ {POST_ALT}")
    );
    assert_eq!(
        sent[0].content["formatted_body"],
        format!(
            "<a href=\"{REEL_ALT}\">Instagram 1 ↗</a> · \
             <a href=\"{THREAD_ALT}\">Reddit ↗</a> · <a href=\"{POST_ALT}\">Instagram 2 ↗</a>"
        )
    );
}

#[tokio::test]
async fn a_formatted_message_is_read_once_and_escaped() {
    let bench = link_bot().await;
    let comment =
        "https://old.reddit.com/r/rust/comments/1abcde/t/kxyz12/?context=3&utm_source=share";
    bench
        .deliver(vec![from(ALICE)
            .text_html(
                format!("[hier]({comment}) {REEL}"),
                format!(
                    "<a href=\"{}\">hier &lt;b&gt;</a> <a href=\"{REEL}\">{REEL}</a>",
                    comment.replace('&', "&amp;")
                ),
            )
            .event_id(event_id!("$m"))
            .into_raw_sync()])
        .await;
    let sent = bench.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        sent[0].content["formatted_body"],
        format!(
            "<a href=\"https://rd.example.org/r/rust/comments/1abcde/_/kxyz12?context=3\">Reddit ↗</a> · \
             <a href=\"{REEL_ALT}\">Instagram ↗</a>"
        )
    );
}

#[tokio::test]
async fn a_reply_is_answered_for_its_own_links_only() {
    let bench = link_bot().await;
    bench
        .deliver(vec![
            // a rich reply quoting a message with a link, with nothing of its own
            raw("$reply", BOB, json!({
                "msgtype": "m.text",
                "body": format!("> <{ALICE}> {REEL}\n\nsüß!"),
                "format": "org.matrix.custom.html",
                "formatted_body": format!(
                    "<mx-reply><blockquote><a href=\"https://matrix.to/#/{ROOM}/$m\">In reply to</a> \
                     <a href=\"https://matrix.to/#/{ALICE}\">{ALICE}</a><br><a href=\"{REEL}\">{REEL}</a></blockquote></mx-reply>süß!"
                ),
                "m.relates_to": { "m.in_reply_to": { "event_id": "$m" } },
            })),
            // a reply with a link of its own
            raw("$reply-with", BOB, json!({
                "msgtype": "m.text",
                "body": format!("> <{ALICE}> {REEL}\n\nkennst du {POST}"),
                "m.relates_to": { "m.in_reply_to": { "event_id": "$m" } },
            })),
        ])
        .await;
    assert_eq!(
        bench.sends().await,
        [message("", "$reply-with", &one(POST_ALT, "Instagram"))]
    );
}

#[tokio::test]
async fn in_a_thread_the_answer_stays_in_the_thread() {
    let bench = link_bot().await;
    bench
        .deliver(vec![from(ALICE)
            .text_msg(REEL)
            .in_thread(event_id!("$root"), event_id!("$latest"))
            .event_id(event_id!("$m"))
            .into_raw_sync()])
        .await;
    let sent = bench.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        sent[0].content["m.relates_to"],
        json!({
            "rel_type": "m.thread",
            "event_id": "$root",
            "m.in_reply_to": { "event_id": "$m" },
        })
    );
}

#[tokio::test]
async fn the_same_message_again_is_answered_once() {
    let bench = link_bot().await;
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    bench
        .deliver(vec![said(ALICE, "$m", REEL), said(ALICE, "$m", REEL)])
        .await;
    let bench = bench.restarted().await;
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    assert_eq!(
        bench.sends().await,
        [message("", "$m", &one(REEL_ALT, "Instagram"))]
    );
}

#[tokio::test]
async fn an_answer_sent_but_not_kept_is_the_same_message_when_sent_again() {
    let bench = link_bot().await;
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    // as after a crash between the send and keeping it: the message comes to its handler again
    bench.state.store.answers.forget("$m").await.unwrap();
    let room = bench.state.bot.client.get_room(room(ROOM)).unwrap();
    bench
        .inbound
        .hand_over_again(&room, event_id!("$m"))
        .await
        .unwrap();
    bench.inbound.settled().await;
    let sends = bench.server.requests_to("/send/").await;
    assert_eq!(sends.len(), 2);
    // the same transaction: the homeserver answers with the message it made the first time
    assert_eq!(sends[0].url.path(), sends[1].url.path());
    assert_eq!(
        bench.state.store.rows(),
        [(
            "$m".to_owned(),
            ROOM.to_owned(),
            "$sent-1".to_owned(),
            false
        )]
    );
}

#[tokio::test]
async fn a_send_that_fails_keeps_nothing_and_goes_out_later() {
    quick_retries();
    let bench = link_bot().await;
    // the homeserver takes no message for a while
    let away = mxbot_common::testing::Away::default();
    wiremock::Mock::given(away.clone())
        .and(wiremock::matchers::path_regex("/send/"))
        .respond_with(mxbot_common::testing::matrix_error(503, "M_UNKNOWN"))
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    away.set(true);
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    assert!(bench.state.store.rows().is_empty());
    away.set(false);
    // the pipeline's retry, here by hand
    let room = bench.state.bot.client.get_room(room(ROOM)).unwrap();
    bench
        .inbound
        .hand_over_again(&room, event_id!("$m"))
        .await
        .unwrap();
    bench.inbound.settled().await;
    assert_eq!(bench.state.store.rows().len(), 1);
    let transactions: std::collections::HashSet<String> = bench
        .server
        .requests_to("/send/")
        .await
        .iter()
        .map(|request| request.url.path().to_owned())
        .collect();
    assert_eq!(transactions.len(), 1, "every try is the same transaction");
}

#[tokio::test]
async fn an_edit_changes_the_answer_in_place() {
    let bench = link_bot().await;
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    bench
        .deliver(vec![
            // the same link in other words: nothing to change
            edit(ALICE, "$e1", "$m", &format!("Frosch! {REEL}")),
            // not the sender's edit
            edit(BOB, "$e-bob", "$m", POST),
        ])
        .await;
    assert_eq!(bench.sends().await.len(), 1);
    bench
        .deliver(vec![edit(ALICE, "$e2", "$m", &format!("Frosch! {POST}"))])
        .await;
    assert_eq!(
        bench.sends().await[1..],
        [message("m.replace", "$sent-1", &one(POST_ALT, "Instagram"))]
    );
    // also after a restart
    let bench = bench.restarted().await;
    bench.deliver(vec![edit(ALICE, "$e3", "$m", THREAD)]).await;
    assert_eq!(
        bench.sends().await[2..],
        [message("m.replace", "$sent-1", &one(THREAD_ALT, "Reddit"))]
    );
    assert_eq!(bench.state.store.rows().len(), 1);
}

#[tokio::test]
async fn an_edit_without_links_takes_the_answer_away_and_one_with_brings_it() {
    let bench = link_bot().await;
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    bench
        .deliver(vec![edit(ALICE, "$e1", "$m", "doch nicht")])
        .await;
    assert_eq!(bench.sends().await[1..], [removal("$sent-1")]);
    assert!(bench.state.store.rows().is_empty());

    // a link again: a new answer, not the one taken away. (Two requests: the homeserver
    // answers the first with the old message, which the bot sees is gone.)
    bench.deliver(vec![edit(ALICE, "$e2", "$m", POST)]).await;
    let sends = bench.sends().await;
    assert_eq!(
        sends[2..],
        vec![message("", "$m", &one(POST_ALT, "Instagram")); 2]
    );
    let rows = bench.state.store.rows();
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].2, "$sent-1");

    // and that one goes by a request of its own
    bench
        .deliver(vec![edit(ALICE, "$e3", "$m", "nichts")])
        .await;
    assert_eq!(bench.sends().await[4..], [removal(&rows[0].2)]);
    let removals = bench.server.requests_to("/redact/").await;
    assert_ne!(removals[0].url.path(), removals[1].url.path());
}

#[tokio::test]
async fn an_edit_brings_the_first_link_of_a_message() {
    let bench = link_bot().await;
    bench
        .deliver(vec![
            from(ALICE)
                .text_msg("gleich")
                .in_thread(event_id!("$root"), event_id!("$latest"))
                .event_id(event_id!("$m"))
                .into_raw_sync(),
            said(ALICE, "$plain", "nichts"),
        ])
        .await;
    bench
        .deliver(vec![
            edit(ALICE, "$e1", "$m", REEL),
            edit(BOB, "$e-bob", "$plain", REEL),
            edit(ALICE, "$e-none", "$plain", "immer noch nichts"),
        ])
        .await;
    let sent = bench.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    // in the original's thread, as an answer to the original
    assert_eq!(sent[0].relates_to(), Some("$root"));
    assert_eq!(sent[0].in_reply_to(), Some("$m"));
    assert_eq!(sent[0].body(), one(REEL_ALT, "Instagram"));
    // an edit without a link costs no request; Bob's had one, and the server was asked whose
    // message it edits
    assert_eq!(bench.server.requests_to("/relations/").await.len(), 2);
}

#[tokio::test]
async fn an_older_edit_that_comes_last_does_not_win() {
    let bench = link_bot().await;
    let now = u64::from(MilliSecondsSinceUnixEpoch::now().0);
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    bench
        .deliver(vec![edit_from(
            from(ALICE).server_ts(now - 1000),
            "$newer",
            "$m",
            POST,
        )])
        .await;
    // its key came late, say
    bench
        .deliver(vec![edit_from(
            from(ALICE).server_ts(now - 60_000),
            "$older",
            "$m",
            THREAD,
        )])
        .await;
    assert_eq!(
        bench.sends().await[1..],
        [message("m.replace", "$sent-1", &one(POST_ALT, "Instagram"))]
    );
}

#[tokio::test]
async fn a_message_that_comes_after_its_edit_is_answered_as_it_reads_now() {
    let bench = link_bot().await;
    let original = said(ALICE, "$m", REEL);
    bench.deliver(vec![original.clone()]).await;
    bench.state.store.answers.forget("$m").await.unwrap();
    bench.edits.0.lock().unwrap().insert(
        "$m".to_owned(),
        vec![edit(ALICE, "$e", "$m", POST)
            .deserialize_as_unchecked()
            .unwrap()],
    );
    // handed over once more (as one decrypted late is): read from the server, edits and all
    let room = bench.state.bot.client.get_room(room(ROOM)).unwrap();
    bench
        .inbound
        .hand_over_again(&room, event_id!("$m"))
        .await
        .unwrap();
    bench.inbound.settled().await;
    let rows = bench.state.store.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        bench.sent().await.last().unwrap().body(),
        one(POST_ALT, "Instagram")
    );
}

#[tokio::test]
async fn a_deleted_message_loses_its_answer() {
    let bench = link_bot().await;
    bench
        .deliver(vec![
            said(ALICE, "$m", REEL),
            said(ALICE, "$none", "nichts"),
        ])
        .await;
    bench
        .deliver(vec![
            redaction(ALICE, "$r-none", "$none"),
            redaction(ALICE, "$r-unknown", "$never-seen"),
        ])
        .await;
    // the same event ID named in another room is not this room's message
    bench
        .deliver_in(
            OFF,
            vec![from_in(OFF, ALICE)
                .redaction(event_id!("$m"))
                .event_id(event_id!("$r-elsewhere"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(bench.sends().await.len(), 1);
    bench
        .deliver(vec![redaction("@moderator:example.org", "$r", "$m")])
        .await;
    assert_eq!(bench.sends().await[1..], [removal("$sent-1")]);
    assert!(bench.state.store.rows().is_empty());
    // again (a replay): nothing more
    bench.deliver(vec![redaction(ALICE, "$r2", "$m")]).await;
    assert_eq!(bench.sends().await.len(), 2);
}

#[tokio::test]
async fn link_as_a_reply_shows_what_answers_on_demand() {
    let bench = link_bot().await;
    bench.deliver(vec![said(ALICE, "$video", VIDEO)]).await;
    assert_eq!(bench.sends().await, []);
    bench
        .deliver(vec![from(BOB)
            .text_msg("!link")
            .reply_to(event_id!("$video"))
            .event_id(event_id!("$ask"))
            .into_raw_sync()])
        .await;
    // the answer is to the message with the link, where everyone finds it
    assert_eq!(
        bench.sends().await,
        [message("", "$video", &one(VIDEO_ALT, "YouTube"))]
    );
    assert_eq!(
        bench.state.store.rows(),
        [(
            "$video".to_owned(),
            ROOM.to_owned(),
            "$sent-1".to_owned(),
            true
        )]
    );

    // asked again: said once, nothing sent twice
    bench
        .deliver(vec![from(BOB)
            .text_msg("!link")
            .reply_to(event_id!("$video"))
            .event_id(event_id!("$ask-again"))
            .into_raw_sync()])
        .await;
    assert_eq!(
        bench.sends().await[1..],
        [message("", "$ask-again", crate::answer::told::THERE)]
    );

    // an edit of the message keeps what was asked for
    bench
        .deliver(vec![edit(
            ALICE,
            "$e",
            "$video",
            "https://www.youtube.com/shorts/AAAAAAAAAAA",
        )])
        .await;
    assert_eq!(
        bench.sends().await[2..],
        [message(
            "m.replace",
            "$sent-1",
            &one("https://yt.example.org/watch?v=AAAAAAAAAAA", "YouTube")
        )]
    );
}

#[tokio::test]
async fn link_adds_what_answers_on_demand_to_an_answer_that_is_there() {
    let bench = link_bot().await;
    bench
        .deliver(vec![said(ALICE, "$m", &format!("{REEL} {VIDEO}"))])
        .await;
    assert_eq!(
        bench.sends().await,
        [message("", "$m", &one(REEL_ALT, "Instagram"))]
    );
    bench
        .deliver(vec![from(BOB)
            .text_msg("!link")
            .reply_to(event_id!("$m"))
            .event_id(event_id!("$ask"))
            .into_raw_sync()])
        .await;
    assert_eq!(
        bench.sends().await[1..],
        [message(
            "m.replace",
            "$sent-1",
            &format!("Instagram ↗ {REEL_ALT}\nYouTube ↗ {VIDEO_ALT}")
        )]
    );
    assert!(bench.state.store.rows()[0].3);
}

#[tokio::test]
async fn link_with_a_link_and_link_with_nothing() {
    let bench = link_bot().await;
    bench
        .deliver(vec![
            said(ALICE, "$with", &format!("!link {VIDEO}")),
            said(ALICE, "$alone", "!link"),
            said(ALICE, "$nothing", "!link https://example.org/nothing"),
            from(ALICE)
                .text_msg("!link")
                .reply_to(event_id!("$never-seen"))
                .event_id(event_id!("$gone"))
                .into_raw_sync(),
            said("@bridge:example.org", "$ignored", &format!("!link {VIDEO}")),
            // about a message of someone who is never answered
            said("@bridge:example.org", "$bridged", VIDEO),
            from(ALICE)
                .text_msg("!link")
                .reply_to(event_id!("$bridged"))
                .event_id(event_id!("$about-bridged"))
                .into_raw_sync(),
        ])
        .await;
    use crate::answer::told;
    assert_eq!(
        bench.sends().await,
        [
            message("", "$with", &one(VIDEO_ALT, "YouTube")),
            message("", "$alone", told::USAGE),
            message("", "$nothing", told::NOTHING),
            message("", "$gone", told::NOTHING),
            message("", "$about-bridged", told::NOTHING),
        ]
    );
    // every one of them a notice that names nobody
    for sent in bench.sent().await {
        assert_eq!(sent.content["msgtype"], "m.notice");
        assert_eq!(sent.content["m.mentions"], json!({}));
    }
}

#[tokio::test]
async fn a_room_answers_as_its_own_settings_say() {
    let bench = link_bot().await;
    bench
        .deliver_in(
            ASKED,
            vec![
                from_in(ASKED, ALICE)
                    .text_msg(REEL)
                    .event_id(event_id!("$m"))
                    .into_raw_sync(),
                from_in(ASKED, BOB)
                    .text_msg("!link")
                    .reply_to(event_id!("$m"))
                    .event_id(event_id!("$ask"))
                    .into_raw_sync(),
            ],
        )
        .await;
    let sent = bench.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].room, room(ASKED));
    assert_eq!(sent[0].in_reply_to(), Some("$m"));
}

/// The bot with a share gate that knows `ROOM`, whose state is `state`.
async fn sharing_bot(state: &[Value]) -> (Bench, ShareGate) {
    let gate = ShareGate::start().await;
    let bench = link_bot_with(&format!("[share]\n{}", gate.config(&[room(ROOM)]))).await;
    for id in [ROOM, OFF, ASKED] {
        bench.server.room_state(room(id), state).await;
    }
    (bench, gate)
}

/// `alternative` (on `site`) as the `number`th share the gate made.
fn shared(number: usize, alternative: &str) -> String {
    let (site, path) = alternative
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .unwrap();
    format!("{}/{path}", ShareGate::base(number, site))
}

/// The gate's IDs in the bot's database, none of them to be ended.
fn registered(numbers: &[usize]) -> Vec<(String, bool)> {
    let id = |number: &usize| (ShareGate::id(*number), false);
    numbers.iter().map(id).collect()
}

#[tokio::test]
async fn in_a_named_closed_room_the_links_are_share_links() {
    let (bench, gate) = sharing_bot(&closed_state()).await;
    bench
        .deliver(vec![said(ALICE, "$m", &format!("{REEL} {THREAD} {POST}"))])
        .await;
    // one share per site; labels and layout as ever
    let sent = bench.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    let (ig, rd) = (gate.newest("ig.example.org"), gate.newest("rd.example.org"));
    let (reel, thread, post) = (
        shared(ig, REEL_ALT),
        shared(rd, THREAD_ALT),
        shared(ig, POST_ALT),
    );
    assert_eq!(
        sent[0].body(),
        format!("Instagram 1 ↗ {reel}\nReddit ↗ {thread}\nInstagram 2 ↗ {post}")
    );
    assert_eq!(
        sent[0].content["formatted_body"],
        format!(
            "<a href=\"{reel}\">Instagram 1 ↗</a> · <a href=\"{thread}\">Reddit ↗</a> · \
             <a href=\"{post}\">Instagram 2 ↗</a>"
        )
    );
    assert_eq!(gate.made().len(), 2);
    assert_eq!(bench.state.store.share_rows(), registered(&[1, 2]));

    // asked for: the same
    bench
        .deliver(vec![said(BOB, "$ask", &format!("!link {VIDEO}"))])
        .await;
    assert_eq!(
        bench.sends().await[1..],
        [message("", "$ask", &one(&shared(3, VIDEO_ALT), "YouTube"))]
    );

    // kept: the shares' IDs, nothing that opens anything
    let bytes = bench.state.store.bytes();
    let has = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(has(&ShareGate::id(1)));
    for hidden in [&ShareGate::secret(1), GATE_TOKEN, "~share", "ig.example"] {
        assert!(!has(hidden), "{hidden}");
    }
}

#[tokio::test]
async fn any_other_room_gets_the_plain_links() {
    let without = |at: usize| {
        let mut state = closed_state();
        state.remove(at);
        state
    };
    let with = |at: usize, content: Value| {
        let mut state = closed_state();
        state[at]["content"] = content;
        state
    };
    for state in [
        with(0, json!({"join_rule": "public"})),
        without(1),
        with(2, json!({"history_visibility": "world_readable"})),
    ] {
        let (bench, gate) = sharing_bot(&state).await;
        bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
        assert_eq!(
            bench.sends().await,
            [message("", "$m", &one(REEL_ALT, "Instagram"))],
            "{state:?}"
        );
        assert!(gate.made().is_empty());
    }
    // closed, and not named in [links.share]
    let (bench, gate) = sharing_bot(&closed_state()).await;
    bench
        .deliver_in(
            ASKED,
            vec![from_in(ASKED, ALICE)
                .text_msg(format!("!link {REEL}"))
                .event_id(event_id!("$m"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(
        bench.sends().await,
        [message("", "$m", &one(REEL_ALT, "Instagram"))]
    );
    assert!(gate.made().is_empty() && bench.state.store.share_rows().is_empty());
}

#[tokio::test]
async fn without_a_share_the_answer_goes_out_all_the_same() {
    let (bench, gate) = sharing_bot(&closed_state()).await;
    for (at, status) in [404, 429, 503].into_iter().enumerate() {
        gate.fails(Some(status));
        let id = format!("$m{at}");
        bench.deliver(vec![said(ALICE, &id, REEL)]).await;
        assert_eq!(
            bench.sends().await[at..],
            [message("", &id, &one(REEL_ALT, "Instagram"))]
        );
    }
    gate.fails(None);
    // one site is not gated: its link stays plain, the other's is a share link
    gate.does_not_know("ig.example.org");
    bench
        .deliver(vec![said(ALICE, "$m", &format!("{REEL} {THREAD}"))])
        .await;
    let sends = bench.sends().await;
    let expected = format!("Instagram ↗ {REEL_ALT}\nReddit ↗ {}", shared(1, THREAD_ALT));
    assert_eq!(sends[3..], [message("", "$m", &expected)]);
}

#[tokio::test]
async fn shares_end_with_the_message_or_the_answer() {
    let (bench, gate) = sharing_bot(&closed_state()).await;
    bench
        .deliver(vec![
            said(ALICE, "$a", REEL),
            said(ALICE, "$b", POST),
            said(ALICE, "$c", THREAD),
        ])
        .await;
    assert_eq!(bench.state.store.share_rows(), registered(&[1, 2, 3]));
    // the answered message is deleted: the answer goes, its share ends
    bench.deliver(vec![redaction(ALICE, "$r1", "$a")]).await;
    assert_eq!(bench.sends().await[3..], [removal("$sent-1")]);
    assert_eq!(gate.ended(), [1]);
    // the answer is deleted by somebody, named in another room first
    bench
        .deliver_in(
            OFF,
            vec![from_in(OFF, BOB)
                .redaction(event_id!("$sent-2"))
                .event_id(event_id!("$r-elsewhere"))
                .into_raw_sync()],
        )
        .await;
    assert_eq!(gate.ended(), [1]);
    bench.deliver(vec![redaction(BOB, "$r2", "$sent-2")]).await;
    assert_eq!(gate.ended(), [1, 2]);
    assert_eq!(bench.state.store.share_rows(), registered(&[3]));
    // it stays deleted: an edit of the message makes no share and sends nothing
    bench
        .deliver(vec![edit(ALICE, "$e", "$b", &format!("{REEL} {THREAD}"))])
        .await;
    assert_eq!((gate.made().len(), bench.sends().await.len()), (3, 4));
    // an edit without links takes the answer away
    let bench = bench.restarted().await;
    bench
        .deliver(vec![edit(ALICE, "$e2", "$c", "doch nicht")])
        .await;
    assert_eq!(bench.sends().await[4..], [removal("$sent-3")]);
    assert_eq!(gate.ended(), [1, 2, 3]);
    assert!(bench.state.store.share_rows().is_empty());
}

#[tokio::test]
async fn a_deleted_answer_comes_back_only_when_someone_asks_for_it() {
    let (bench, gate) = sharing_bot(&closed_state()).await;
    bench.deliver(vec![said(ALICE, "$m", POST)]).await;
    bench.deliver(vec![redaction(BOB, "$r", "$sent-1")]).await;
    assert_eq!(gate.ended(), [1]);
    // an edit of the message does not bring it back
    bench.deliver(vec![edit(ALICE, "$e", "$m", REEL)]).await;
    assert_eq!((gate.made().len(), bench.sends().await.len()), (1, 1));

    // `!link` does: a new answer with a new share, not "already below the message". (Two
    // requests: the homeserver answers the first with the old message, which it says is deleted.)
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/event/(%24|\$)sent-1$"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "type": "m.room.message",
            "event_id": "$sent-1",
            "room_id": ROOM,
            "sender": "@bot:example.org",
            "origin_server_ts": 1,
            "content": {},
            "unsigned": {"redacted_because": {
                "type": "m.room.redaction",
                "redacts": "$sent-1",
                "sender": BOB,
                "event_id": "$r",
                "origin_server_ts": 2,
                "content": {"redacts": "$sent-1"},
            }},
        })))
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    let ask = |id: &str| {
        from(BOB)
            .text_msg("!link")
            .reply_to(event_id!("$m"))
            .event_id(<&EventId>::try_from(id).unwrap())
            .into_raw_sync()
    };
    bench.deliver(vec![ask("$ask")]).await;
    let sends = bench.sends().await;
    assert_eq!(sends.len(), 3, "{sends:?}");
    assert_eq!(sends[1], sends[2]);
    assert!(
        sends[1].3.contains(&ShareGate::base(2, "ig.example.org")),
        "{sends:?}"
    );
    assert_eq!(bench.state.store.share_rows(), registered(&[2]));
    assert_eq!(gate.ended(), [1]);
    let rows = bench.state.store.rows();
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].2, "$sent-1");

    // that one is the answer now: asked again it is said, and an edit changes it
    bench.deliver(vec![ask("$ask-again")]).await;
    assert_eq!(
        bench.sends().await[3..],
        [message("", "$ask-again", crate::answer::told::THERE)]
    );
}

#[tokio::test]
async fn an_edit_replaces_the_shares_only_when_the_answer_changes() {
    quick_retries();
    let (bench, gate) = sharing_bot(&closed_state()).await;
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    // the same link in other words: nothing sent, nothing ended
    bench
        .deliver(vec![edit(ALICE, "$e1", "$m", &format!("Frosch! {REEL}"))])
        .await;
    assert_eq!((bench.sends().await.len(), gate.made().len()), (1, 1));
    assert!(gate.ended().is_empty());
    // another link, while the homeserver takes nothing: the answer still shows the first share
    let away = mxbot_common::testing::Away::default();
    wiremock::Mock::given(away.clone())
        .and(wiremock::matchers::path_regex("/send/"))
        .respond_with(mxbot_common::testing::matrix_error(503, "M_UNKNOWN"))
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    away.set(true);
    bench.deliver(vec![edit(ALICE, "$e2", "$m", POST)]).await;
    assert_eq!(gate.made().len(), 2);
    assert!(gate.ended().is_empty());
    away.set(false);
    let house = bench.state.bot.client.get_room(room(ROOM)).unwrap();
    bench
        .inbound
        .hand_over_again(&house, event_id!("$e2"))
        .await
        .unwrap();
    bench.inbound.settled().await;
    // the edit is out, by the first try or the second: the shares of both stay
    assert_eq!(
        bench.sends().await.last().unwrap(),
        &message(
            "m.replace",
            "$sent-1",
            &one(&shared(3, POST_ALT), "Instagram")
        )
    );
    assert_eq!(gate.ended(), [1]);
    assert_eq!(bench.state.store.share_rows(), registered(&[2, 3]));
    // the gate goes away: the next edit shows the plain link, the old shares end later
    gate.fails(Some(503));
    bench.deliver(vec![edit(ALICE, "$e3", "$m", THREAD)]).await;
    assert_eq!(
        bench.sends().await.last().unwrap(),
        &message("m.replace", "$sent-1", &one(THREAD_ALT, "Reddit"))
    );
    assert_eq!(gate.ended(), [1]);
    gate.fails(None);
    assert_eq!(bench.state.shares.sweep().await.unwrap(), 0);
    let mut ended = gate.ended();
    ended.sort();
    assert_eq!(ended, [1, 2, 3]);
}

#[tokio::test]
async fn a_send_tried_again_keeps_the_shares_of_every_try() {
    let (bench, gate) = sharing_bot(&closed_state()).await;
    bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    // as after a crash between the send and keeping it
    bench.state.store.answers.forget("$m").await.unwrap();
    let house = bench.state.bot.client.get_room(room(ROOM)).unwrap();
    bench
        .inbound
        .hand_over_again(&house, event_id!("$m"))
        .await
        .unwrap();
    bench.inbound.settled().await;
    // the room shows the first try's link, and both are known
    assert_eq!(bench.server.requests_to("/send/").await.len(), 2);
    assert!(gate.ended().is_empty());
    assert_eq!(bench.state.store.share_rows(), registered(&[1, 2]));
    bench.deliver(vec![redaction(ALICE, "$r", "$m")]).await;
    let mut ended = gate.ended();
    ended.sort();
    assert_eq!(ended, [1, 2]);
    assert!(bench.state.store.share_rows().is_empty());
}
