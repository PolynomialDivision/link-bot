//! Links to share further, made in a private chat with the bot (`[links.private]`).
//!
//! Someone of `[security] dm_rooms` sends a link in their private chat with the bot, without any
//! command, and gets two messages made to be forwarded one by one: the page behind the operator's
//! login (🔒), and a link that opens this one page without an account for some days (🌍,
//! [`mxbot_common::share::Shares::pages`]). Who may is asked of the server for every link
//! ([`mxbot_common::Bot::standing`]), and what it does not say for sure is a no.
//!
//! The two are the message's answers in the ledger, under its event ID and [`public_key`]; the
//! shares are registered under the latter. An edit changes both in place, deleting the message
//! takes both away, and deleting the 🌍 message ends its links.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use anyhow::Result;
use mxbot_common::{
    dispatch::{Event, Outcome, Said},
    format::{Message, Notify},
    frontends::Platform,
    matrix_sdk::{
        ruma::{EventId, OwnedEventId, OwnedUserId, RoomId, UserId},
        Room,
    },
    private::{Standing, ASK_AGAIN},
    send::{self, SendKey},
};
use tracing::info;

use crate::{
    answer::{self, told, Alternative, Seek, Text},
    handlers::State,
    store::Shown,
};

const HOUR: Duration = Duration::from_secs(60 * 60);

/// The ledger's key of the 🌍 message for the message `source`.
fn public_key(source: &EventId) -> String {
    format!("{source}#public")
}

/// The event ID a ledger key ([`public_key`], or the ID itself) is about.
pub fn message_of(key: &str) -> &str {
    key.strip_suffix("#public").unwrap_or(key)
}

/// What `on_message`, `on_edit` and `!link` do with an event of this room.
pub enum Chat {
    /// A room like any other.
    Room,
    /// Someone who may share links.
    Member,
    /// A private chat with someone who may not.
    Stranger,
    /// The server did not say: ask again later.
    Unknown,
}

/// What the bot remembers of the last hour, until it is restarted.
#[derive(Clone, Default)]
pub struct Lately(Arc<Mutex<Seen>>);

#[derive(Default)]
struct Seen {
    /// When each person's public links were made.
    public: HashMap<OwnedUserId, VecDeque<Instant>>,
    /// Whom the bot told what it is for.
    helped: HashMap<OwnedUserId, Instant>,
}

impl Lately {
    /// Whether `user` may have `more` public links now, at most `limit` in an hour; they count then.
    fn allows(&self, user: &UserId, more: usize, limit: usize) -> bool {
        let mut seen = self.0.lock().expect("lately");
        let now = Instant::now();
        seen.public.retain(|_, made| {
            made.retain(|at| now.duration_since(*at) < HOUR);
            !made.is_empty()
        });
        let made = seen.public.entry(user.to_owned()).or_default();
        let allowed = made.len() + more <= limit;
        if allowed {
            made.extend(std::iter::repeat_n(now, more));
        }
        allowed
    }

    /// Whether `user` was not told within the hour; they are now.
    fn first_help(&self, user: &UserId) -> bool {
        let mut seen = self.0.lock().expect("lately");
        let now = Instant::now();
        seen.helped.retain(|_, at| now.duration_since(*at) < HOUR);
        seen.helped.insert(user.to_owned(), now).is_none()
    }
}

impl State {
    /// What kind of chat `event` came from. Asked of the server where it can be a private one.
    pub async fn chat(&self, event: &Event) -> Chat {
        if self.links.private.is_none() {
            return Chat::Room;
        }
        match self.bot.standing(&event.room, &event.sender).await {
            Standing::NotPrivate => Chat::Room,
            Standing::Member => Chat::Member,
            Standing::Stranger => Chat::Stranger,
            Standing::Unknown => Chat::Unknown,
        }
    }

    /// The alternatives to the links of `text` in a private chat: every service that is not off, and
    /// a link to one of the operator's frontends for itself.
    pub fn sought(&self, room: &Room, text: &Text) -> Vec<Alternative> {
        answer::alternatives(&self.links, room.room_id(), text, Seek::Private)
    }

