//! Configuration: `[links]`, its services (a platform, the frontend software and the
//! instance links go to) and what each room gets of them.
//!
//! Nothing has a destination unless the operator names one: a platform without a service is
//! off, and no instance is ever chosen by the bot.

use std::collections::{BTreeMap, HashSet};

use anyhow::{ensure, Context, Result};
use mxbot_common::{
    config::{MatrixConfig, SecurityConfig},
    frontends::{Frontend, Instance, Platform, Url},
    matrix_sdk::ruma::{OwnedRoomId, OwnedUserId, RoomId, UserId},
    share::{ShareConfig, Sharing},
};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Config {
    pub matrix: MatrixConfig,
    #[serde(default)]
    pub security: SecurityConfig,
    #[serde(default)]
    pub links: LinksConfig,
}

/// When the bot answers a link of a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Whenever someone posts one.
    Automatic,
    /// When someone asks (`!link`).
    OnDemand,
    /// Never.
    Disabled,
}

/// `[links]` as written.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinksConfig {
    /// Accounts whose messages are never answered (bridges, other bots).
    #[serde(default)]
    ignore_users: Vec<String>,
    /// Alternatives in one answer at most; a message's further links are left out.
    #[serde(default = "default_max_links")]
    max_links: usize,
    /// The operator's name for their frontends, shown in every answer ("Instagram via <name> ↗");
    /// none: "Instagram ↗".
    #[serde(default)]
    instance_name: Option<String>,
    #[serde(default)]
    services: BTreeMap<Platform, ServiceConfig>,
    #[serde(default)]
    rooms: BTreeMap<String, RoomConfig>,
    /// The operator's share gate, for frontends behind a login; none: plain addresses only.
    share: Option<ShareConfig>,
    /// Links to share further, in private chats with members ([`crate::private`]); none: a private
    /// chat is answered like any room.
    private: Option<PrivateConfig>,
}

fn default_max_links() -> usize {
    5
}

/// `[links.private]`. Who may: the members of `[security] dm_rooms`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrivateConfig {
    /// Links that open without an account, for one person within an hour at most.
    #[serde(default = "default_public_links")]
    pub public_links_per_hour: usize,
}

fn default_public_links() -> usize {
    20
}

/// `[links] instance_name` at most.
const MAX_INSTANCE_NAME: usize = 32;

/// `[links.services.<platform>]` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceConfig {
    frontend: Frontend,
    url: String,
    mode: Mode,
}

/// `[links.rooms."<room id>"]` as written: `default` for every service in the room, a
/// platform's name for that one.
#[derive(Deserialize)]
struct RoomConfig {
    default: Option<Mode>,
    #[serde(flatten)]
    services: BTreeMap<Platform, Mode>,
}

/// `[links]`, checked.
#[derive(Clone, Debug)]
pub struct Links {
    pub ignore_users: HashSet<OwnedUserId>,
    pub max_links: usize,
    pub instance_name: Option<String>,
    services: BTreeMap<Platform, Service>,
    rooms: BTreeMap<OwnedRoomId, Room>,
    pub share: Option<Sharing>,
    pub private: Option<PrivateConfig>,
}

/// A platform's frontend: the operator's instance of it, and when it answers.
#[derive(Clone, Debug)]
pub struct Service {
    pub instance: Instance,
    mode: Mode,
}

#[derive(Clone, Debug)]
struct Room {
    default: Option<Mode>,
    services: BTreeMap<Platform, Mode>,
}

impl LinksConfig {
    /// [`Self::checked`], with what it needs of `[security]`.
    pub fn checked_with(self, security: &SecurityConfig) -> Result<Links> {
        ensure!(
            self.private.is_none() || !security.dm_rooms.is_empty(),
            "[links.private] needs [security] dm_rooms: the rooms whose members may use it"
        );
        self.checked()
    }

