//! What the bot does with what it receives: a message with links gets one answer, an edit
//! brings the answer in line with the message as it reads now, a deletion takes the answer
//! away, and `!link` asks for an answer by hand.
//!
//! The answers are in the ledger ([`crate::store`]), keyed by the answered message. Every
//! path holds the message first ([`Ledger::hold`]), so a message, its edits and a `!link`
//! about it are handled one at a time, and each sets the answer to what the message asks for
//! now: handled twice or out of order, the end is the same.
//!
//! In a room named in `[links.share]` the answer's links are share links where the operator's
//! gate makes them ([`mxbot_common::share`], keyed by the answered message as well): registered
//! before the answer goes out, ended when it is taken away, deleted or edited to other links.
//!
//! A private chat with a member is another matter ([`crate::private`]): every path here asks first
//! which of the two it is in.

use std::{sync::Arc, time::Duration};

use anyhow::Result;
use mxbot_common::{
    command::{Commands, Spec},
    dispatch::{self, Command, Edit, Event, Origin, Outcome, Redaction, Said},
    format::{Message, Notify},
    frontends::Platform,
    matrix_sdk::{
        ruma::{
            events::{AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent},
            EventId, OwnedEventId, OwnedUserId, RoomId,
        },
        Room,
    },
    private::ASK_AGAIN,
    send::{self, SendKey},
    share::Shares,
    Bot,
};
use tracing::{info, warn};

use crate::{
    answer::{self, alternatives, told, Alternative, Seek, Text},
    config::Links,
    private::{message_of, Chat, Lately},
    store::{Shown, Store},
};

/// `!link`: as a reply to a message, or with the link after it.
pub const COMMANDS: Commands = Commands::flat(&[Spec::new(
    "link",
    "🔗",
    "Show the alternative to a link (as a reply to the message, or with the link after it)",
)
.usage("[link]")]);

/// When a send or a lookup that failed is tried again (the pipeline hands the event over
/// again, three times in all).
const AGAIN: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct State {
    pub bot: Bot,
    pub links: Arc<Links>,
    pub store: Store,
    pub shares: Shares,
    pub lately: Lately,
}

impl State {
    pub fn new(bot: Bot, links: Links, store: Store) -> Self {
        Self {
            bot,
            shares: store.shares(links.share.clone()),
            links: Arc::new(links),
            store,
            lately: Lately::default(),
        }
    }
}

/// A message as it reads now, asked of the server.
struct Now {
    sender: OwnedUserId,
    thread_root: Option<OwnedEventId>,
    /// `None`: no text message (any more).
    text: Option<Text>,
}

enum Lookup {
    Now(Now),
    /// Deleted, never there, or nothing the bot can read.
    Gone,
    /// The server gave no answer: ask again.
    Later,
}

/// What became of an answer when it was brought in line.
#[derive(Debug, PartialEq, Eq)]
enum Change {
    Nothing,
    Posted,
    Edited,
    Withdrawn,
}