    /// A message in a private chat that has no link the bot knows: what the bot is for, if they are a
    /// member. Told again only for a link it does not know, or an hour later.
    pub async fn help(&self, event: &Event, said: &Said, text: &Text) -> Outcome {
        // cheap first: this runs for every message without a link, in every room
        if self.links.private.is_none() || event.room.direct_targets_length() != 1 {
            return Outcome::Done;
        }
        match self.chat(event).await {
            Chat::Member => {}
            Chat::Unknown => return Outcome::RetryIn(ASK_AGAIN),
            Chat::Room | Chat::Stranger => return Outcome::Done,
        }
        let link = text.has_any_link();
        if !self.lately.first_help(&event.sender) && !link {
            return Outcome::Done;
        }
        self.tell(event, said, &self.usage(event.room.room_id(), link))
            .await
    }

    /// The help of a private chat; `unknown_link`: they sent a link the bot has nothing for.
    fn usage(&self, room: &RoomId, unknown_link: bool) -> String {
        let platforms: Vec<_> = Platform::ALL
            .iter()
            .filter(|platform| self.links.service(room, **platform).is_some())
            .map(|platform| platform.label())
            .collect();
        told::private(
            &platforms,
            self.links.instance_name.as_deref(),
            unknown_link,
        )
    }

    /// `!link` alone in a private chat.
    pub async fn explain(&self, event: &Event, said: &Said) -> Outcome {
        self.tell(event, said, &self.usage(event.room.room_id(), false))
            .await
    }

    /// Someone who may not (any more) sent a link in their private chat.
    pub async fn decline(&self, event: &Event, said: &Said) -> Outcome {
        info!(room_id = %event.room.room_id(), "No links in a private chat: not in one of [security] dm_rooms");
        let text = told::members_only(self.links.instance_name.as_deref());
        self.tell(event, said, &text).await
    }

    /// Whether `source` was answered as a private chat's message.
    pub async fn is_private_answer(&self, source: &EventId, room: &Room) -> Result<bool> {
        let key = public_key(source);
        Ok(self
            .store
            .answers
            .event(&key, "", room.room_id())
            .await?
            .is_some())
    }

    /// Whether everything the message `source` gets in a private chat is there.
    pub async fn is_served(&self, source: &EventId, room: &Room) -> Result<bool> {
        let there =
            |key: String| async move { self.store.answers.event(&key, "", room.room_id()).await };
        Ok(there(source.to_string()).await?.is_some()
            && (!self.shares.configured() || there(public_key(source)).await?.is_some()))
    }

    /// Set the two messages for `source` to what it asks for now (`wants`): sent, changed in place,
    /// taken away or left as they are. The caller holds `source` in the ledger and knows `trigger`
    /// is a member's, who gets new links. `true`: something changed.
    pub async fn serve(
        &self,
        trigger: &Event,
        source: &EventId,
        thread_root: Option<&OwnedEventId>,
        wants: &[Alternative],
    ) -> Result<bool> {
        let room = &trigger.room;
        if wants.is_empty() {
            return self.take_back(room, source).await;
        }
        let instance = self.links.instance_name.as_deref();
        let shows = Some(answer::login_fingerprint(wants, instance));
        let mut changed = false;
        if !self.is_settled(room, source.as_str(), shows).await? {
            let message = answer::login(wants, instance);
            self.put(trigger, source.as_str(), thread_root, shows, message)
                .await?;
            changed = true;
        }
        let key = public_key(source);
        if !self.shares.configured() || self.is_settled(room, &key, shows).await? {
            return Ok(changed);
        }
        let limit =
            (self.links.private.as_ref()).map_or(0, |private| private.public_links_per_hour);
        // without all of its links it is not what it should show: tried again when asked again
        let (message, shows) = if self.lately.allows(&trigger.sender, wants.len(), limit) {
            let addresses: Vec<_> = wants.iter().map(|want| want.url.clone()).collect();
            let version = trigger.event_id.as_str();
            let pages = self.shares.pages(&key, version, &addresses).await?;
            let shows = shows.filter(|_| pages.links.iter().all(Option::is_some));
            let message = answer::public(wants, &pages, instance, SystemTime::now());
            (message, shows)
        } else {
            info!(room_id = %room.room_id(), "No public links: [links.private] public_links_per_hour reached");
            (Message::plain(told::ENOUGH).notice().quiet(), None)
        };
        let sent = self.put(trigger, &key, thread_root, shows, message).await?;
        self.shares.shown_at(&key, room.room_id(), &sent).await?;
        // what it showed before an edit is not shown any more
        self.shares
            .replaced(&key, trigger.event_id.as_str())
            .await?;
        Ok(true)
    }

