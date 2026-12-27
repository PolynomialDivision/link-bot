//! A private chat with the bot (`crate::private`).

use mxbot_common::testing::Members;

use super::*;
use crate::answer::told;

const CHAT: &str = "!chat:example.org";
const HOUSE: &str = "!members:example.org";
const FLOOR: &str = "!floor:example.org";

/// The bot with a share gate and `[links.private]`, in a private chat with Alice.
struct Private {
    bench: Bench,
    gate: ShareGate,
    house: Members,
    floor: Members,
}

impl Private {
    /// Alice is of the house.
    async fn new() -> Self {
        let private = Self::with("").await;
        private.house.set(user(ALICE), true);
        private
    }

    /// With `more` in `[links.private]`, and nobody of the house.
    async fn with(more: &str) -> Self {
        let gate = ShareGate::start().await;
        let bench = link_bot_as(
            &format!("allowed_rooms = \"all\"\ndm_rooms = [\"{HOUSE}\", \"{FLOOR}\"]"),
            "instance_name = \"Our House\"",
            &format!("[share]\n{}\n[private]\n{more}", gate.config(&[])),
        )
        .await;
        let bot = &bench.state.bot;
        for id in [HOUSE, FLOOR, CHAT] {
            bench.server.join(bot, room(id)).await;
        }
        bench.server.private_state(room(CHAT), user(ALICE)).await;
        bench.server.direct(bot, room(CHAT), user(ALICE)).await;
        let house = bench.server.members(room(HOUSE)).await;
        let floor = bench.server.members(room(FLOOR)).await;
        Self {
            bench,
            gate,
            house,
            floor,
        }
    }

    async fn deliver(&self, events: Vec<Raw<AnySyncTimelineEvent>>) {
        self.bench.deliver_in(CHAT, events).await;
    }

    /// What the bot sent since `before`, as [`Bench::sends`].
    async fn since(&self, before: usize) -> Vec<(String, String, String, String)> {
        self.bench.sends().await.split_off(before)
    }

    async fn count(&self) -> usize {
        self.bench.sends().await.len()
    }

    async fn over_again(&self, id: &str) {
        let chat = self.bench.state.bot.client.get_room(room(CHAT)).unwrap();
        self.bench
            .inbound
            .hand_over_again(&chat, <&EventId>::try_from(id).unwrap())
            .await
            .unwrap();
        self.bench.inbound.settled().await;
    }
}

fn user(id: &str) -> &UserId {
    <&UserId>::try_from(id).unwrap()
}

/// Alice's message in the chat.
fn alice(id: &str, text: &str) -> Raw<AnySyncTimelineEvent> {
    from_in(CHAT, ALICE)
        .text_msg(text)
        .event_id(<&EventId>::try_from(id).unwrap())
        .into_raw_sync()
}

fn alice_edits(id: &str, target: &str, text: &str) -> Raw<AnySyncTimelineEvent> {
    edit_from(from_in(CHAT, ALICE), id, target, text)
}

fn alice_deletes(id: &str, target: &str) -> Raw<AnySyncTimelineEvent> {
    from_in(CHAT, ALICE)
        .redaction(<&EventId>::try_from(target).unwrap())
        .event_id(<&EventId>::try_from(id).unwrap())
        .into_raw_sync()
}

fn login(label: &str, url: &str) -> String {
    format!("🔒 {label} via Our House ↗\n{url}\nRequires an Our House account")
}

/// Whether `body` is the 🌍 message with `url`.
fn is_public(body: &str, label: &str, url: &str) -> bool {
    body.starts_with(&format!(
        "🌍 {label} via Our House ↗\n{url}\nNo account required · Expires in 7 days ("
    ))
}