    /// The configuration checked; an error names what is wrong and where.
    pub fn checked(self) -> Result<Links> {
        ensure!(
            (1..=20).contains(&self.max_links),
            "[links] max_links must be 1 to 20, not {}",
            self.max_links
        );
        // a word or two in every answer: one short line, nothing a client could read as markup
        let instance_name = self
            .instance_name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        if let Some(name) = &instance_name {
            ensure!(
                name.chars().count() <= MAX_INSTANCE_NAME && !name.chars().any(char::is_control),
                "[links] instance_name must be one line of at most {MAX_INSTANCE_NAME} characters"
            );
        }
        if let Some(private) = &self.private {
            ensure!(
                private.public_links_per_hour >= self.max_links,
                "[links.private] public_links_per_hour must be at least max_links ({})",
                self.max_links
            );
        }
        let ignore_users = self
            .ignore_users
            .iter()
            .map(|user| {
                UserId::parse(user.as_str())
                    .with_context(|| format!("[links] ignore_users: {user:?} is no Matrix user ID"))
            })
            .collect::<Result<_>>()?;

        let mut services = BTreeMap::new();
        for (platform, service) in self.services {
            let instance = Instance::new(platform, service.frontend, &service.url)
                .with_context(|| format!("[links.services.{}]", platform.key()))?;
            services.insert(
                platform,
                Service {
                    instance,
                    mode: service.mode,
                },
            );
        }

        let mut rooms = BTreeMap::new();
        for (id, room) in self.rooms {
            let at = format!("[links.rooms.{id:?}]");
            let id = RoomId::parse(id.as_str()).with_context(|| format!("{at} is no room ID"))?;
            for (platform, mode) in &room.services {
                ensure!(
                    *mode == Mode::Disabled || services.contains_key(platform),
                    "{at} sets {key}, but there is no [links.services.{key}]",
                    key = platform.key()
                );
            }
            rooms.insert(
                id,
                Room {
                    default: room.default,
                    services: room.services,
                },
            );
        }
        Ok(Links {
            ignore_users,
            max_links: self.max_links,
            instance_name,
            services,
            rooms,
            share: self.share.as_ref().map(ShareConfig::checked).transpose()?,
            private: self.private,
        })
    }
}

impl Links {
    /// The service of `platform` and when it answers in `room`: the room's setting for the
    /// platform, else the room's default, else the service's own mode. A disabled service
    /// stays off under a room's default: only the room's setting for that platform switches
    /// it on there. `None`: no service, or disabled there.
    pub fn service(&self, room: &RoomId, platform: Platform) -> Option<(&Service, Mode)> {
        let service = self.services.get(&platform)?;
        let room = self.rooms.get(room);
        let own = room.and_then(|room| room.services.get(&platform).copied());
        let default = room
            .and_then(|room| room.default)
            .filter(|_| service.mode != Mode::Disabled);
        let mode = own.or(default).unwrap_or(service.mode);
        (mode != Mode::Disabled).then_some((service, mode))
    }

    /// The platform whose frontend, the operator's own instance, `url` is a page of. Not its start
    /// page, and no share link: that opens by itself.
    pub fn own_page(&self, url: &Url) -> Option<Platform> {
        let page = url.path().len() > 1 && !url.path().starts_with("/~share/");
        self.services()
            .find(|(_, service)| page && service.instance.base.origin() == url.origin())
            .map(|(platform, _)| platform)
    }

    /// Whether `host` is one of the operator's frontends.
    pub fn is_own_host(&self, host: &str) -> bool {
        self.services()
            .any(|(_, service)| service.instance.base.host_str() == Some(host))
    }

    /// Whether any service answers anywhere; without one the bot has nothing to do.
    pub fn any_service(&self) -> bool {
        !self.services.is_empty()
    }