/// A message: answered once, if it has links a service of the room answers on its own.
pub async fn on_message(state: State, event: Event, said: Said) -> Outcome {
    if state.links.ignore_users.contains(&event.sender) {
        return Outcome::Done;
    }
    let room = event.room.room_id();
    let text = if event.origin == Origin::Live {
        Text::of(said.msgtype(), &said.body)
    } else {
        // decrypted late, or handed over again: it may have been edited or deleted since
        match read_now(&event.room, &event.event_id).await {
            Lookup::Now(now) => now.text,
            Lookup::Gone => None,
            Lookup::Later => return Outcome::RetryIn(ASK_AGAIN),
        }
    };
    let Some(text) = text else {
        return Outcome::Done;
    };
    let source = &event.event_id;
    let sought = state.sought(&event.room, &text);
    if sought.is_empty() {
        return state.help(&event, &said, &text).await;
    }
    match state.chat(&event).await {
        Chat::Room => {}
        Chat::Member => {
            let _hold = state.store.answers.hold(source.as_str()).await;
            let done = async {
                // a `!link` about it, or an edit that came first
                if state.is_served(source, &event.room).await? {
                    return Ok(());
                }
                let served = state.serve(&event, source, said.thread_root(), &sought);
                served.await.map(|_| ())
            };
            return state.outcome("answer", &event, done.await);
        }
        Chat::Stranger => return state.decline(&event, &said).await,
        Chat::Unknown => return Outcome::RetryIn(ASK_AGAIN),
    }
    let wanted = alternatives(&state.links, room, &text, Seek::Automatic);
    if wanted.is_empty() {
        return Outcome::Done;
    }
    let _hold = state.store.answers.hold(source.as_str()).await;
    let done = async {
        // an edit that came first (the message was decrypted late), or a `!link` about it
        if state.answer_to(source, room).await?.is_some() {
            return Ok(());
        }
        let shown = Shown {
            asked: false,
            shows: Some(answer::fingerprint(
                &wanted,
                state.links.instance_name.as_deref(),
            )),
        };
        let message = state
            .message(&event.room, source, &event.event_id, &wanted)
            .await;
        let message = related(message, source, said.thread_root());
        state
            .post(&event.room, source, &message, false, shown)
            .await
    };
    state.outcome("answer", &event, done.await)
}

/// An edit: the answer follows the message as it reads now (changed, taken away, or posted
/// where the edit brought the first link). Only the sender's own edit counts.
pub async fn on_edit(state: State, event: Event, edit: Edit) -> Outcome {
    if state.links.ignore_users.contains(&event.sender) {
        return Outcome::Done;
    }
    let room = event.room.room_id();
    let source = &edit.target;
    let _hold = state.store.answers.hold(source.as_str()).await;
    let answer = match state.answer_to(source, room).await {
        Ok(answer) => answer,
        Err(error) => return state.outcome("edit", &event, Err(error)),
    };
    if answer.is_none() {
        // nothing to change, and this edit brings no link: the server is not asked. (A newer
        // edit that brings one is handled when it comes.)
        let brings = Text::of(&edit.new_content.msgtype, &edit.body)
            .is_some_and(|text| !state.sought(&event.room, &text).is_empty());
        if !brings {
            return Outcome::Done;
        }
    }
    let now = match read_now(&event.room, source).await {
        Lookup::Now(now) => now,
        Lookup::Gone => return Outcome::Done,
        Lookup::Later => return Outcome::RetryIn(ASK_AGAIN),
    };
    if now.sender != event.sender {
        // the spec ignores an edit by another, and so does the bot
        return Outcome::Done;
    }
    let sought = (now.text.as_ref()).map_or(Vec::new(), |text| state.sought(&event.room, text));
    let private = match state.is_private_answer(source, &event.room).await {
        Ok(private) => private,
        Err(error) => return state.outcome("edit", &event, Err(error)),
    };
    let done = match state.chat(&event).await {
        // two messages of a private chat, now without a link to stand for: whoever is in it
        _ if private && sought.is_empty() => state.take_back(&event.room, source).await,
        Chat::Member => {
            let root = now.thread_root.as_ref();
            state.serve(&event, source, root, &sought).await
        }
        Chat::Unknown => return Outcome::RetryIn(ASK_AGAIN),
        // no new links for someone who left, none in a chat that is not private any more
        Chat::Stranger => return Outcome::Done,
        Chat::Room if private => return Outcome::Done,
        Chat::Room => state
            .bring_in_line(&event, source, &now, answer, false)
            .await
            .map(|change| change != Change::Nothing),
    };
    state.outcome("edit", &event, done.map(|_| ()))
}