#[tokio::test]
async fn a_link_gets_two_messages_to_forward() {
    let private = Private::new().await;
    private
        .deliver(vec![alice("$m", &format!("schau mal {REEL}"))])
        .await;
    let sent = private.bench.sent().await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    // text, not a notice, and in relation to nothing: forwarded it stands for itself
    assert_eq!(
        sent[0].content,
        json!({
            "msgtype": "m.text",
            "body": login("Instagram", REEL_ALT),
            "format": "org.matrix.custom.html",
            "formatted_body": format!(
                "<a href=\"{REEL_ALT}\">🔒 Instagram via Our House ↗</a><br>\
                 Requires an Our House account"
            ),
            "m.mentions": {},
        })
    );
    let open = shared(1, REEL_ALT);
    let public = &sent[1].content;
    assert!(is_public(sent[1].body(), "Instagram", &open), "{public}");
    let note = sent[1].body().lines().last().unwrap();
    assert_eq!(
        public["formatted_body"],
        format!("<a href=\"{open}\">🌍 Instagram via Our House ↗</a><br>{note}")
    );
    assert_eq!(public["msgtype"], "m.text");
    assert_eq!(public["m.mentions"], json!({}));
    assert!(public.get("m.relates_to").is_none());
    assert!(!format!("{sent:?}").contains("instagram.com"));
    // the share is of this one page
    assert_eq!(private.gate.pages(), [Some("/reel/ABC123".to_owned())]);
    // kept: IDs, nothing that opens anything
    let bytes = private.bench.state.store.bytes();
    let has = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(has(&ShareGate::id(1)));
    for hidden in [&ShareGate::secret(1), "~share", "ig.example", ALICE] {
        assert!(!has(hidden), "{hidden}");
    }
}

#[tokio::test]
async fn several_links_are_two_messages_all_the_same() {
    let private = Private::new().await;
    // each once; one that answers on demand in rooms too; one it knows nothing of
    let text = format!("{REEL} {VIDEO} {REEL} {POST} https://example.com/x");
    private.deliver(vec![alice("$m", &text)]).await;
    let sent = private.bench.sent().await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(
        sent[0].body(),
        format!(
            "🔒 Instagram 1 via Our House ↗\n{REEL_ALT}\n🔒 YouTube via Our House ↗\n{VIDEO_ALT}\n\
             🔒 Instagram 2 via Our House ↗\n{POST_ALT}\nRequires an Our House account"
        )
    );
    assert_eq!(private.gate.made().len(), 3);
    assert_eq!(sent[1].body().matches("/~share/").count(), 3);
}

#[tokio::test]
async fn a_link_to_an_own_frontend_stands_for_itself() {
    let private = Private::new().await;
    private.deliver(vec![alice("$m", REEL_ALT)]).await;
    let sends = private.since(0).await;
    assert_eq!(sends.len(), 2, "{sends:?}");
    assert_eq!(sends[0].3, login("Instagram", REEL_ALT));
    assert!(is_public(&sends[1].3, "Instagram", &shared(1, REEL_ALT)));
    // the bot's own words, copied back: one link of the two, the share link is none to share
    private.deliver(vec![alice("$again", &sends[1].3)]).await;
    let help = private.since(2).await;
    assert_eq!(help.len(), 1, "{help:?}");
    assert!(help[0].3.starts_with("🔗 I have nothing for that link."));
    assert_eq!(private.gate.made().len(), 1);
}

#[tokio::test]
async fn whoever_is_not_of_the_house_gets_no_links() {
    let private = Private::with("").await;
    private
        .deliver(vec![alice("$a", REEL), alice("$b", "hallo?")])
        .await;
    let no = told::members_only(Some("Our House"));
    assert_eq!(private.since(0).await, [message("", "$a", &no)]);
    private
        .deliver(vec![alice("$c", &format!("!link {REEL}"))])
        .await;
    assert_eq!(private.since(1).await, [message("", "$c", &no)]);
    // one of the rooms is enough
    private.floor.set(user(ALICE), true);
    private.deliver(vec![alice("$d", REEL)]).await;
    assert_eq!(private.since(2).await.len(), 2);
    // she leaves: the next link is refused, in a chat that is there
    private.floor.set(user(ALICE), false);
    private
        .deliver(vec![alice("$e", POST), alice_edits("$f", "$d", POST)])
        .await;
    assert_eq!(private.since(4).await, [message("", "$e", &no)]);
    assert_eq!(private.gate.made().len(), 1);
    // what she shared she can still take back
    private.deliver(vec![alice_deletes("$g", "$d")]).await;
    assert_eq!(private.since(5).await.len(), 2);
    assert_eq!(private.gate.ended(), [1]);
}

