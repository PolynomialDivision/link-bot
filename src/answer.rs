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

/// The notice that shows `alternatives` (at least one): one link with a whole phrase to tap,
/// or a short line of them, numbered where a platform comes more than once. It names nobody
/// and promises nothing about the frontend. The relation (reply, thread) is the caller's.
pub fn message(alternatives: &[Alternative]) -> Message {
    let (plain, html) = bodies(alternatives);
    Message::html(plain, html).notice().quiet()
}

/// A number that is the same exactly when the notice of `alternatives` reads the same.
pub fn fingerprint(alternatives: &[Alternative]) -> i64 {
    crate::store::fingerprint(&bodies(alternatives).0)
}

/// The notice's plain and HTML body.
fn bodies(alternatives: &[Alternative]) -> (String, String) {
    match alternatives {
        [only] => {
            let label = format!("{} alternativ öffnen ↗", only.platform.label());
            (
                format!("{label} {}", only.url),
                format!("<a href=\"{}\">{label}</a>", html_escape(only.url.as_str())),
            )
        }
        several => {
            let labels: Vec<String> = several
                .iter()
                .enumerate()
                .map(|(at, alternative)| {
                    let label = alternative.platform.label();
                    let same = |other: &&Alternative| other.platform == alternative.platform;
                    match several.iter().filter(same).count() {
                        1 => label.to_owned(),
                        _ => format!("{label} {}", several[..=at].iter().filter(same).count()),
                    }
                })
                .collect();
            let plain = several
                .iter()
                .zip(&labels)
                .map(|(alternative, label)| format!("\n{label}: {}", alternative.url))
                .collect::<String>();
            let html = several
                .iter()
                .zip(&labels)
                .map(|(alternative, label)| {
                    format!(
                        "<a href=\"{}\">{label} ↗</a>",
                        html_escape(alternative.url.as_str())
                    )
                })
                .collect::<Vec<_>>()
                .join(" · ");
            (
                format!("Alternativ öffnen:{plain}"),
                format!("Alternativ öffnen: {html}"),
            )
        }
    }
}

/// What the bot says to `!link` when there is nothing to show.
pub mod told {
    /// `!link` without a link and not as a reply.
    pub const USAGE: &str =
        "🔗 Antworte mit !link auf eine Nachricht mit einem Link, oder schreibe !link und dahinter den Link.";
    /// No link there that a service of this room has an alternative for.
    pub const NOTHING: &str = "🔗 Dafür kenne ich hier keine Alternative.";
    /// The answer under the message shows everything already.
    pub const THERE: &str = "🔗 Die Alternative steht schon unter der Nachricht.";
}