/// A deletion: the answer to a deleted message goes too, and the share links of a deleted
/// answer end. (That someone may delete it is the homeserver's to check: it hands on no
/// redaction it did not apply.)
pub async fn on_redaction(state: State, event: Event, redaction: Redaction) -> Outcome {
    let Some(deleted) = redaction.target else {
        return Outcome::Done;
    };
    let room = event.room.room_id();
    let done = async {
        {
            let _hold = state.store.answers.hold(deleted.as_str()).await;
            if state.take_back(&event.room, &deleted).await? {
                return Ok(());
            }
        }
        // not a message with an answer: an answer itself?
        match state.store.deleted(room, &deleted).await? {
            Some(source) => {
                let _hold = state.store.answers.hold(message_of(&source)).await;
                state.shares.end(&source).await
            }
            None => Ok(()),
        }
    };
    state.outcome("deletion", &event, done.await)
}

/// `!link`: the alternatives to the links of the message it answers, or of the link after it,
/// the services that answer on demand included.
pub async fn on_command(state: State, event: Event, command: Command) -> Outcome {
    if state.links.ignore_users.contains(&event.sender) || !command.is("link") {
        return Outcome::Done;
    }
    let chat = state.chat(&event).await;
    match chat {
        Chat::Stranger => return state.decline(&event, &command.said).await,
        Chat::Unknown => return Outcome::RetryIn(ASK_AGAIN),
        Chat::Member | Chat::Room => {}
    }
    let private = matches!(chat, Chat::Member);
    let room = event.room.room_id();
    // a room where every service is off: the bot keeps out of it altogether
    if Platform::ALL
        .iter()
        .all(|platform| state.links.service(room, *platform).is_none())
    {
        return Outcome::Done;
    }
    let said = &command.said;
    let (source, now) = if !command.rest().is_empty() {
        let now = Now {
            sender: event.sender.clone(),
            thread_root: said.thread_root().cloned(),
            text: Text::of(said.msgtype(), &said.body),
        };
        (event.event_id.clone(), now)
    } else if let Some(target) = said.replied_to() {
        match read_now(&event.room, target).await {
            // never answered stays so, whoever asks
            Lookup::Now(now) if state.links.ignore_users.contains(&now.sender) => {
                return state.tell(&event, said, told::NOTHING).await
            }
            Lookup::Now(now) => (target.clone(), now),
            Lookup::Gone => return state.tell(&event, said, told::NOTHING).await,
            Lookup::Later => return Outcome::RetryIn(ASK_AGAIN),
        }
    } else if private {
        return state.explain(&event, said).await;
    } else {
        return state.tell(&event, said, told::USAGE).await;
    };

    let _hold = state.store.answers.hold(source.as_str()).await;
    if private {
        let wants = (now.text.as_ref()).map_or(Vec::new(), |text| state.sought(&event.room, text));
        let served = async {
            state.ask_again(&source).await?;
            let root = now.thread_root.as_ref();
            state.serve(&event, &source, root, &wants).await
        };
        return match served.await {
            Ok(_) if wants.is_empty() => state.tell(&event, said, told::NOTHING).await,
            Ok(true) => Outcome::Done,
            Ok(false) => state.tell(&event, said, told::THERE).await,
            Err(error) => state.outcome("!link", &event, Err(error)),
        };
    }
    let changed = async {
        let answer = state.answer_to(&source, room).await?;
        state
            .bring_in_line(&event, &source, &now, answer, true)
            .await
    };
    match changed.await {
        Ok(Change::Posted | Change::Edited) => Outcome::Done,
        Ok(Change::Nothing) => {
            let wanted = now.text.as_ref().is_some_and(|text| {
                !alternatives(&state.links, room, text, Seek::Asked).is_empty()
            });
            let text = if wanted { told::THERE } else { told::NOTHING };
            state.tell(&event, said, text).await
        }
        Ok(Change::Withdrawn) => state.tell(&event, said, told::NOTHING).await,
        Err(error) => state.outcome("!link", &event, Err(error)),
    }
}

impl State {
    /// The bot's answer to `source` in `room`, if it has one.
    async fn answer_to(&self, source: &EventId, room: &RoomId) -> Result<Option<OwnedEventId>> {
        self.store.answers.event(source.as_str(), "", room).await
    }