#[tokio::test]
async fn while_the_server_cannot_say_there_is_no_link() {
    let private = Private::new().await;
    private.house.away(true);
    private.floor.away(true);
    private.deliver(vec![alice("$m", REEL)]).await;
    assert_eq!((private.count().await, private.gate.made().len()), (0, 0));
    private.house.away(false);
    private.over_again("$m").await;
    assert_eq!((private.count().await, private.gate.made().len()), (2, 1));
}

#[tokio::test]
async fn a_group_is_answered_as_ever() {
    let private = Private::new().await;
    private.house.set(user(BOB), true);
    // the house's room, though Alice may
    private.bench.deliver(vec![said(ALICE, "$m", REEL)]).await;
    assert_eq!(
        private.since(0).await,
        [message("", "$m", &one(REEL_ALT, "Instagram via Our House"))]
    );
    // somebody else is invited to the chat: a room like any other from now on
    let invited = events(room(CHAT), user(ALICE))
        .member(user(ALICE))
        .invited(user(BOB))
        .into_raw_sync_state();
    private
        .bench
        .server
        .server()
        .sync_room(
            &private.bench.state.bot.client,
            mxbot_common::testing::sdk_test::JoinedRoomBuilder::new(room(CHAT))
                .add_state_event(invited),
        )
        .await;
    private
        .deliver(vec![alice("$n", REEL), alice("$o", "hallo")])
        .await;
    assert_eq!(
        private.since(1).await,
        [message("", "$n", &one(REEL_ALT, "Instagram via Our House"))]
    );
    assert!(private.gate.made().is_empty());
}

#[tokio::test]
async fn the_same_message_again_makes_nothing_new() {
    let mut private = Private::new().await;
    private.deliver(vec![alice("$m", REEL)]).await;
    private.deliver(vec![alice("$m", REEL)]).await;
    private.over_again("$m").await;
    private.bench = private.bench.restarted().await;
    private.deliver(vec![alice("$m", REEL)]).await;
    private.over_again("$m").await;
    assert_eq!((private.count().await, private.gate.made().len()), (2, 1));
    // stopped between the two messages: only the second is made up for
    let store = &private.bench.state.store.answers;
    store.forget("$m#public").await.unwrap();
    private.over_again("$m").await;
    let sends = private.since(2).await;
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert!(sends[0].3.starts_with("🌍 "));
}

#[tokio::test]
async fn without_a_public_link_the_other_one_is_there() {
    let private = Private::new().await;
    private.gate.fails(Some(503));
    private.deliver(vec![alice("$m", REEL)]).await;
    let sent = private.bench.sent().await;
    assert_eq!(sent[0].body(), login("Instagram", REEL_ALT));
    assert_eq!(sent[1].body(), "🌍 No public link for Instagram right now.");
    assert_eq!(sent[1].content["msgtype"], "m.notice");
    // asked for again when the gate is back: in place
    private.gate.fails(None);
    let ask = |id: &str| {
        from_in(CHAT, ALICE)
            .text_msg("!link")
            .reply_to(event_id!("$m"))
            .event_id(<&EventId>::try_from(id).unwrap())
            .into_raw_sync()
    };
    private.deliver(vec![ask("$ask")]).await;
    let sends = private.since(2).await;
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert_eq!((&*sends[0].1, &*sends[0].2), ("m.replace", "$sent-2"));
    assert!(is_public(&sends[0].3, "Instagram", &shared(1, REEL_ALT)));
    private.deliver(vec![ask("$more")]).await;
    assert_eq!(private.since(3).await, [message("", "$more", told::THERE)]);
    // one of two
    private.gate.does_not_know("rd.example.org");
    private
        .deliver(vec![alice("$n", &format!("{REEL} {THREAD}"))])
        .await;
    let sends = private.since(4).await;
    assert!(sends[0].3.contains(THREAD_ALT));
    assert!(sends[1].3.ends_with("\nNo public link for Reddit"));
    assert!(!sends[1].3.contains("rd.example.org"));
}

