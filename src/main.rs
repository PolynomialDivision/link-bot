//! link-bot: answers a link to a social platform with the same content on a
//! privacy-friendly frontend the operator configured. See README.md.

mod answer;
mod config;
mod extract;
mod handlers;
#[cfg(test)]
mod inbound_tests;
mod private;
mod store;

use std::time::Duration;

use anyhow::{Context, Result};
use mxbot_common::{
    dispatch::{Command, Edit, Event, InboundBuilder, Kind, Redaction, Said},
    Bot,
};
use tracing::{info, warn};

use config::Config;
use handlers::State;
use store::Store;

/// A message or `!link` older than this when it reaches the bot is left alone: after an
/// outage the bot answers what was just said, not the hours before.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// An edit or a deletion still reaches an answer this long after it was made.
const CHANGE_FRESH: Duration = Duration::from_secs(24 * 60 * 60);

#[tokio::main]
async fn main() -> Result<()> {
    mxbot_common::health::check_if_asked();
    mxbot_common::logging::init("link_bot");

    let config: Config =
        mxbot_common::config::load_toml(&mxbot_common::config::config_path_from_args())?;
    // checked before anything connects anywhere
    let links = config.links.checked_with(&config.security)?;
    if !links.any_service() {
        warn!("No [links.services.*] configured: the bot answers no link");
    }
    for (platform, service) in links.services() {
        info!(
            platform = platform.key(),
            frontend = service.instance.frontend.key(),
            instance = %service.instance.base,
            "Service configured"
        );
        if service.instance.base.scheme() == "http" {
            warn!(
                platform = platform.key(),
                "The instance is reached without TLS: for a private network only"
            );
        }
    }

    if links.share.is_some() {
        info!("Share links configured ([links.share])");
    }
    if let Some(private) = &links.private {
        info!(
            public_links_per_hour = private.public_links_per_hour,
            "Links to share further in private chats ([links.private])"
        );
        if links.share.is_none() {
            warn!("[links.private] without [links.share]: only links that need an account");
        }
    }

    let store_path = mxbot_common::config::store_path_from_env();
    tokio::fs::create_dir_all(&store_path).await?;
    let store = Store::open(&store_path.join("link-bot.sqlite3"))
        .await
        .context("Failed to open the bot's database")?;

    let bot = Bot::builder("link-bot", env!("CARGO_PKG_VERSION"))
        .store_path(&store_path)
        .admin_help("🔗 !link (as a reply to a message) · !link <link>")
        .start(&config.matrix, &config.security)
        .await?;

    let state = State::new(bot.clone(), links, store);
    state.shares.keep_sweeping();
    inbound(&state).start().await?;
    bot.initial_sync().await;
    bot.run().await
}

/// What the bot receives: messages, `!link`, edits and deletions. No history is read: what
/// was said while the bot was away counts only as far as the first sync brings it and it is
/// still [`FRESH`].
fn inbound(state: &State) -> InboundBuilder {
    let (messages, commands, edits, redactions) =
        (state.clone(), state.clone(), state.clone(), state.clone());
    state
        .bot
        .inbound()
        .commands(handlers::COMMANDS)
        .require_encryption()
        .max_age(Kind::Message, FRESH)
        .max_age(Kind::Command, FRESH)
        .max_age(Kind::Edit, CHANGE_FRESH)
        .max_age(Kind::Redaction, CHANGE_FRESH)
        .late_decryption_window(FRESH)
        .on_message(move |event: Event, said: Said| {
            handlers::on_message(messages.clone(), event, said)
        })
        .on_command(move |event: Event, command: Command| {
            handlers::on_command(commands.clone(), event, command)
        })
        .on_edit(move |event: Event, edit: Edit| handlers::on_edit(edits.clone(), event, edit))
        .on_redaction(move |event: Event, redaction: Redaction| {
            handlers::on_redaction(redactions.clone(), event, redaction)
        })
}