    /// The notice that shows `alternatives` as the answer to `source` in `room`: with share links
    /// where the room may have them, else with the plain addresses. `trigger`: the event the
    /// answer is made or edited for (tried again, the shares of each try stay).
    async fn message(
        &self,
        room: &Room,
        source: &EventId,
        trigger: &EventId,
        alternatives: &[Alternative],
    ) -> Message {
        let plain: Vec<_> = alternatives.iter().map(|a| a.url.clone()).collect();
        let shown: Vec<Alternative> = self
            .shares
            .addresses(
                std::slice::from_ref(room),
                source.as_str(),
                trigger.as_str(),
                &plain,
            )
            .await
            .into_iter()
            .zip(alternatives)
            .map(|(url, alternative)| Alternative {
                platform: alternative.platform,
                url,
            })
            .collect();
        answer::message(&shown, self.links.instance_name.as_deref())
    }

    /// Set the answer to `source` to what the message asks for as it reads `now`: posted,
    /// edited, taken away or left. `asked`: someone asks for it now (`!link`); an answer
    /// someone asked for before stays one. `trigger`: the event this is done for (an edit, a
    /// command).
    async fn bring_in_line(
        &self,
        trigger: &Event,
        source: &EventId,
        now: &Now,
        answer: Option<OwnedEventId>,
        asked: bool,
    ) -> Result<Change> {
        let room = &trigger.room;
        let kept = match &answer {
            Some(_) => (self.store.shown(source.as_str()).await?).unwrap_or_default(),
            None => Shown::default(),
        };
        let asks = asked;
        let asked = asked || kept.asked;
        let seek = if asked { Seek::Asked } else { Seek::Automatic };
        let wants = now
            .text
            .as_ref()
            .map(|text| alternatives(&self.links, room.room_id(), text, seek))
            .unwrap_or_default();
        let shown = Shown {
            asked,
            shows: Some(answer::fingerprint(
                &wants,
                self.links.instance_name.as_deref(),
            )),
        };
        let answer = match answer {
            // somebody deleted the answer: an edit of the message does not bring it back, someone
            // who asks for it now (`!link`) gets it anew
            Some(_) if !wants.is_empty() && self.store.is_gone(source.as_str()).await? => {
                if !asks {
                    return Ok(Change::Nothing);
                }
                self.store.answers.forget(source.as_str()).await?;
                None
            }
            answer => answer,
        };
        match answer {
            None if wants.is_empty() => Ok(Change::Nothing),
            None => {
                let message = self.message(room, source, &trigger.event_id, &wants).await;
                let message = related(message, source, now.thread_root.as_ref());
                // anew: an earlier answer may have been taken away (an edit without links)
                self.post(room, source, &message, true, shown).await?;
                Ok(Change::Posted)
            }
            Some(answer) if wants.is_empty() => {
                self.withdraw(room, source.as_str(), &answer).await?;
                Ok(Change::Withdrawn)
            }
            // it shows that already (the usual edit: a typo, not the link)
            Some(_) if kept.shows == shown.shows => {
                if kept.asked != asked {
                    self.store.set_shown(source.as_str(), shown).await?;
                }
                Ok(Change::Nothing)
            }
            Some(answer) => {
                // one edit per event that asks for one, whatever it is tried
                let key = SendKey::new("link-edit", &trigger.event_id).part(&answer);
                let edit = self
                    .message(room, source, &trigger.event_id, &wants)
                    .await
                    .edit(&answer, Notify::Nobody);
                send::post(room, &edit, &key).await?;
                // what it showed before is not shown any more
                self.shares
                    .replaced(source.as_str(), trigger.event_id.as_str())
                    .await?;
                self.store.set_shown(source.as_str(), shown).await?;
                Ok(Change::Edited)
            }
        }
    }

