//! What the bot answers to a message: the alternatives to its links, and the one short notice
//! that shows them. Pure.

use std::time::SystemTime;

use chrono::DateTime;
use mxbot_common::{
    format::{html_escape, Message},
    frontends::{self, Platform, Url},
    matrix_sdk::ruma::{
        events::room::message::{MessageFormat, MessageType},
        RoomId,
    },
    share::Pages,
};

use crate::{
    config::{Links, Mode},
    extract,
};

/// A message's text as people see it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub plain: String,
    /// The formatted body, if it is HTML.
    pub html: Option<String>,
}

impl Text {
    /// The text of a text message (`m.text`); `body` is its plain body as the pipeline read it
    /// (a reply's quoted fallback removed). Notices (other bots), emotes, captions and files
    /// are not read.
    pub fn of(msgtype: &MessageType, body: &str) -> Option<Self> {
        let MessageType::Text(text) = msgtype else {
            return None;
        };
        let html = text
            .formatted
            .as_ref()
            .filter(|formatted| formatted.format == MessageFormat::Html)
            .map(|formatted| formatted.body.clone());
        Some(Self {
            plain: body.to_owned(),
            html,
        })
    }

    /// Whether it has a link to anywhere.
    pub fn has_any_link(&self) -> bool {
        !extract::links(&self.plain, self.html.as_deref(), |_| false).is_empty()
    }
}

/// A link's content on a frontend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alternative {
    pub platform: Platform,
    pub url: Url,
}

/// For whom [`alternatives`] looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seek {
    /// A message in a room: the services that answer on their own.
    Automatic,
    /// Someone asked (`!link`): those that answer on demand too.
    Asked,
    /// A private chat ([`crate::private`]): those too, and a link to a page of the operator's own
    /// frontends stands for itself.
    Private,
}

/// The alternatives to the links of `text` in `room`, in the links' order, each once, at
/// most `links.max_links`. In a room a link whose alternative the message shows itself is left
/// out.
pub fn alternatives(links: &Links, room: &RoomId, text: &Text, seek: Seek) -> Vec<Alternative> {
    let private = seek == Seek::Private;
    let urls = extract::links(&text.plain, text.html.as_deref(), |host| {
        frontends::knows_host(host) || (private && links.is_own_host(host))
    });
    let mut alternatives: Vec<Alternative> = Vec::new();
    for url in &urls {
        if alternatives.len() >= links.max_links {
            break;
        }
        let own = links.own_page(url).filter(|_| private);
        let content = frontends::recognise(url);
        let Some(platform) = own.or(content.as_ref().map(|content| content.platform())) else {
            continue;
        };
        let Some((service, mode)) = links.service(room, platform) else {
            continue;
        };
        if mode == Mode::OnDemand && seek == Seek::Automatic {
            continue;
        }
        let address = match (own, &content) {
            (Some(_), _) => {
                let mut page = url.clone();
                page.set_fragment(None);
                Some(page)
            }
            (None, Some(content)) => service.instance.address(content),
            (None, None) => None,
        };
        let Some(url) = address else {
            continue;
        };
        if (private || !urls.contains(&url)) && alternatives.iter().all(|other| other.url != url) {
            alternatives.push(Alternative { platform, url });
        }
    }
    alternatives
}

/// The notice that shows `alternatives` (at least one): each a link whose whole label is to
/// tap, `Instagram via <instance> ↗`, several on one line, numbered where a platform comes more
/// than once. `instance` is the operator's name for their frontends (`[links] instance_name`);
/// without it the label is `Instagram ↗`. It names nobody and promises nothing about the
/// frontend. The relation (reply, thread) is the caller's.
pub fn message(alternatives: &[Alternative], instance: Option<&str>) -> Message {
    let (plain, html) = bodies(alternatives, instance);
    Message::html(plain, html).notice().quiet()
}

/// A number that is the same exactly when the notice of `alternatives` reads the same.
pub fn fingerprint(alternatives: &[Alternative], instance: Option<&str>) -> i64 {
    crate::store::fingerprint(&bodies(alternatives, instance).0)
}

/// From this many links on the instance is named once in front (`Via <instance>: …`) and not
/// in every label: five labels with it are five lines on a phone, without it two.
const NAMED_ONCE_FROM: usize = 3;