#[tokio::test]
async fn a_person_makes_so_many_public_links_an_hour() {
    let private = Private::with("public_links_per_hour = 3").await;
    private.house.set(user(ALICE), true);
    private
        .deliver(vec![
            alice("$a", &format!("{REEL} {POST}")),
            alice("$b", &format!("{THREAD} {VIDEO}")),
        ])
        .await;
    let sends = private.since(0).await;
    assert_eq!(sends.len(), 4);
    assert!(sends[2].3.contains(THREAD_ALT));
    assert_eq!(sends[3].3, told::ENOUGH);
    assert_eq!(private.gate.made().len(), 2);
}

#[tokio::test]
async fn both_messages_follow_an_edit_and_go_with_the_message() {
    let private = Private::new().await;
    private.deliver(vec![alice("$m", REEL)]).await;
    // other words, the same link
    private
        .deliver(vec![alice_edits("$e1", "$m", &format!("Frosch! {REEL}"))])
        .await;
    assert_eq!(private.count().await, 2);
    private.deliver(vec![alice_edits("$e2", "$m", POST)]).await;
    let sends = private.since(2).await;
    assert_eq!(
        sends[0],
        message("m.replace", "$sent-1", &login("Instagram", POST_ALT))
    );
    assert_eq!((&*sends[1].1, &*sends[1].2), ("m.replace", "$sent-2"));
    assert!(is_public(&sends[1].3, "Instagram", &shared(2, POST_ALT)));
    assert_eq!(private.gate.ended(), [1]);
    // the 🌍 message deleted: its link ends, and an edit does not bring it back
    private.deliver(vec![alice_deletes("$r1", "$sent-2")]).await;
    assert_eq!(private.gate.ended(), [1, 2]);
    private.deliver(vec![alice_edits("$e3", "$m", REEL)]).await;
    assert_eq!(
        private.since(4).await,
        [message(
            "m.replace",
            "$sent-1",
            &login("Instagram", REEL_ALT)
        )]
    );
    assert_eq!(private.gate.made().len(), 2);

    private.deliver(vec![alice("$n", THREAD)]).await;
    private.deliver(vec![alice_deletes("$r2", "$n")]).await;
    let sends = private.since(7).await;
    assert_eq!(sends.len(), 2, "{sends:?}");
    assert!(sends.iter().all(|sent| sent.0 == "m.room.redaction"));
    assert_eq!(private.gate.ended(), [1, 2, 3]);
    // an edit that takes the last link out does the same
    private.deliver(vec![alice("$o", THREAD)]).await;
    private
        .deliver(vec![alice_edits("$e4", "$o", "doch nicht")])
        .await;
    assert_eq!(private.since(11).await.len(), 2);
    assert_eq!(private.gate.ended(), [1, 2, 3, 4]);
}

#[tokio::test]
async fn it_says_what_it_is_for_and_not_too_often() {
    let private = Private::new().await;
    private
        .deliver(vec![alice("$a", "hi"), alice("$b", "und jetzt?")])
        .await;
    let sends = private.since(0).await;
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert_eq!(
        sends[0].3,
        "🔗 Send me a link and get two messages to forward: 🔒 for people with an Our House \
         account, 🌍 for everyone.\nI know: Instagram, YouTube, Reddit"
    );
    // a link it knows nothing of is always answered, `!link` too
    private
        .deliver(vec![
            alice("$c", "https://example.com/x"),
            alice("$d", "!link"),
        ])
        .await;
    let sends = private.since(1).await;
    assert_eq!(sends.len(), 2, "{sends:?}");
    assert!(sends[0].3.starts_with("🔗 I have nothing for that link."));
    assert!(sends[1].3.starts_with("🔗 Send me a link"));
}
