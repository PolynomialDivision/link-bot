//! What the bot answers to a message: the alternatives to its links, and the one short notice
//! that shows them. Pure.

use mxbot_common::{
    format::{html_escape, Message},
    matrix_sdk::ruma::{
        events::room::message::{MessageFormat, MessageType},
        RoomId,
    },
};
use url::Url;

use crate::{
    config::{Links, Mode},
    extract,
    rewrite::{self, Platform},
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
}

/// A link's content on a frontend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alternative {
    pub platform: Platform,
    pub url: Url,
}

/// The alternatives to the links of `text` in `room`, in the links' order, each once, at
/// most `links.max_links`. `asked`: someone asked for them, so the services that answer on
/// demand count too. A link whose alternative the message shows itself is left out.
pub fn alternatives(links: &Links, room: &RoomId, text: &Text, asked: bool) -> Vec<Alternative> {
    let urls = extract::links(&text.plain, text.html.as_deref(), rewrite::knows_host);
    let mut alternatives: Vec<Alternative> = Vec::new();
    for url in &urls {
        if alternatives.len() >= links.max_links {
            break;
        }
        let Some(content) = rewrite::recognise(url) else {
            continue;
        };
        let platform = content.platform();
        let Some((service, mode)) = links.service(room, platform) else {
            continue;
        };
        if mode == Mode::OnDemand && !asked {
            continue;
        }
        let Some(route) = rewrite::route(&content, service.frontend) else {
            continue;
        };
        let url = route.on(&service.base);
        if !urls.contains(&url) && alternatives.iter().all(|other| other.url != url) {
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

/// The notice's plain and HTML body. Plain: a line per link, its label and the address.
fn bodies(alternatives: &[Alternative], instance: Option<&str>) -> (String, String) {
    let once = instance.filter(|_| alternatives.len() >= NAMED_ONCE_FROM);
    let labels = alternatives.iter().enumerate().map(|(at, alternative)| {
        let same = |other: &&Alternative| other.platform == alternative.platform;
        let mut label = alternative.platform.label().to_owned();
        if alternatives.iter().filter(same).count() > 1 {
            label.push_str(&format!(
                " {}",
                alternatives[..=at].iter().filter(same).count()
            ));
        }
        if let (Some(instance), None) = (instance, once) {
            label.push_str(&format!(" via {instance}"));
        }
        label + " ↗"
    });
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

    #[test]
    fn the_fingerprint_follows_the_text() {
        let one = &all()[..1];
        assert_eq!(fingerprint(one, Some("A")), fingerprint(one, Some("A")));
        assert_ne!(fingerprint(one, Some("A")), fingerprint(one, Some("B")));
        assert_ne!(fingerprint(one, Some("A")), fingerprint(one, None));
    }
}