/// `Instagram via <instance> ↗` for the link at `at`; numbered where its platform comes more than
/// once.
fn label(alternatives: &[Alternative], at: usize, instance: Option<&str>) -> String {
    let platform = alternatives[at].platform;
    let same = |other: &&Alternative| other.platform == platform;
    let mut label = platform.label().to_owned();
    if alternatives.iter().filter(same).count() > 1 {
        let number = alternatives[..=at].iter().filter(same).count();
        label.push_str(&format!(" {number}"));
    }
    if let Some(instance) = instance {
        label.push_str(&format!(" via {instance}"));
    }
    label + " ↗"
}

/// The 🔒 message of a private chat ([`crate::private`]): the pages behind the operator's login.
pub fn login(wants: &[Alternative], instance: Option<&str>) -> Message {
    let (plain, html) = login_bodies(wants, instance);
    Message::html(plain, html).quiet()
}

/// [`fingerprint`] of what a private chat shows for `wants`.
pub fn login_fingerprint(wants: &[Alternative], instance: Option<&str>) -> i64 {
    crate::store::fingerprint(&login_bodies(wants, instance).0)
}

fn login_bodies(wants: &[Alternative], instance: Option<&str>) -> (String, String) {
    let account = match instance {
        Some(instance) => format!("Requires {} {instance} account", article(instance)),
        None => "Requires an account".to_owned(),
    };
    let links = wants.iter().enumerate();
    let links = links.map(|(at, want)| (label(wants, at, instance), &want.url));
    to_forward("🔒", links, &[account])
}

/// The 🌍 message of a private chat: `pages`, a link for each of `wants` that opens without an
/// account, where there is one. Without any it is a notice that says so.
pub fn public(
    wants: &[Alternative],
    pages: &Pages,
    instance: Option<&str>,
    now: SystemTime,
) -> Message {
    let mut missing: Vec<&str> = (wants.iter().zip(&pages.links))
        .filter(|(_, link)| link.is_none())
        .map(|(want, _)| want.platform.label())
        .collect();
    missing.dedup();
    let missing = missing.join(", ");
    if pages.links.iter().all(Option::is_none) {
        let text = format!("🌍 No public link for {missing} right now.");
        return Message::plain(text).notice().quiet();
    }
    let links = pages.links.iter().enumerate();
    let links = links.filter_map(|(at, link)| Some((label(wants, at, instance), link.as_ref()?)));
    let mut notes = vec![format!(
        "No account required · {}",
        expires(pages.ends, now)
    )];
    if !missing.is_empty() {
        notes.push(format!("No public link for {missing}"));
    }
    let (plain, html) = to_forward("🌍", links, &notes);
    Message::html(plain, html).quiet()
}

/// The two bodies of a message to forward: a line per link, all of it to tap, then `notes`. Plain,
/// which is what is copied out of Matrix: the address on a line of its own.
fn to_forward<'a>(
    sign: &str,
    links: impl Iterator<Item = (String, &'a Url)>,
    notes: &[String],
) -> (String, String) {
    let (mut plain, mut html) = (Vec::new(), Vec::new());
    for (label, url) in links {
        plain.push(format!("{sign} {label}\n{url}"));
        html.push(format!(
            "<a href=\"{}\">{sign} {}</a>",
            html_escape(url.as_str()),
            html_escape(&label)
        ));
    }
    plain.extend(notes.iter().cloned());
    html.extend(notes.iter().map(|note| html_escape(note)));
    (plain.join("\n"), html.join("<br>"))
}

/// `a` or `an` before `word`, by its first letter.
fn article(word: &str) -> &'static str {
    match word.chars().next().map(|c| c.to_ascii_lowercase()) {
        Some('a' | 'e' | 'i' | 'o' | 'u') => "an",
        _ => "a",
    }
}

/// How long the links are good for. The day too: forwarded tomorrow, "in 7 days" is wrong.
fn expires(ends: i64, now: SystemTime) -> String {
    let now = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64);
    let hours = ((ends - now).max(0) + 1800) / 3600;
    let (count, unit) = match hours {
        36.. => ((hours + 12) / 24, "day"),
        _ => (hours.max(1), "hour"),
    };
    let plural = if count == 1 { "" } else { "s" };
    match DateTime::from_timestamp(ends, 0) {
        Some(day) if unit == "day" => {
            format!(
                "Expires in {count} {unit}{plural} ({})",
                day.format("%-d %b")
            )
        }
        _ => format!("Expires in {count} {unit}{plural}"),
    }
}