    /// Send the answer `message` to `source` and keep it with what it shows. The transaction
    /// ID is the source's: sent again before it was kept (a crash in between), the homeserver
    /// answers with the message it made the first time. `anew`: an answer to this source may
    /// have been taken away before, and this one is another.
    async fn post(
        &self,
        room: &Room,
        source: &EventId,
        message: &Message,
        anew: bool,
        shown: Shown,
    ) -> Result<()> {
        let answers = &self.store.answers;
        let answer = if anew {
            answers
                .send_anew(room, source.as_str(), "", message)
                .await?
        } else {
            send::post(room, message, &answers.send_key(source.as_str(), "")).await?
        };
        answers
            .record(source.as_str(), room.room_id(), "", answer)
            .await?;
        self.store.set_shown(source.as_str(), shown).await
    }

    /// Take the `answer` to `source` away, end its share links and forget it. Keyed by the
    /// answer, so each answer is taken away by a request of its own.
    pub async fn withdraw(&self, room: &Room, source: &str, answer: &EventId) -> Result<()> {
        send::redact(room, answer, None, &SendKey::new("link-withdraw", answer)).await?;
        self.shares.end(source).await?;
        self.store.answers.forget(source).await
    }

    /// A short notice in answer to a command (`event`, `said`).
    pub async fn tell(&self, event: &Event, said: &Said, text: &str) -> Outcome {
        let message = related(
            Message::plain(text).notice().quiet(),
            &event.event_id,
            said.thread_root(),
        );
        let key = SendKey::new("link-told", &event.event_id);
        let done = send::post(&event.room, &message, &key).await;
        self.outcome("!link", event, done.map(|_| ()).map_err(Into::into))
    }

    /// The pipeline's word for how `what` about `event` went: a failure is logged (IDs only,
    /// never text or links) and tried again later.
    pub fn outcome(&self, what: &str, event: &Event, done: Result<()>) -> Outcome {
        match done {
            Ok(()) => Outcome::Done,
            Err(error) => {
                warn!(room_id = %event.room.room_id(), event_id = %event.event_id,
                    "The {what} failed (tried again later): {error:#}");
                Outcome::RetryIn(AGAIN)
            }
        }
    }
}

/// `message` as the answer to `source`: a reply to it, in its thread if it is in one. The bot
/// never opens a thread.
fn related(message: Message, source: &EventId, thread_root: Option<&OwnedEventId>) -> Message {
    match thread_root {
        Some(root) => message.thread_reply(root, source),
        None => message.reply_to(source),
    }
}

/// The message `target` as it reads now: its sender and thread from the original, its text
/// from its sender's newest edit.
async fn read_now(room: &Room, target: &EventId) -> Lookup {
    let fetched = match room.event(target, None).await {
        Ok(fetched) => fetched,
        Err(error) if send::classify_error(&error).0 => {
            warn!(room_id = %room.room_id(), event_id = %target,
                "A message could not be read (asked again later): {error}");
            return Lookup::Later;
        }
        Err(error) => {
            info!(room_id = %room.room_id(), event_id = %target, "A message is not there: {error}");
            return Lookup::Gone;
        }
    };
    // a deleted message is no original any more, one without its key is no message
    let Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
        SyncMessageLikeEvent::Original(message),
    ))) = fetched.raw().deserialize()
    else {
        return Lookup::Gone;
    };
    let sender = message.sender;
    let Some(dispatch::Read::Said(said)) = dispatch::read_message(message.content) else {
        return Lookup::Gone;
    };
    let newest = match dispatch::edits(room, target, &sender).await {
        Ok(edits) => edits.into_iter().next(),
        Err(error) => {
            warn!(room_id = %room.room_id(), event_id = %target,
                "A message's edits could not be read (asked again later): {error}");
            return Lookup::Later;
        }
    };
    let text = match &newest {
        Some(edited) => Text::of(&edited.edit.new_content.msgtype, &edited.edit.body),
        None => Text::of(said.msgtype(), &said.body),
    };
    Lookup::Now(Now {
        sender,
        thread_root: said.thread_root().cloned(),
        text,
    })
}
