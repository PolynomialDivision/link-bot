//! What the bot keeps: which message it answered with which of its own, so that an edit or a
//! deletion of the message reaches the answer, and a message is answered once.
//!
//! One table in `link-bot.sqlite3` next to the Matrix store, held by `mxbot_common::ledger`
//! (the fleet's source → derived register, with its stable transaction IDs). A row is two
//! event IDs, the room, a time, two flags and a fingerprint of what the answer shows (a
//! number: an edit that changes nothing is not sent). No text, no link, no sender. Rows go
//! after [`KEEP`] or beyond [`MAX_ROWS`]: an older message's edit or deletion no longer
//! reaches its answer.
//!
//! A message in a private chat has two answers (`crate::private`), the second one in a row of its
//! own: `<event ID>#public`.
//!
//! And the shares of answers with share links (`mxbot_common::share`'s tables, keyed by the
//! answered message too): the share gate's IDs and when they end.

use std::{path::Path, time::Duration};

use anyhow::Result;
use mxbot_common::{
    ledger::{
        sqlite::{SqliteStore, Table},
        Ledger,
    },
    matrix_sdk::ruma::{EventId, RoomId},
    share::{self, Shares, Sharing},
    sqlite::{
        self,
        rusqlite::{self, OptionalExtension},
    },
};

/// How long an answer is remembered.
pub const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Answers remembered at most (the newest stay).
pub const MAX_ROWS: usize = 50_000;

/// The bot's migrations. Never edit one that has shipped: add the next.
const MIGRATIONS: &sqlite::Migrations = &[
    (
        1,
        "CREATE TABLE answers (
         source  TEXT PRIMARY KEY,
         room    TEXT NOT NULL,
         event   TEXT NOT NULL,
         created INTEGER NOT NULL,
         -- someone asked for it (!link): it also shows the services that answer on demand
         asked   INTEGER NOT NULL DEFAULT 0,
         -- a fingerprint of what it shows; NULL: not known
         shows   INTEGER
     );
     CREATE INDEX answers_created ON answers (created);",
    ),
    (2, share::SCHEMA),
    (
        3,
        "-- somebody deleted the answer: it stays deleted
     ALTER TABLE answers ADD COLUMN gone INTEGER NOT NULL DEFAULT 0;",
    ),
];

const ANSWERS: Table = Table::new("answers", "source", "room", "event", "created")
    .keep(KEEP)
    .max_rows(MAX_ROWS);

/// The ledger of answers: source is the answered message's event ID.
pub type Answers = Ledger<SqliteStore>;

/// What is kept about an answer besides where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// Someone asked for it (`!link`).
    pub asked: bool,
    /// The fingerprint of what it shows ([`fingerprint`]); `None`: not known. Taken from the
    /// plain addresses: the same with share links.
    pub shows: Option<i64>,
}

/// A fingerprint of `text` (FNV-1a, 64 bits): the same text, the same number, in every
/// version of the bot.
pub fn fingerprint(text: &str) -> i64 {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    hash as i64
}

#[derive(Clone)]
pub struct Store {
    db: sqlite::Db,
    pub answers: Answers,
}

impl Store {
    /// Open (or create) the database at `path`; one from a newer version is refused.
    pub async fn open(path: &Path) -> Result<Self> {
        let options = sqlite::Options {
            secure_delete: true,
        };
        Ok(Self::on(sqlite::Db::open(path, MIGRATIONS, options).await?))
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::on(sqlite::Db::from_connection(
            sqlite::memory_connection(MIGRATIONS).unwrap(),
        ))
    }

    fn on(db: sqlite::Db) -> Self {
        Self {
            answers: Ledger::new("link", SqliteStore::on(&db, ANSWERS)),
            db,
        }
    }

    /// The share links of the answers, over this database.
    pub fn shares(&self, sharing: Option<Sharing>) -> Shares {
        Shares::new(sharing, &self.db)
    }

    /// Somebody deleted `event` in `room`: if it is an answer, it is noted as gone. The message
    /// it answered.
    pub async fn deleted(&self, room: &RoomId, event: &EventId) -> Result<Option<String>> {
        let (room, event) = (room.to_string(), event.to_string());
        self.db
            .run(move |conn| {
                Ok(conn
                    .query_row(
                        "UPDATE answers SET gone = 1 WHERE event = ?1 AND room = ?2
                         RETURNING source",
                        [event, room],
                        |row| row.get(0),
                    )
                    .optional()?)
            })
            .await
    }

    /// Whether somebody deleted the answer to `source`.
    pub async fn is_gone(&self, source: &str) -> Result<bool> {
        let source = source.to_string();
        self.db
            .run(move |conn| {
                Ok(conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM answers WHERE source = ?1 AND gone = 1)",
                    [source],
                    |row| row.get(0),
                )?)
            })
            .await
    }

    /// What is kept about the answer to `source`, if it has one.
    pub async fn shown(&self, source: &str) -> Result<Option<Shown>> {
        let source = source.to_string();
        self.db
            .run(move |conn| {
                conn.query_row(
                    "SELECT asked, shows FROM answers WHERE source = ?1",
                    [&source],
                    |row| {
                        Ok(Shown {
                            asked: row.get(0)?,
                            shows: row.get(1)?,
                        })
                    },
                )
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other.into()),
                })
            })
            .await
    }

    /// The answer to `source` shows `shown` now.
    pub async fn set_shown(&self, source: &str, shown: Shown) -> Result<()> {
        let source = source.to_string();
        self.db
            .run(move |conn| {
                conn.execute(
                    "UPDATE answers SET asked = ?2, shows = ?3 WHERE source = ?1",
                    rusqlite::params![source, shown.asked, shown.shows],
                )?;
                Ok(())
            })
            .await
    }

    /// The share gate's IDs kept, with whether they are still to be ended.
    #[cfg(test)]
    pub fn share_rows(&self) -> Vec<(String, bool)> {
        self.db
            .with(|conn| {
                let rows = conn
                    .prepare("SELECT id, ending FROM mxbot_shares ORDER BY id")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .unwrap()
    }

    /// The whole database as the bytes of its file.
    #[cfg(test)]
    pub fn bytes(&self) -> Vec<u8> {
        let copy = std::env::temp_dir().join(format!("link-copy-{:p}", self));
        let _ = std::fs::remove_file(&copy);
        self.db
            .with(|conn| Ok(conn.execute("VACUUM INTO ?1", [copy.to_str().unwrap()])?))
            .unwrap();
        let bytes = std::fs::read(&copy).unwrap();
        std::fs::remove_file(&copy).unwrap();
        bytes
    }

    #[cfg(test)]
    pub fn rows(&self) -> Vec<(String, String, String, bool)> {
        self.db
            .with(|conn| {
                let mut stmt =
                    conn.prepare("SELECT source, room, event, asked FROM answers ORDER BY rowid")?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .unwrap()
    }
}