/// The notice's plain and HTML body. Plain: a line per link, its label and the address.
fn bodies(alternatives: &[Alternative], instance: Option<&str>) -> (String, String) {
    let once = instance.filter(|_| alternatives.len() >= NAMED_ONCE_FROM);
    let named = instance.filter(|_| once.is_none());
    let labels = (0..alternatives.len()).map(|at| label(alternatives, at, named));
    let (plain, html): (Vec<String>, Vec<String>) = alternatives
        .iter()
        .zip(labels)
        .map(|(alternative, label)| {
            (
                format!("{label} {}", alternative.url),
                format!(
                    "<a href=\"{}\">{}</a>",
                    html_escape(alternative.url.as_str()),
                    html_escape(&label)
                ),
            )
        })
        .unzip();
    let (plain, html) = (plain.join("\n"), html.join(" · "));
    match once {
        Some(instance) => (
            format!("Via {instance}:\n{plain}"),
            format!("Via {}: {html}", html_escape(instance)),
        ),
        None => (plain, html),
    }
}

/// What the bot says to `!link` when there is nothing to show.
pub mod told {
    /// `!link` without a link and not as a reply.
    pub const USAGE: &str =
        "🔗 Reply to a message that has a link with !link, or send !link followed by the link.";
    /// No link there that a service of this room has an alternative for.
    pub const NOTHING: &str = "🔗 No alternative for that here.";
    /// The answer under the message shows everything already.
    pub const THERE: &str = "🔗 The alternative is already below the message.";
    /// A private chat: this person made as many as they may within an hour.
    pub const ENOUGH: &str = "🌍 Too many public links for now. Try again in an hour.";

    /// A private chat with someone who is in none of the rooms whose members may use it.
    pub fn members_only(instance: Option<&str>) -> String {
        match instance {
            Some(instance) => format!("🔒 Only members of {instance} can get links here."),
            None => "🔒 Only members can get links here.".to_owned(),
        }
    }