    /// The services by platform, for the log at the start.
    pub fn services(&self) -> impl Iterator<Item = (Platform, &Service)> {
        self.services
            .iter()
            .map(|(platform, service)| (*platform, service))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(toml: &str) -> Result<Links> {
        toml::from_str::<LinksConfig>(toml)?.checked()
    }

    fn room(id: &str) -> &RoomId {
        <&RoomId>::try_from(id).unwrap()
    }

    const SERVICES: &str = r#"
        [services.instagram]
        frontend = "kittygram"
        url = "https://ig.example.org"
        mode = "automatic"

        [services.youtube]
        frontend = "invidious"
        url = "https://yt.example.org/"
        mode = "on_demand"
    "#;

    /// The file at `path` in the repository, read as the bot reads its configuration.
    fn file(path: &str) -> Links {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
        let config: Config = mxbot_common::config::load_toml(&path).expect("the file is read");
        config.security.validate().expect("its [security] is valid");
        config
            .links
            .checked_with(&config.security)
            .expect("its [links] are valid")
    }

    #[test]
    fn private_links_need_rooms_whose_members_may() {
        let config = |rooms: &str, private: &str| {
            let config: Config = toml::from_str(&format!(
                "[matrix]\nhomeserver = \"https://example.org\"\nuser_id = \"@bot:example.org\"\n\
                 device_id = \"BOT\"\n\
                 [security]\n{rooms}\n[links.private]\n{private}"
            ))
            .unwrap();
            config.links.checked_with(&config.security)
        };
        let rooms = "dm_rooms = [\"!house:example.org\"]";
        let links = config(rooms, "").unwrap();
        assert_eq!(links.private.unwrap().public_links_per_hour, 20);
        assert!(config("", "").is_err());
        assert!(config(rooms, "public_links_per_hour = 4").is_err());
        assert!(super::tests::links("[private]\nwhatever = 1").is_err());
    }

    #[test]
    fn an_own_page_is_told_by_its_origin() {
        let links = links(SERVICES).unwrap();
        let own = |url: &str| links.own_page(&Url::parse(url).unwrap());
        assert_eq!(
            own("https://ig.example.org/p/a?x=1"),
            Some(Platform::Instagram)
        );
        for other in [
            "https://ig.example.org/",
            "https://ig.example.org/~share/abc/p/a",
            "http://ig.example.org/p/a",
            "https://ig.example.org:8443/p/a",
            "https://example.org/p/a",
        ] {
            assert_eq!(own(other), None, "{other}");
        }
    }

    #[test]
    fn the_example_configuration_is_read() {
        let links = file("config.toml.example");
        assert_eq!(links.services().count(), Platform::ALL.len());
        let quiet = room("!quiet:example.org");
        assert_eq!(
            links.service(quiet, Platform::Instagram).unwrap().1,
            Mode::Automatic
        );
        assert_eq!(
            links.service(quiet, Platform::Reddit).unwrap().1,
            Mode::OnDemand
        );
        // a disabled service stays off under a room's default
        assert!(links.service(quiet, Platform::Twitch).is_none());
        assert!(links
            .service(room("!nolinks:example.org"), Platform::Instagram)
            .is_none());
    }

    #[test]
    fn the_configuration_a_fleet_renders_is_read() {
        // A copy of what the operator's configuration repository renders (example values).
        let links = file("tests/house-infra-config.toml");
        assert_eq!(links.services().count(), Platform::ALL.len());
        assert_eq!(
            links
                .service(room("!friends:example.org"), Platform::Youtube)
                .unwrap()
                .1,
            Mode::OnDemand
        );
        assert!(links
            .service(room("!quiet:example.org"), Platform::Instagram)
            .is_none());
        assert!(links.share.is_some());
        assert_eq!(links.private.unwrap().public_links_per_hour, 20);
    }

    #[test]
    fn nothing_configured_means_nothing_answered() {
        let links = links("").unwrap();
        assert!(!links.any_service() && links.share.is_none());
        for platform in Platform::ALL {
            assert!(links.service(room("!a:example.org"), platform).is_none());
        }
    }

    #[test]
    fn a_service_answers_in_every_room_as_its_mode_says() {
        let links = links(SERVICES).unwrap();
        let (service, mode) = links
            .service(room("!a:example.org"), Platform::Instagram)
            .unwrap();
        assert_eq!(service.instance.base.as_str(), "https://ig.example.org/");
        assert_eq!(
            (service.instance.frontend, mode),
            (Frontend::Kittygram, Mode::Automatic)
        );
        let (_, mode) = links
            .service(room("!a:example.org"), Platform::Youtube)
            .unwrap();
        assert_eq!(mode, Mode::OnDemand);
        assert!(links
            .service(room("!a:example.org"), Platform::Reddit)
            .is_none());
    }

    #[test]
    fn a_room_overrides_per_service_then_by_its_default() {
        let links = links(&format!(
            "{SERVICES}\n[rooms.\"!quiet:example.org\"]\ndefault = \"on_demand\"\nyoutube = \"automatic\"\n\
             [rooms.\"!off:example.org\"]\ndefault = \"disabled\"\nreddit = \"disabled\""
        ))
        .unwrap();
        let mode = |room_id, platform| links.service(room(room_id), platform).map(|(_, m)| m);
        assert_eq!(
            mode("!quiet:example.org", Platform::Instagram),
            Some(Mode::OnDemand)
        );
        assert_eq!(
            mode("!quiet:example.org", Platform::Youtube),
            Some(Mode::Automatic)
        );
        assert_eq!(mode("!off:example.org", Platform::Instagram), None);
        assert_eq!(
            mode("!other:example.org", Platform::Instagram),
            Some(Mode::Automatic)
        );
    }

    #[test]
    fn a_disabled_service_is_switched_on_only_by_a_room_s_own_setting() {
        let services = SERVICES.replace("on_demand", "disabled");
        let links = links(&format!(
            "{services}\n[rooms.\"!all:example.org\"]\ndefault = \"automatic\"\n\
             [rooms.\"!trial:example.org\"]\nyoutube = \"on_demand\""
        ))
        .unwrap();
        let mode = |room_id, platform| links.service(room(room_id), platform).map(|(_, m)| m);
        assert_eq!(mode("!all:example.org", Platform::Youtube), None);
        assert_eq!(
            mode("!trial:example.org", Platform::Youtube),
            Some(Mode::OnDemand)
        );
        assert_eq!(mode("!other:example.org", Platform::Youtube), None);
    }

    #[test]
    fn every_platform_can_be_enabled_at_once() {
        let mut toml = String::new();
        for frontend in Frontend::ALL {
            let platform = frontend.platform();
            if toml.contains(&format!("[services.{}]", platform.key())) {
                continue;
            }
            toml.push_str(&format!(
                "[services.{}]\nfrontend = \"{}\"\nurl = \"https://{}.example.org\"\nmode = \"automatic\"\n",
                platform.key(),
                frontend.key(),
                platform.key()
            ));
        }
        let links = links(&toml).unwrap();
        for platform in Platform::ALL {
            assert!(
                links.service(room("!a:example.org"), platform).is_some(),
                "{platform:?}"
            );
        }
    }

    #[test]
    fn the_instance_name_is_optional() {
        assert_eq!(links("").unwrap().instance_name, None);
        assert_eq!(links("instance_name = \"  \"").unwrap().instance_name, None);
        assert_eq!(
            links("instance_name = \" Our House \"")
                .unwrap()
                .instance_name
                .as_deref(),
            Some("Our House")
        );
    }

    #[test]
    fn what_is_wrong_is_refused_with_its_place() {
        let service = |frontend: &str, url: &str| {
            format!("[services.youtube]\nfrontend = \"{frontend}\"\nurl = \"{url}\"\nmode = \"automatic\"")
        };
        for (toml, says) in [
            (service("redlib", "https://yt.example.org"), "frontend of reddit"),
            (service("invidious", "yt.example.org"), "no URL"),
            (service("invidious", "https://user:pw@yt.example.org"), "credentials"),
            (service("invidious", "https://yt.example.org/watch"), "origin"),
            (service("nonsense", "https://yt.example.org"), "unknown variant"),
            ("max_links = 0".to_owned(), "max_links"),
            (format!("instance_name = \"{}\"", "x".repeat(33)), "instance_name"),
            ("instance_name = \"a\\nb\"".to_owned(), "instance_name"),
            ("ignore_users = [\"alice\"]".to_owned(), "no Matrix user ID"),
            ("[rooms.\"nonsense\"]\ndefault = \"automatic\"".to_owned(), "no room ID"),
            ("[rooms.\"!a:example.org\"]\nreddit = \"automatic\"".to_owned(), "no [links.services.reddit]"),
            ("[rooms.\"!a:example.org\"]\nmyspace = \"automatic\"".to_owned(), "unknown variant"),
            ("[rooms.\"!a:example.org\"]\ndefault = \"sometimes\"".to_owned(), "unknown variant"),
            ("[services.myspace]\nfrontend = \"redlib\"\nurl = \"https://a.example\"\nmode = \"automatic\"".to_owned(), "unknown variant"),
            ("[services.youtube]\nfrontend = \"piped\"\nurl = \"https://a.example\"".to_owned(), "missing field `mode`"),
            ("fallback = \"https://a.example\"".to_owned(), "unknown field"),
            ("[share]\nurl = \"http://gate\"\ntoken = \"\"\nrooms = []".to_owned(), "[links.share] token"),
            ("[share]\nurl = \"http://gate\"\nrooms = []".to_owned(), "missing field `token`"),
            ("[share]\nurl = \"http://gate\"\ntoken = \"t\"\nrooms = [\"house\"]".to_owned(), "no room ID"),
        ] {
            let error = match links(&toml) {
                Ok(_) => panic!("accepted: {toml}"),
                Err(error) => format!("{error:#}"),
            };
            assert!(error.contains(says), "{toml}\n→ {error}");
        }
    }
}