    /// Whether the message `key` needs nothing: it shows `shows`, or somebody deleted it.
    async fn is_settled(&self, room: &Room, key: &str, shows: Option<i64>) -> Result<bool> {
        if (self.store.answers.event(key, "", room.room_id()).await?).is_none() {
            return Ok(false);
        }
        let kept = self.store.shown(key).await?.unwrap_or_default();
        Ok(kept.shows == shows || self.store.is_gone(key).await?)
    }

    /// Send `message` as the bot's message `key`, or change the one there into it.
    async fn put(
        &self,
        trigger: &Event,
        key: &str,
        thread_root: Option<&OwnedEventId>,
        shows: Option<i64>,
        message: Message,
    ) -> Result<OwnedEventId> {
        let room = &trigger.room;
        let answers = &self.store.answers;
        let event = match answers.event(key, "", room.room_id()).await? {
            Some(there) => {
                let edit = SendKey::new("link-edit", &trigger.event_id).part(&there);
                send::post(room, &message.edit(&there, Notify::Nobody), &edit).await?;
                there
            }
            None => {
                // no reply: a forwarded message would bring along what it answers
                let message = match thread_root {
                    Some(root) => message.thread(root),
                    None => message,
                };
                let sent = answers.send_anew(room, key, "", &message).await?;
                answers
                    .record(key, room.room_id(), "", sent.clone())
                    .await?;
                sent
            }
        };
        let shown = Shown { asked: true, shows };
        self.store.set_shown(key, shown).await?;
        Ok(event)
    }

    /// Someone asks for the messages for `source` again: one that was deleted may come back.
    pub async fn ask_again(&self, source: &EventId) -> Result<()> {
        for key in [public_key(source), source.to_string()] {
            if self.store.is_gone(&key).await? {
                self.store.answers.forget(&key).await?;
            }
        }
        Ok(())
    }

    /// Take both messages for `source` away and end the links.
    pub async fn take_back(&self, room: &Room, source: &EventId) -> Result<bool> {
        let mut any = false;
        // the 🌍 message first: its links are the ones that must not stay
        for key in [public_key(source), source.to_string()] {
            if let Some(event) = self.store.answers.event(&key, "", room.room_id()).await? {
                self.withdraw(room, &key, &event).await?;
                any = true;
            }
        }
        Ok(any)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mxbot_common::matrix_sdk::ruma::user_id;

    #[test]
    fn public_links_are_counted_by_person() {
        let lately = Lately::default();
        let (alice, bob) = (user_id!("@alice:example.org"), user_id!("@bob:example.org"));
        assert!(lately.allows(alice, 2, 3) && !lately.allows(alice, 2, 3));
        assert!(lately.allows(alice, 1, 3) && !lately.allows(alice, 1, 3));
        assert!(lately.allows(bob, 3, 3));
        // an hour later
        for made in lately.0.lock().unwrap().public.values_mut() {
            for at in made {
                *at = at.checked_sub(HOUR).expect("up for an hour");
            }
        }
        assert!(lately.allows(alice, 3, 3));
        assert_eq!(lately.0.lock().unwrap().public.len(), 1, "bob is forgotten");
    }

    #[test]
    fn help_once_an_hour() {
        let lately = Lately::default();
        let alice = user_id!("@alice:example.org");
        assert!(lately.first_help(alice) && !lately.first_help(alice));
        assert!(lately.first_help(user_id!("@bob:example.org")));
    }
}