    /// What a private chat is for; `unknown_link`: after a link the bot has nothing for.
    pub fn private(platforms: &[&str], instance: Option<&str>, unknown_link: bool) -> String {
        let platforms = platforms.join(", ");
        if unknown_link {
            return format!("🔗 I have nothing for that link. I know: {platforms}");
        }
        let account = instance.map_or("an".to_owned(), |name| {
            format!("{} {name}", super::article(name))
        });
        format!(
            "🔗 Send me a link and get two messages to forward: 🔒 for people with {account} \
             account, 🌍 for everyone.\nI know: {platforms}"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alternative(platform: Platform, url: &str) -> Alternative {
        Alternative {
            platform,
            url: Url::parse(url).unwrap(),
        }
    }

    fn all() -> Vec<Alternative> {
        vec![
            alternative(Platform::Instagram, "https://ig.example.org/p/a"),
            alternative(
                Platform::Twitter,
                "https://x.example.org/a/status/1?a=1&b=2",
            ),
            alternative(Platform::Instagram, "https://ig.example.org/p/b"),
        ]
    }

    #[test]
    fn one_link_is_one_label_to_tap() {
        let one = &all()[1..2];
        assert_eq!(
            bodies(one, Some("Our House")),
            (
                "Twitter/X via Our House ↗ https://x.example.org/a/status/1?a=1&b=2".to_owned(),
                "<a href=\"https://x.example.org/a/status/1?a=1&amp;b=2\">Twitter/X via Our House ↗</a>".to_owned()
            )
        );
        assert_eq!(
            bodies(one, None),
            (
                "Twitter/X ↗ https://x.example.org/a/status/1?a=1&b=2".to_owned(),
                "<a href=\"https://x.example.org/a/status/1?a=1&amp;b=2\">Twitter/X ↗</a>"
                    .to_owned()
            )
        );
    }

    #[test]
    fn two_links_each_name_the_instance() {
        let two = [all().remove(0), all().remove(1)];
        let (plain, html) = bodies(&two, Some("Our House"));
        assert_eq!(
            plain,
            "Instagram via Our House ↗ https://ig.example.org/p/a\n\
             Twitter/X via Our House ↗ https://x.example.org/a/status/1?a=1&b=2"
        );
        assert_eq!(
            html,
            "<a href=\"https://ig.example.org/p/a\">Instagram via Our House ↗</a> · \
             <a href=\"https://x.example.org/a/status/1?a=1&amp;b=2\">Twitter/X via Our House ↗</a>"
        );
        // the same platform twice: numbered in the links' order
        let same = [all().remove(0), all().remove(2)];
        assert_eq!(
            bodies(&same, Some("Our House")).1,
            "<a href=\"https://ig.example.org/p/a\">Instagram 1 via Our House ↗</a> · \
             <a href=\"https://ig.example.org/p/b\">Instagram 2 via Our House ↗</a>"
        );
    }

    #[test]
    fn from_three_links_on_the_instance_is_named_once() {
        let (plain, html) = bodies(&all(), Some("Our House"));
        assert_eq!(
            plain,
            "Via Our House:\nInstagram 1 ↗ https://ig.example.org/p/a\n\
             Twitter/X ↗ https://x.example.org/a/status/1?a=1&b=2\nInstagram 2 ↗ https://ig.example.org/p/b"
        );
        assert_eq!(
            html,
            "Via Our House: <a href=\"https://ig.example.org/p/a\">Instagram 1 ↗</a> · \
             <a href=\"https://x.example.org/a/status/1?a=1&amp;b=2\">Twitter/X ↗</a> · \
             <a href=\"https://ig.example.org/p/b\">Instagram 2 ↗</a>"
        );
        // without a name there is nothing in front
        assert!(bodies(&all(), None).1.starts_with("<a href="));
        assert!(bodies(&all(), None).0.starts_with("Instagram 1 ↗ "));
    }

    #[test]
    fn the_instance_name_is_text_never_markup() {
        let name = "<b>A&B</b> \"Haus\"";
        let (plain, html) = bodies(&all()[..1], Some(name));
        assert_eq!(
            plain,
            format!("Instagram via {name} ↗ https://ig.example.org/p/a")
        );
        assert!(
            !html.contains("<b>") && html.contains("&lt;b&gt;A&amp;B&lt;/b&gt;"),
            "{html}"
        );
        let (_, html) = bodies(&all(), Some(name));
        assert!(
            html.starts_with("Via &lt;b&gt;A&amp;B&lt;/b&gt; "),
            "{html}"
        );
        assert!(!html.contains("<b>"), "{html}");
    }

    /// 2026-12-27 12:00 UTC.
    const NOW: i64 = 1_798_372_800;

    #[test]
    fn a_link_says_how_long_it_is_good_for() {
        let now = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(NOW as u64);
        let hour = 3600;
        for (left, said) in [
            (7 * 24 * hour, "Expires in 7 days (3 Jan)"),
            (7 * 24 * hour - 90, "Expires in 7 days (3 Jan)"),
            (48 * hour, "Expires in 2 days (29 Dec)"),
            (24 * hour, "Expires in 24 hours"),
            (hour, "Expires in 1 hour"),
            (60, "Expires in 1 hour"),
            (-60, "Expires in 1 hour"),
        ] {
            assert_eq!(expires(NOW + left, now), said, "{left}");
        }
    }

    #[test]
    fn a_name_with_markup_is_text_in_a_message_to_forward() {
        let (plain, html) = login_bodies(&all()[1..2], Some("A&B <i>"));
        assert_eq!(
            plain,
            "🔒 Twitter/X via A&B <i> ↗\nhttps://x.example.org/a/status/1?a=1&b=2\n\
             Requires an A&B <i> account"
        );
        assert_eq!(
            html,
            "<a href=\"https://x.example.org/a/status/1?a=1&amp;b=2\">🔒 Twitter/X via \
             A&amp;B &lt;i&gt; ↗</a><br>Requires an A&amp;B &lt;i&gt; account"
        );
        // without a name
        assert_eq!(
            login_bodies(&all()[..1], None).0,
            "🔒 Instagram ↗\nhttps://ig.example.org/p/a\nRequires an account"
        );
        let name = |name| login_bodies(&all()[..1], Some(name)).0;
        assert!(name("Mill").ends_with("Requires a Mill account"));
    }

    #[test]
    fn the_fingerprint_follows_the_text() {
        let one = &all()[..1];
        assert_eq!(fingerprint(one, Some("A")), fingerprint(one, Some("A")));
        assert_ne!(fingerprint(one, Some("A")), fingerprint(one, Some("B")));
        assert_ne!(fingerprint(one, Some("A")), fingerprint(one, None));
    }
}
