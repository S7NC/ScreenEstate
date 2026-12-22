use crate::{
    fail,
    identity::{self, Keyring, Vault},
    media::{Cache, ImageJob, LiveUploader, Uploader},
    nostr::{self, LiveRelay, Outcome, Relay},
    *,
};
use ::nostr::{Event, EventBuilder, JsonUtil, Keys, Kind, PublicKey, Timestamp, ToBech32};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

#[derive(Clone, Default, Serialize, Deserialize)]
struct Account {
    generated: bool,
    #[serde(default)]
    recovery_phrase_required: bool,
    #[serde(default)]
    creation_pending: bool,
    exported: bool,
    terms: Option<Consent>,
    profile: Option<Profile>,
    onboarded: bool,
    #[serde(default)]
    nip05: crate::nip05::Saved,
}
#[derive(Clone, Serialize, Deserialize)]
struct Consent {
    version: String,
    timestamp: u64,
    pubkey: String,
    license: String,
}
#[derive(Clone, Serialize)]
struct Draft {
    change: Change,
    baseline: Option<Event>,
    source: Option<Listing>,
    translations: Vec<Vec<String>>,
    manual: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    demo_aliases: Vec<String>,
}
impl<'de> Deserialize<'de> for Draft {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Stored {
            change: Value,
            baseline: Option<Event>,
            source: Option<Listing>,
            translations: Vec<Vec<String>>,
            manual: bool,
            #[serde(default)]
            demo_aliases: Vec<String>,
        }
        let mut stored = Stored::deserialize(deserializer)?;
        if let Some(baseline) = &stored.baseline {
            let listing = nostr::parse(baseline).map_err(serde::de::Error::custom)?;
            if let Some(draft) = stored
                .change
                .get_mut("draft")
                .and_then(Value::as_object_mut)
            {
                // Pre-review 0.2 drafts omitted these fields. Explicit null is a removal,
                // but an absent key must hydrate from the signed baseline instead.
                for (key, value) in [("summary", listing.summary), ("status", listing.status)] {
                    draft.entry(key).or_insert_with(|| json!(value));
                }
            }
        }
        Ok(Self {
            change: serde_json::from_value(stored.change).map_err(serde::de::Error::custom)?,
            baseline: stored.baseline,
            source: stored.source,
            translations: stored.translations,
            manual: stored.manual,
            demo_aliases: stored.demo_aliases,
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    title: String,
    target: String,
    blossom: String,
    listing: Option<Listing>,
    profile: Option<Profile>,
    source: Option<Listing>,
    images: Vec<ImageJob>,
    done: HashSet<String>,
    attempted: bool,
    accepted: bool,
    baseline_id: Option<String>,
    revision: String,
    status: String,
    error: Option<String>,
}

struct Nip05Request {
    public: String,
    identifier: String,
    url: url::Url,
    claim: Option<String>,
    session: u64,
    revision: u64,
    started_at: u64,
}

struct PreviewRequest {
    public: String,
    session: u64,
    covers: Vec<PreviewCover>,
}
struct PreviewCover {
    id: String,
    source: String,
    rendition: String,
    source_revision: String,
    outcome: Option<std::result::Result<String, String>>,
}
struct ScanSnapshot {
    public: String,
    session: u64,
    settings: Settings,
    generation: u64,
    revision: String,
}
impl PreviewRequest {
    fn download<F: crate::net::Fetch>(
        mut self,
        mut network: impl FnMut(&url::Url) -> Result<F>,
    ) -> Self {
        // Only native fetch/decode happens here; this request has no cache or Store handle.
        for cover in &mut self.covers {
            cover.outcome = Some(
                crate::media::fetch_preview(&cover.rendition, &mut network)
                    .map_err(|error| crate::media::preview_error(&error)),
            );
        }
        self
    }
}

pub struct Store {
    db: Connection,
    cache: Cache,
    active: Option<String>,
    keys: Option<Keys>,
    pending_creation: Option<(Keys, zeroize::Zeroizing<String>)>,
    nip05_session: u64,
    scan_generation: u64,
    settings: Settings,
    vault: Box<dyn Vault>,
    relay: Box<dyn Relay>,
    uploader: Box<dyn Uploader>,
}
impl Store {
    pub fn open(directory: impl AsRef<Path>) -> Result<Self> {
        std::fs::create_dir_all(&directory)?;
        let db = Connection::open(directory.as_ref().join("client.sqlite3"))?;
        let cache = Cache::new(directory.as_ref().join("client-images"))?;
        Self::init(
            db,
            cache,
            Box::new(Keyring),
            Box::new(LiveRelay),
            Box::new(LiveUploader),
        )
    }
    fn init(
        db: Connection,
        cache: Cache,
        vault: Box<dyn Vault>,
        relay: Box<dyn Relay>,
        uploader: Box<dyn Uploader>,
    ) -> Result<Self> {
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;
            CREATE TABLE IF NOT EXISTS config(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS accounts(pubkey TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS events(pubkey TEXT NOT NULL, id TEXT NOT NULL, raw TEXT NOT NULL, PRIMARY KEY(pubkey,id));
            CREATE TABLE IF NOT EXISTS drafts(pubkey TEXT NOT NULL, id TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY(pubkey,id));
            CREATE TABLE IF NOT EXISTS demo_listings(pubkey TEXT NOT NULL, id TEXT NOT NULL, value TEXT, PRIMARY KEY(pubkey,id));
            CREATE TABLE IF NOT EXISTS mappings(pubkey TEXT NOT NULL, source_id TEXT NOT NULL, listing_id TEXT NOT NULL, snapshot TEXT NOT NULL, PRIMARY KEY(pubkey,source_id));
            CREATE TABLE IF NOT EXISTS scans(pubkey TEXT PRIMARY KEY, report TEXT NOT NULL, inventory TEXT NOT NULL, complete_inventory TEXT);
            CREATE TABLE IF NOT EXISTS outbox(pubkey TEXT NOT NULL, id TEXT PRIMARY KEY, listing_id TEXT, raw TEXT NOT NULL, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS profile_pictures(pubkey TEXT PRIMARY KEY, id TEXT NOT NULL, blossom TEXT NOT NULL, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS preview_sources(pubkey TEXT NOT NULL, source TEXT NOT NULL, rendition TEXT NOT NULL, PRIMARY KEY(pubkey,source));
            CREATE TABLE IF NOT EXISTS preview_errors(pubkey TEXT NOT NULL, listing_id TEXT NOT NULL, source TEXT NOT NULL, rendition TEXT NOT NULL, source_revision TEXT NOT NULL, message TEXT NOT NULL, PRIMARY KEY(pubkey,listing_id));
            CREATE TRIGGER IF NOT EXISTS immutable_outbox BEFORE UPDATE OF raw ON outbox BEGIN SELECT RAISE(ABORT,'Signed outbox events are immutable'); END;")?;
        let active = db
            .query_row("SELECT value FROM config WHERE key='active'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?;
        let settings = db
            .query_row("SELECT value FROM config WHERE key='settings'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            db,
            cache,
            active,
            keys: None,
            pending_creation: None,
            nip05_session: 0,
            scan_generation: 0,
            settings,
            vault,
            relay,
            uploader,
        })
    }
    fn public(&self) -> Result<String> {
        self.active
            .clone()
            .ok_or_else(|| fail("Create or log in to an identity first"))
    }
    fn pending_identity(&self) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT value FROM config WHERE key='pending_identity'",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }
    fn unlocked(&self) -> Result<&Keys> {
        let keys = self
            .keys
            .as_ref()
            .ok_or_else(|| fail("Unlock the existing identity first"))?;
        if self.active.as_ref() != Some(&keys.public_key().to_hex()) {
            return Err(fail("Unlocked key does not match the active identity"));
        }
        Ok(keys)
    }
    fn account(&self) -> Result<Account> {
        let public = self.public()?;
        let value: String = self.db.query_row(
            "SELECT value FROM accounts WHERE pubkey=?1",
            [&public],
            |r| r.get(0),
        )?;
        Ok(serde_json::from_str(&value)?)
    }
    fn put_account(&self, account: &Account) -> Result<()> {
        self.db.execute("INSERT INTO accounts VALUES(?1,?2) ON CONFLICT(pubkey) DO UPDATE SET value=excluded.value", params![self.public()?, serde_json::to_string(account)?])?;
        Ok(())
    }
    fn terms(&self) -> Result<()> {
        self.unlocked()?;
        let public = self.public()?;
        if !self
            .account()?
            .terms
            .is_some_and(|t| t.version == TERMS_VERSION && t.pubkey == public && t.timestamp > 0)
        {
            return Err(fail("Explicit acceptance of the current terms and CC0-1.0 is required before any public write; private keys are never CC0"));
        }
        Ok(())
    }
    fn rows<T: DeserializeOwned>(&self, table: &str) -> Result<Vec<T>> {
        let mut stmt = self.db.prepare(&format!(
            "SELECT value FROM {table} WHERE pubkey=?1 ORDER BY rowid"
        ))?;
        let values = stmt
            .query_map([self.public()?], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        values
            .into_iter()
            .map(|s| serde_json::from_str(&s).map_err(Into::into))
            .collect()
    }
    fn events(&self) -> Result<Vec<Event>> {
        let mut stmt = self
            .db
            .prepare("SELECT raw FROM events WHERE pubkey=?1 ORDER BY id")?;
        let raw = stmt
            .query_map([self.public()?], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        raw.into_iter()
            .map(|s| Event::from_json(s).map_err(|_| fail("Invalid stored raw event")))
            .collect()
    }
    fn baseline(&self, id: &str) -> Result<Option<Event>> {
        let raw = self
            .db
            .query_row(
                "SELECT raw FROM events WHERE pubkey=?1 AND id=?2",
                params![self.public()?, id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        raw.map(|s| Event::from_json(s).map_err(|_| fail("Invalid stored event")))
            .transpose()
    }
    fn save_event(&self, event: &Event) -> Result<()> {
        if event.pubkey.to_hex() != self.public()? {
            return Err(fail(
                "Cannot store another author's event as an editable baseline",
            ));
        }
        let id = nostr::parse(event)?.id;
        if let Some(old) = self.baseline(&id)? {
            if old.created_at > event.created_at
                || (old.created_at == event.created_at && old.id < event.id)
            {
                return Ok(());
            }
        }
        self.db.execute("INSERT INTO events VALUES(?1,?2,?3) ON CONFLICT(pubkey,id) DO UPDATE SET raw=excluded.raw", params![self.public()?, id, event.as_json()])?;
        Ok(())
    }
    fn draft(&self, id: &str) -> Result<Option<Draft>> {
        let raw = self
            .db
            .query_row(
                "SELECT value FROM drafts WHERE pubkey=?1 AND id=?2",
                params![self.public()?, id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        raw.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }
    fn save_draft(&self, draft: &Draft) -> Result<()> {
        self.db.execute("INSERT INTO drafts VALUES(?1,?2,?3) ON CONFLICT(pubkey,id) DO UPDATE SET value=excluded.value", params![self.public()?, draft.change.id, serde_json::to_string(draft)?])?;
        Ok(())
    }
    fn is_demo(&self, id: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM demo_listings WHERE pubkey=?1 AND id=?2)",
            params![self.public()?, id],
            |row| row.get(0),
        )?)
    }
    fn mark_demo(&self, id: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO demo_listings(pubkey,id) VALUES(?1,?2) ON CONFLICT(pubkey,id) DO NOTHING",
            params![self.public()?, id],
        )?;
        Ok(())
    }
    fn demo_snapshot(&self, id: &str) -> Result<Option<Draft>> {
        let value: Option<String> = self
            .db
            .query_row(
                "SELECT value FROM demo_listings WHERE pubkey=?1 AND id=?2 AND value IS NOT NULL",
                params![self.public()?, id],
                |row| row.get(0),
            )
            .optional()?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }
    fn demo_snapshots(&self) -> Result<Vec<Draft>> {
        let mut stmt = self.db.prepare(
            "SELECT value FROM demo_listings WHERE pubkey=?1 AND value IS NOT NULL ORDER BY id",
        )?;
        let values = stmt
            .query_map([self.public()?], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        values
            .into_iter()
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .collect()
    }
    pub fn client_state(&self) -> Result<AppState> {
        let account = if self.active.is_some() {
            Some(self.account()?)
        } else {
            None
        };
        let npub = self
            .active
            .as_ref()
            .map(|p| {
                PublicKey::from_hex(p)
                    .map(|p| p.to_bech32().expect("public key encoding is infallible"))
                    .map_err(|_| fail("Invalid stored public key"))
            })
            .transpose()?;
        let mut state = AppState {
            identity: Identity {
                public_key: self.active.clone(),
                npub,
                locked: self.keys.is_none(),
                key_exported: account.as_ref().is_some_and(|a| a.exported),
                creation_pending: self.active.is_none() && self.pending_identity()?.is_some(),
            },
            profile: account.as_ref().and_then(|a| a.profile.clone()),
            nip05: account
                .as_ref()
                .map(|a| {
                    a.nip05.state(
                        self.active.as_deref().unwrap_or_default(),
                        a.profile.as_ref().and_then(|p| p.nip05.as_deref()),
                        crate::now(),
                    )
                })
                .unwrap_or_default(),
            settings: self.settings.clone(),
            language_chosen: self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM config WHERE key='settings')",
                [],
                |r| r.get(0),
            )?,
            terms_accepted: account
                .as_ref()
                .and_then(|a| a.terms.as_ref())
                .is_some_and(|t| {
                    t.version == TERMS_VERSION && Some(&t.pubkey) == self.active.as_ref()
                }),
            onboarded: account.as_ref().is_some_and(|a| a.onboarded),
            listings: vec![],
            scan: None,
            changes: vec![],
            deliveries: vec![],
            previews: BTreeMap::new(),
            preview_errors: BTreeMap::new(),
        };
        if self.active.is_none() {
            return Ok(state);
        }
        let mut listings = BTreeMap::new();
        for event in self.events()? {
            let listing = nostr::parse(&event)?;
            listings.insert(listing.id.clone(), listing);
        }
        let scan = self
            .db
            .query_row(
                "SELECT report,inventory FROM scans WHERE pubkey=?1",
                [self.public()?],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((report, inventory)) = scan {
            state.scan = Some(serde_json::from_str(&report)?);
            for listing in serde_json::from_str::<Vec<Listing>>(&inventory)? {
                listings.entry(listing.id.clone()).or_insert(listing);
            }
        }
        for snapshot in self.demo_snapshots()? {
            let mut listing = snapshot.change.draft;
            if let Some(current) = listings.get(&listing.id) {
                listing.event_id = current.event_id.clone();
                listing.updated_at = current.updated_at;
            }
            listings.insert(listing.id.clone(), listing);
        }
        for saved in self.rows::<Draft>("drafts")? {
            let mut draft = self.build_draft(
                saved.change.draft.clone(),
                saved.baseline.clone(),
                saved.source.clone(),
                saved.translations.clone(),
                saved.manual,
            )?;
            // These holds come from publishing, not local field validation. A state
            // read must not silently acknowledge a remote change or retry an image.
            for issue in &saved.change.issues {
                if (issue.starts_with("Remote revision changed or disappeared;")
                    || issue.starts_with("Gallery image was not uploaded:"))
                    && !draft.change.issues.contains(issue)
                {
                    draft.change.issues.push(issue.clone());
                }
            }
            draft.change.can_publish = draft.change.issues.is_empty();
            if serde_json::to_value(&draft)? != serde_json::to_value(&saved)? {
                self.save_draft(&draft)?;
            }
            draft.change.publication_blocker = self
                .has_pending(&draft.change.listing_id)?
                .then(|| "pending-delivery".into());
            listings.insert(draft.change.listing_id.clone(), draft.change.draft.clone());
            state.changes.push(draft.change);
        }
        state.listings = listings.into_values().collect();
        // State reads only hydrate local covers, keyed by each listing's current first URL.
        for listing in &state.listings {
            if let Some(source) = listing.images.first() {
                let rendition = self.preview_source(source)?;
                if let Some(preview) = self.cache.cached_preview_for(source, &rendition) {
                    state.previews.insert(listing.id.clone(), preview);
                }
            }
        }
        let mut stmt = self.db.prepare("SELECT listing_id,source,rendition,source_revision,message FROM preview_errors WHERE pubkey=?1")?;
        let errors = stmt
            .query_map([self.public()?], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for (id, source, rendition, source_revision, message) in errors {
            let current = state.listings.iter().find(|listing| listing.id == id);
            if let Some(listing) = current.filter(|listing| listing.images.first() == Some(&source))
            {
                if self.preview_context(listing)? == source_revision
                    && self.preview_source(&source)? == rendition
                {
                    state.preview_errors.insert(id, message);
                    continue;
                }
            }
            self.db.execute(
                "DELETE FROM preview_errors WHERE pubkey=?1 AND listing_id=?2",
                params![self.public()?, id],
            )?;
        }
        let mut stmt = self.db.prepare(
            "SELECT id,value FROM outbox WHERE pubkey=?1 AND (
                json_extract(value,'$.status') NOT IN ('accepted','rejected','cancelled-images') OR
                rowid IN (SELECT rowid FROM outbox WHERE pubkey=?1 ORDER BY rowid DESC LIMIT 200)
            ) ORDER BY rowid DESC",
        )?;
        let jobs = stmt
            .query_map([self.public()?], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for (id, value) in jobs {
            let pending: Pending = serde_json::from_str(&value)?;
            state.deliveries.push(Delivery {
                id: id.clone(),
                kind: if pending.profile.is_some() {
                    "profile"
                } else {
                    "listing"
                }
                .into(),
                title: pending.title,
                status: pending.status,
                error: pending.error,
                event_id: Some(id),
            });
        }
        Ok(state)
    }
    fn activate(&mut self, keys: Keys, generated: bool) -> Result<AppState> {
        let public = keys.public_key().to_hex();
        let existing: Option<String> = self
            .db
            .query_row(
                "SELECT value FROM accounts WHERE pubkey=?1",
                [&public],
                |r| r.get(0),
            )
            .optional()?;
        let existing = existing
            .map(|value| serde_json::from_str::<Account>(&value))
            .transpose()?;
        let mut account = existing.unwrap_or(Account {
            generated,
            ..Account::default()
        });
        self.vault.put(&keys)?;
        let restored = identity::stored_key(self.vault.as_ref(), &public)?;
        if restored.secret_key() != keys.secret_key() {
            return Err(fail("OS key store verification failed"));
        }
        // Automatic creation must verify both entries. Explicit backup imports may
        // restore signing access without a phrase, but never downgrade its marker.
        if generated && account.creation_pending {
            let (restored, _) = identity::stored(self.vault.as_ref(), &public, true)?;
            if restored.secret_key() != keys.secret_key() {
                return Err(fail("OS key store verification failed"));
            }
        }
        let was_pending = account.creation_pending;
        account.creation_pending = false;
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO accounts VALUES(?1,?2)",
            params![public, serde_json::to_string(&account)?],
        )?;
        if was_pending {
            tx.execute("UPDATE accounts SET value=json_set(value,'$.creation_pending',json('false')) WHERE pubkey=?1", [&public])?;
        }
        tx.execute("INSERT INTO config VALUES('active',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [&public])?;
        tx.execute(
            "DELETE FROM config WHERE key='pending_identity' AND value=?1",
            [&public],
        )?;
        tx.commit()?;
        if self
            .pending_creation
            .as_ref()
            .is_some_and(|(keys, _)| keys.public_key().to_hex() == public)
        {
            self.pending_creation = None;
        }
        self.keys = Some(keys);
        self.active = Some(public);
        self.nip05_session = self.nip05_session.wrapping_add(1);
        self.client_state()
    }
    pub fn create_identity(&mut self) -> Result<AppState> {
        if self.active.is_some() {
            return Err(fail(
                "Log out before explicitly creating a different identity",
            ));
        }
        let public = if let Some(public) = self.pending_identity()? {
            let value: String = self.db.query_row(
                "SELECT value FROM accounts WHERE pubkey=?1",
                [&public],
                |r| r.get(0),
            )?;
            let account: Account = serde_json::from_str(&value)?;
            if !account.creation_pending || !account.generated || !account.recovery_phrase_required
            {
                return Err(fail(
                    "Unfinished reservation does not belong to a never-activated creation",
                ));
            }
            if self.pending_creation.is_none() {
                let phrase = self.vault.get_phrase(&public)?.ok_or_else(|| fail(
                    "Unfinished creation has no saved recovery phrase; import its original backup or explicitly abandon it",
                ))?;
                let (keys, phrase) = identity::import_with_phrase(&phrase, "").map_err(|_| {
                    fail("Saved recovery phrase is invalid; unfinished identity was not replaced")
                })?;
                let phrase = phrase.ok_or_else(|| fail("Saved recovery phrase is invalid"))?;
                if keys.public_key().to_hex() != public {
                    return Err(fail(
                        "Saved recovery phrase does not match the unfinished identity",
                    ));
                }
                self.pending_creation = Some((keys, phrase));
            }
            public
        } else {
            let (keys, phrase) = identity::generate()?;
            let public = keys.public_key().to_hex();
            let account = Account {
                generated: true,
                recovery_phrase_required: true,
                creation_pending: true,
                ..Account::default()
            };
            let tx = self.db.transaction()?;
            tx.execute(
                "INSERT INTO accounts VALUES(?1,?2)",
                params![public, serde_json::to_string(&account)?],
            )?;
            tx.execute(
                "INSERT INTO config VALUES('pending_identity',?1)",
                [&public],
            )?;
            tx.commit()?;
            self.pending_creation = Some((keys, phrase));
            public
        };
        let (keys, phrase) = self
            .pending_creation
            .as_ref()
            .ok_or_else(|| fail("Unfinished identity is unavailable"))?;
        if keys.public_key().to_hex() != public {
            return Err(fail("Unfinished identity does not match its reservation"));
        }
        // Retain the original pair in native memory on every failure, and save the
        // phrase first so a restart can repair a failed private-key write.
        self.vault.put_phrase(&public, phrase)?;
        self.activate(keys.clone(), true)
    }
    pub fn abandon_pending_identity(&mut self) -> Result<AppState> {
        if self.active.is_some() || self.keys.is_some() {
            return Err(fail("Log out before abandoning an unfinished creation"));
        }
        let public = self
            .pending_identity()?
            .ok_or_else(|| fail("There is no unfinished creation to abandon"))?;
        let tx = self.db.transaction()?;
        let value: String = tx.query_row(
            "SELECT value FROM accounts WHERE pubkey=?1",
            [&public],
            |r| r.get(0),
        )?;
        let account: Account = serde_json::from_str(&value)?;
        if !account.creation_pending
            || !account.generated
            || !account.recovery_phrase_required
            || account.exported
            || account.onboarded
            || account.terms.is_some()
            || account.profile.is_some()
            || account.nip05.skipped
            || account.nip05.revision != 0
            || account.nip05.evidence.is_some()
        {
            return Err(fail(
                "Only a never-activated unfinished creation can be abandoned",
            ));
        }
        let occupied: bool = tx.query_row(
            "SELECT EXISTS(
            SELECT 1 FROM config WHERE key='active'
            UNION ALL SELECT 1 FROM events WHERE pubkey=?1
            UNION ALL SELECT 1 FROM outbox WHERE pubkey=?1
            UNION ALL SELECT 1 FROM drafts WHERE pubkey=?1
            UNION ALL SELECT 1 FROM demo_listings WHERE pubkey=?1
            UNION ALL SELECT 1 FROM mappings WHERE pubkey=?1
            UNION ALL SELECT 1 FROM scans WHERE pubkey=?1
            UNION ALL SELECT 1 FROM profile_pictures WHERE pubkey=?1
            UNION ALL SELECT 1 FROM preview_sources WHERE pubkey=?1
            UNION ALL SELECT 1 FROM preview_errors WHERE pubkey=?1
        )",
            [&public],
            |r| r.get(0),
        )?;
        if occupied {
            return Err(fail(
                "An identity with saved account data cannot be abandoned",
            ));
        }
        tx.execute("DELETE FROM accounts WHERE pubkey=?1", [&public])?;
        tx.execute(
            "DELETE FROM config WHERE key='pending_identity' AND value=?1",
            [&public],
        )?;
        tx.commit()?;
        self.pending_creation = None;
        // Deliberately leave unused OS entries intact: deleting them could destroy
        // valid credentials retained independently of this unfinished reservation.
        self.nip05_session = self.nip05_session.wrapping_add(1);
        self.client_state()
    }
    pub fn login_identity(&mut self, secret: &str, passphrase: &str) -> Result<AppState> {
        let (keys, phrase) = identity::import_with_phrase(secret, passphrase)?;
        if let Some(phrase) = phrase {
            let required: bool = self
                .db
                .query_row(
                    "SELECT value FROM accounts WHERE pubkey=?1",
                    [keys.public_key().to_hex()],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .map(|value| serde_json::from_str::<Account>(&value))
                .transpose()?
                .is_some_and(|account| account.recovery_phrase_required);
            if required {
                self.vault
                    .put_phrase(&keys.public_key().to_hex(), &phrase)?;
                let saved = self
                    .vault
                    .get_phrase(&keys.public_key().to_hex())?
                    .ok_or_else(|| fail("OS recovery phrase store verification failed"))?;
                if saved.as_str() != phrase.as_str() {
                    return Err(fail("OS recovery phrase store verification failed"));
                }
            }
        }
        self.activate(keys, false)?;
        // Login remains possible offline, but every save still requires a successful fresh read.
        let _ = self.refresh_profile();
        self.client_state()
    }
    pub fn unlock_identity(&mut self) -> Result<AppState> {
        let public = self.public()?;
        let keys = identity::stored_key(self.vault.as_ref(), &public)?;
        self.keys = Some(keys);
        self.nip05_session = self.nip05_session.wrapping_add(1);
        self.client_state()
    }
    pub fn reveal_identity(&self, expected_public_key: &str) -> Result<IdentityReveal> {
        let unlocked = self.unlocked()?;
        let public = self.public()?;
        if public != expected_public_key {
            return Err(fail(
                "Selected identity changed; request the active identity again",
            ));
        }
        let (keys, phrase) = identity::stored(
            self.vault.as_ref(),
            &public,
            self.account()?.recovery_phrase_required,
        )?;
        if keys.secret_key() != unlocked.secret_key() {
            return Err(fail("OS key store verification failed"));
        }
        Ok(IdentityReveal {
            public_key: public,
            npub: keys
                .public_key()
                .to_bech32()
                .map_err(|_| fail("Cannot encode public key"))?,
            nsec: keys
                .secret_key()
                .to_bech32()
                .map_err(|_| fail("Cannot encode private key"))?,
            recovery_phrase: phrase.map(|phrase| phrase.to_string()),
        })
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn export_key_shared(
        shared: &std::sync::Mutex<Self>,
        picker: impl FnOnce() -> Result<Option<std::path::PathBuf>>,
    ) -> Result<bool> {
        let lock = || {
            shared
                .lock()
                .map_err(|_| fail("Client lock unavailable; restart the application"))
        };
        let (public, session) = {
            let store = lock()?;
            store.unlocked()?;
            (store.public()?, store.nip05_session)
        };
        let Some(path) = picker()? else {
            return Ok(false);
        };
        let mut store = lock()?;
        if store.nip05_session != session || store.public()? != public {
            return Err(fail(
                "Identity session changed while exporting; choose the backup again",
            ));
        }
        // Hold the lock through validation, secret reads and the atomic write.
        store.export_to(&path)
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn export_to(&mut self, path: &Path) -> Result<bool> {
        let unlocked = self.unlocked()?;
        let (keys, phrase) = identity::stored(
            self.vault.as_ref(),
            &self.public()?,
            self.account()?.recovery_phrase_required,
        )?;
        if keys.secret_key() != unlocked.secret_key() {
            return Err(fail("OS key store verification failed"));
        }
        identity::export(&keys, path, phrase.as_ref().map(|p| p.as_str())).map_err(|_| {
            fail("Private backup could not be written securely; export was not recorded")
        })?;
        let mut account = self.account()?;
        account.exported = true;
        self.put_account(&account)?;
        Ok(true)
    }
    pub fn logout(&mut self) -> Result<AppState> {
        self.db
            .execute("DELETE FROM config WHERE key='active'", [])?;
        self.keys = None;
        self.active = None;
        self.nip05_session = self.nip05_session.wrapping_add(1);
        self.client_state()
    }
    pub fn save_settings(&mut self, settings: Settings) -> Result<AppState> {
        nostr::relay_url(&settings.relay_url)?;
        nostr::relay_url(&settings.profile_relay_url)?;
        let blossom = crate::net::https_url(&settings.blossom_url)?;
        if blossom.path() != "/" || blossom.query().is_some() {
            return Err(fail("Blossom must be a public HTTPS server root"));
        }
        if !["nl", "fr", "en", "de"].contains(&settings.language.as_str()) {
            return Err(fail("Unsupported interface language"));
        }
        self.db.execute("INSERT INTO config VALUES('settings',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [serde_json::to_string(&settings)?])?;
        self.settings = settings;
        self.scan_generation = self.scan_generation.wrapping_add(1);
        if self.active.is_some() {
            for mut draft in self.rows::<Draft>("drafts")? {
                let refreshed = self.build_draft(
                    draft.change.draft.clone(),
                    draft.baseline.clone(),
                    draft.source.clone(),
                    draft.translations.clone(),
                    draft.manual,
                )?;
                draft.change.revision = refreshed.change.revision;
                self.save_draft(&draft)?;
            }
        }
        self.client_state()
    }
    pub fn prepare_nip05(&self, identifier: &str) -> Result<Nip05Document> {
        crate::nip05::document(identifier, &self.public()?)
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn export_nip05_shared(
        store: &std::sync::Mutex<Self>,
        identifier: &str,
        picker: impl FnOnce() -> Result<Option<std::path::PathBuf>>,
    ) -> Result<bool> {
        let lock = || {
            store
                .lock()
                .map_err(|_| fail("Client lock unavailable; restart the application"))
        };
        let (document, session) = {
            let store = lock()?;
            (store.prepare_nip05(identifier)?, store.nip05_session)
        };
        // Waiting for a native save dialog never holds the Store mutex.
        let Some(path) = picker()? else {
            return Ok(false);
        };
        {
            let store = lock()?;
            if store.nip05_session != session
                || store.prepare_nip05(identifier)?.json != document.json
            {
                return Err(fail(
                    "Identity changed while exporting; prepare the NIP-05 document again",
                ));
            }
        }
        std::fs::write(path, document.json)?;
        Ok(true)
    }
    pub fn skip_nip05(&mut self) -> Result<AppState> {
        let mut account = self.account()?;
        account.nip05.skipped = true;
        account.nip05.evidence = None;
        account.nip05.revision = account.nip05.revision.wrapping_add(1);
        self.put_account(&account)?;
        self.client_state()
    }
    pub fn check_nip05(&mut self, identifier: &str) -> Result<AppState> {
        let request = self.prepare_nip05_request(identifier)?;
        let outcome = crate::nip05::outcome(
            &request.public,
            &request.identifier,
            crate::nip05::fetch(&request.url),
        );
        self.finish_nip05_request(request, outcome)
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn check_nip05_shared(
        store: &std::sync::Mutex<Self>,
        identifier: &str,
        fetch: impl FnOnce(&url::Url) -> Result<crate::nip05::Response>,
    ) -> Result<AppState> {
        let lock = || {
            store
                .lock()
                .map_err(|_| fail("Client lock unavailable; restart the application"))
        };
        let request = lock()?.prepare_nip05_request(identifier)?;
        // DNS, HTTPS and body reads run without the Store mutex.
        let outcome =
            crate::nip05::outcome(&request.public, &request.identifier, fetch(&request.url));
        lock()?.finish_nip05_request(request, outcome)
    }
    fn prepare_nip05_request(&self, identifier: &str) -> Result<Nip05Request> {
        let public = self.public()?;
        let (identifier, mut url) = crate::nip05::identifier(identifier)?;
        url.query_pairs_mut().append_pair(
            "name",
            identifier.split_once('@').expect("validated identifier").0,
        );
        let mut account = self.account()?;
        account.nip05.revision = account.nip05.revision.wrapping_add(1);
        account.nip05.skipped = false;
        account.nip05.evidence = Some(crate::nip05::Evidence {
            public: public.clone(),
            identifier: identifier.clone(),
            ..Default::default()
        });
        self.put_account(&account)?;
        Ok(Nip05Request {
            public,
            identifier,
            url,
            claim: account.profile.and_then(|p| p.nip05),
            session: self.nip05_session,
            revision: account.nip05.revision,
            started_at: crate::now(),
        })
    }
    fn finish_nip05_request(
        &self,
        request: Nip05Request,
        outcome: (Nip05Status, String),
    ) -> Result<AppState> {
        if self.active.as_ref() != Some(&request.public) || self.nip05_session != request.session {
            return self.client_state();
        }
        let mut account = self.account()?;
        if account.nip05.revision != request.revision
            || account.profile.as_ref().and_then(|p| p.nip05.as_ref()) != request.claim.as_ref()
        {
            return self.client_state();
        }
        account.nip05.evidence = Some(crate::nip05::Evidence {
            public: request.public,
            identifier: request.identifier,
            checked_at: Some(request.started_at),
            status: outcome.0,
            message: Some(outcome.1),
        });
        self.put_account(&account)?;
        self.client_state()
    }
    fn require_nip05_match(&self, identifier: &str) -> Result<()> {
        let public = self.public()?;
        let account = self.account()?;
        if !account.nip05.evidence.as_ref().is_some_and(|e| {
            e.public == public
                && e.identifier == identifier
                && e.status == Nip05Status::Match
                && e.fresh(crate::now())
        }) {
            return Err(fail("Check this exact NIP-05 identifier against the active public key within 24 hours before publishing"));
        }
        Ok(())
    }
    pub fn publish_nip05(&mut self, identifier: &str) -> Result<AppState> {
        let (identifier, _) = crate::nip05::identifier(identifier)?;
        self.require_nip05_match(&identifier)?;
        let mut profile = self
            .account()?
            .profile
            .ok_or_else(|| fail("Save a public profile before publishing NIP-05"))?;
        profile.nip05 = Some(identifier);
        self.save_profile_inner(profile, false, None, true)
    }
    pub fn save_profile(&mut self, profile: Profile, accept_terms: bool) -> Result<AppState> {
        self.save_profile_with_picture(profile, accept_terms, None)
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn select_profile_picture_shared(
        shared: &std::sync::Mutex<Self>,
        picker: impl FnOnce() -> Result<Option<std::path::PathBuf>>,
    ) -> Result<Option<PictureAttachment>> {
        let (public, blossom) = {
            let store = shared
                .lock()
                .map_err(|_| fail("Client lock unavailable; restart the application"))?;
            store.unlocked()?;
            (store.public()?, store.settings.blossom_url.clone())
        };
        // Native dialogs must not hold the Store mutex, and their result is still account-scoped.
        let Some(path) = picker()? else {
            return Ok(None);
        };
        let store = shared
            .lock()
            .map_err(|_| fail("Client lock unavailable; restart the application"))?;
        store.unlocked()?;
        if store.public()? != public || store.settings.blossom_url != blossom {
            return Err(fail("Identity or Blossom server changed while selecting; choose the profile image again"));
        }
        let (job, preview) = store
            .cache
            .prepare_picture(&path, &blossom, &store.protected()?)?;
        let id = uuid::Uuid::new_v4().to_string();
        store.db.execute(
            "INSERT INTO profile_pictures VALUES(?1,?2,?3,?4) ON CONFLICT(pubkey) DO UPDATE SET id=excluded.id,blossom=excluded.blossom,value=excluded.value",
            params![public, id, blossom, serde_json::to_string(&job)?],
        )?;
        Ok(Some(PictureAttachment {
            id,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .take(255)
                .collect(),
            preview,
        }))
    }
    pub fn save_profile_with_picture(
        &mut self,
        profile: Profile,
        accept_terms: bool,
        attachment: Option<String>,
    ) -> Result<AppState> {
        self.save_profile_inner(profile, accept_terms, attachment, false)
    }
    fn save_profile_inner(
        &mut self,
        mut profile: Profile,
        accept_terms: bool,
        attachment: Option<String>,
        nip05_only: bool,
    ) -> Result<AppState> {
        self.unlocked()?;
        let images = if let Some(id) = attachment.as_ref() {
            let value: Option<String> = self
                .db
                .query_row(
                    "SELECT value FROM profile_pictures WHERE pubkey=?1 AND id=?2 AND blossom=?3",
                    params![self.public()?, id, self.settings.blossom_url],
                    |r| r.get(0),
                )
                .optional()?;
            let job: ImageJob = serde_json::from_str(&value.ok_or_else(|| fail(
                "Profile image selection expired or belongs to another identity or Blossom server; choose it again"
            ))?)?;
            self.cache.read(&job).map_err(|_| {
                fail("Selected profile image is missing or corrupted; choose it again")
            })?;
            profile.picture = Some(job.url.clone());
            vec![job]
        } else {
            vec![]
        };
        let mut account = self.account()?;
        if account.generated && !account.exported {
            return Err(fail(
                "Export the new private key to a text file before finishing the profile",
            ));
        }
        if !nip05_only {
            if profile.name.trim().is_empty() || profile.business_name.trim().is_empty() {
                return Err(fail("Public contact name and business name are required"));
            }
            if accept_terms && profile.website.trim().is_empty() {
                return Err(fail("A brokerage website is required to finish setup"));
            }
            if !profile.website.is_empty() {
                crate::net::https_url(&profile.website)?;
            }
            if let Some(picture) = profile.picture.as_ref().filter(|s| !s.is_empty()) {
                crate::net::https_url(picture)?;
            }
        }
        if accept_terms {
            account.terms = Some(Consent {
                version: TERMS_VERSION.into(),
                timestamp: crate::now(),
                pubkey: self.public()?,
                license: LICENSE_URL.into(),
            });
            self.put_account(&account)?;
        }
        self.terms()?;
        if self.has_pending("@profile")? {
            return Err(fail(
                "An approved profile event is already pending; retry that exact delivery first",
            ));
        }
        let public = self.public()?;
        let target = self.settings.profile_relay_url.clone();
        let remote = nostr::latest(self.relay.as_mut(), &target, &public, 0, None)?;
        if nip05_only && remote.is_none() {
            return Err(fail(
                "Existing public profile could not be found; reload it before publishing NIP-05",
            ));
        }
        let mut metadata = match remote.as_ref() {
            Some(e) => serde_json::from_str::<Value>(&e.content).map_err(|_| {
                fail("Existing profile metadata is malformed; refusing to clear unknown fields")
            })?,
            None => json!({}),
        };
        let object = metadata.as_object_mut().ok_or_else(|| {
            fail("Existing profile is not a metadata object; review it before replacing")
        })?;
        // Only the separate identifier approval may change this claim. Contact edits
        // must not restore a cached identifier changed by another client.
        if nip05_only {
            let identifier = profile
                .nip05
                .as_deref()
                .ok_or_else(|| fail("Choose a NIP-05 identifier first"))?;
            self.require_nip05_match(identifier)?;
            object.insert("nip05".into(), json!(identifier));
        }
        profile.nip05 = object
            .get("nip05")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if nip05_only {
            // Only the identifier was approved. Cache a projection of the fresh remote
            // contacts without normalizing, restoring or removing their raw metadata.
            let string = |key| {
                object
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned()
            };
            profile.name = string("name");
            profile.business_name = object
                .get("display_name")
                .and_then(Value::as_str)
                .or_else(|| object.get("business_name").and_then(Value::as_str))
                .unwrap_or("")
                .to_owned();
            profile.website = string("website");
            profile.phone = string("phone");
            profile.picture = object
                .get("picture")
                .and_then(Value::as_str)
                .map(str::to_owned);
        } else {
            for (key, value) in [
                ("name", Some(profile.name.clone())),
                ("display_name", Some(profile.business_name.clone())),
                ("website", Some(profile.website.clone())),
                ("phone", Some(profile.phone.clone())),
                ("picture", profile.picture.clone()),
            ] {
                if let Some(value) = value.filter(|s| !s.is_empty()) {
                    object.insert(key.into(), json!(value));
                } else {
                    object.remove(key);
                }
            }
        }
        if images.is_empty()
            && remote.as_ref().is_some_and(|e| {
                serde_json::from_str::<Value>(&e.content).ok().as_ref() == Some(&metadata)
            })
        {
            account.profile = Some(profile);
            account.onboarded = true;
            self.put_account(&account)?;
            return self.client_state();
        }
        let event = EventBuilder::new(Kind::Metadata, metadata.to_string())
            .custom_created_at(Timestamp::from(
                crate::now().max(
                    remote
                        .as_ref()
                        .map(|e| e.created_at.as_secs() + 1)
                        .unwrap_or(0),
                ),
            ))
            .sign_with_keys(self.unlocked()?)
            .map_err(|_| fail("Cannot sign profile"))?;
        let pending = Pending {
            title: "Broker profile".into(),
            target,
            blossom: self.settings.blossom_url.clone(),
            listing: None,
            profile: Some(profile),
            source: None,
            images,
            done: HashSet::new(),
            attempted: false,
            accepted: false,
            baseline_id: remote.map(|e| e.id.to_hex()),
            revision: event.id.to_hex(),
            status: "failed".into(),
            error: Some("Approved profile is queued, not yet confirmed".into()),
        };
        let transaction = self.db.unchecked_transaction()?;
        self.queue(&event, "@profile", &pending)?;
        if let Some(id) = attachment {
            self.db.execute(
                "DELETE FROM profile_pictures WHERE pubkey=?1 AND id=?2",
                params![self.public()?, id],
            )?;
        }
        transaction.commit()?;
        self.deliver(&event.id.to_hex())?;
        self.client_state()
    }
    pub fn load_listings(&mut self) -> Result<AppState> {
        let public = self.public()?;
        let events = nostr::inventory(self.relay.as_mut(), &self.settings.relay_url, &public)?;
        for event in events {
            self.save_event(&event)?;
        }
        self.refresh_profile()?;
        self.client_state()
    }
    fn refresh_profile(&mut self) -> Result<()> {
        let public = self.public()?;
        // Fetching a profile is read-only and never authorizes a subsequent automatic write.
        if let Some(event) = nostr::latest(
            self.relay.as_mut(),
            &self.settings.profile_relay_url,
            &public,
            0,
            None,
        )? {
            if let Ok(value) = serde_json::from_str::<Value>(&event.content) {
                let string = |key| {
                    value
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned()
                };
                let mut account = self.account()?;
                account.profile = Some(Profile {
                    name: string("name"),
                    business_name: value["display_name"]
                        .as_str()
                        .or_else(|| value["business_name"].as_str())
                        .unwrap_or("")
                        .into(),
                    website: string("website"),
                    phone: string("phone"),
                    picture: value["picture"].as_str().map(str::to_owned),
                    nip05: value["nip05"].as_str().map(str::to_owned),
                });
                self.put_account(&account)?;
            }
        }
        Ok(())
    }
    fn build_draft(
        &self,
        mut listing: Listing,
        baseline: Option<Event>,
        source: Option<Listing>,
        translations: Vec<Vec<String>>,
        manual: bool,
    ) -> Result<Draft> {
        // Only trusted extraction snapshots can seed this flag; the editable DTO cannot.
        if source
            .as_ref()
            .and_then(|source| source.source_url.as_deref())
            .is_some_and(crate::scrape::is_demo_url)
        {
            self.mark_demo(&listing.id)?;
            self.mark_demo(&source.as_ref().unwrap().id)?;
        }
        let demo = self.is_demo(&listing.id)?;
        let snapshot = if demo {
            self.demo_snapshot(&listing.id)?
        } else {
            None
        };
        let old = baseline.as_ref().map(nostr::parse).transpose()?;
        if source.is_some()
            && !old
                .as_ref()
                .is_some_and(|listing| listing.facts.contains_key("has_building"))
        {
            let mut evidence = source.as_ref().unwrap().clone();
            evidence.infer_building_presence(false, "");
            if listing.facts.get("has_building").and_then(Fact::scalar) == Some("true")
                && listing
                    .warnings
                    .iter()
                    .any(|warning| warning == BUILDING_AREA_INFERENCE)
            {
                listing.facts.remove("has_building");
                listing
                    .warnings
                    .retain(|warning| warning != BUILDING_AREA_INFERENCE);
            }
            if evidence
                .warnings
                .iter()
                .any(|warning| warning == BUILDING_AREA_INFERENCE)
                && evidence.facts.get("has_building").and_then(Fact::scalar) == Some("true")
            {
                listing.infer_building_presence(true, "");
            }
        }
        let mut fields = nostr::fields(
            snapshot
                .as_ref()
                .map(|saved| &saved.change.draft)
                .or(old.as_ref()),
            &listing,
        );
        if !translations.is_empty() {
            let before: Vec<_> = snapshot
                .as_ref()
                .map(|saved| saved.translations.clone())
                .unwrap_or_else(|| {
                    baseline
                        .as_ref()
                        .map(nostr::tags)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|t| t.first().is_some_and(|s| s == "vastgoed-i18n"))
                        .collect()
                });
            let mut after = before.clone();
            nostr::patch_translations(&mut after, &translations);
            if before != after {
                fields.push(FieldChange {
                    field: "translations".into(),
                    before: json!(before).to_string(),
                    after: json!(after).to_string(),
                });
            }
        }
        let profile = baseline.as_ref().is_none_or(|event| {
            nostr::tags(event).iter().any(|tag| {
                tag.first().is_some_and(|s| s == "vastgoed-schema")
                    && tag.get(1).is_some_and(|s| s == SCHEMA)
            })
        });
        let mut issues = nostr::issues(&listing, old.as_ref(), profile);
        if self.baseline(&listing.id)?.as_ref().map(|event| event.id)
            != baseline.as_ref().map(|event| event.id)
        {
            issues.push("Remote revision changed; this draft keeps its previous signed baseline. Discard the draft, reload/reimport the listing, and reapply your edits before approving".into());
        }
        for translation in &translations {
            if translation.len() != 5
                || !nostr::language(&translation[1])
                || translation[2].trim().is_empty()
                || translation[4].trim().is_empty()
            {
                issues.push("Alternate language needs a valid language, title and complete Markdown description".into());
            }
        }
        issues.extend(
            listing
                .warnings
                .iter()
                .filter(|warning| nostr::warning_blocks_publication(&listing, warning))
                .cloned(),
        );
        let mut revision_input = format!(
            "{}:{}:{}:{}:{}",
            self.public()?,
            self.settings.relay_url,
            self.settings.blossom_url,
            nostr::revision(baseline.as_ref(), &listing),
            json!(translations)
        );
        if demo {
            revision_input.push_str(":demo");
        }
        let revision = crate::media::hash(revision_input.as_bytes());
        let demo_aliases = if demo {
            self.draft(&listing.id)?
                .or_else(|| snapshot.clone())
                .map(|saved| saved.demo_aliases)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let change = Change {
            id: listing.id.clone(),
            listing_id: listing.id.clone(),
            title: listing.title.clone(),
            kind: if baseline.is_some() || snapshot.is_some() {
                "update"
            } else {
                "new"
            }
            .into(),
            fields,
            revision,
            can_publish: issues.is_empty(),
            demo,
            publication_blocker: None,
            issues,
            draft: listing,
        };
        Ok(Draft {
            change,
            baseline,
            source,
            translations,
            manual,
            demo_aliases,
        })
    }
    pub fn edit_listing(&mut self, mut listing: Listing) -> Result<AppState> {
        self.unlocked()?;
        self.scan_generation = self.scan_generation.wrapping_add(1);
        let saved = self.draft(&listing.id)?;
        let baseline = match &saved {
            Some(d) => d.baseline.clone(),
            None => self.baseline(&listing.id)?,
        };
        let existing = saved.or(self.demo_snapshot(&listing.id)?);
        if listing.event_id != baseline.as_ref().map(|e| e.id.to_hex()) {
            return Err(fail(
                "The raw signed baseline changed; reload and review before editing",
            ));
        }
        if baseline
            .as_ref()
            .is_some_and(|e| e.pubkey.to_hex() != self.public().unwrap_or_default())
        {
            return Err(fail("Only own listings may be edited"));
        }
        let previous = existing
            .as_ref()
            .map(|d| d.change.draft.clone())
            .or(baseline.as_ref().map(nostr::parse).transpose()?);
        if let Some(previous) = &previous {
            if previous.facts.get("reference") != listing.facts.get("reference") {
                listing.reference = listing
                    .facts
                    .get("reference")
                    .and_then(Fact::scalar)
                    .map(str::to_owned);
            } else if previous.reference != listing.reference {
                if let Some(reference) = &listing.reference {
                    listing
                        .facts
                        .insert("reference".into(), Fact::One(reference.clone()));
                } else {
                    listing.facts.remove("reference");
                }
            }
            nostr::revalidate_warnings(previous, &mut listing);
            if previous.facts.get("has_building") != listing.facts.get("has_building") {
                listing
                    .warnings
                    .retain(|warning| warning != BUILDING_AREA_INFERENCE);
            }
            if let Some(source) = existing.as_ref().and_then(|draft| draft.source.as_ref()) {
                // Post-edit values distinguish an explicit recurrence removal from
                // a missing-source recurrence that ingestion must preserve.
                let edited = listing.clone();
                refresh_ai_provenance(&mut listing, &edited, &[source], source, false);
            }
        }
        let needs_matching = listing.warnings.iter().any(|warning| {
            warning.starts_with("Own relay inventory unavailable")
                || warning.starts_with("Conflicting own listings with this reference")
                || warning == "Conflicting source values: reference"
                || warning.starts_with("Conflicting scalar fact reference;")
        });
        if needs_matching {
            let public = self.public()?;
            if let Ok(events) =
                nostr::inventory(self.relay.as_mut(), &self.settings.relay_url, &public)
            {
                let matches: Vec<_> = events
                    .iter()
                    .filter_map(|event| nostr::parse(event).ok())
                    .filter(|remote| {
                        listing.reference.as_deref().is_some_and(|reference| {
                            remote.reference.as_deref() == Some(reference)
                                || remote
                                    .facts
                                    .get("reference")
                                    .is_some_and(|fact| fact.values().contains(&reference))
                        })
                    })
                    .collect();
                let unambiguous =
                    matches.iter().all(|remote| remote.id == listing.id) && matches.len() <= 1;
                if unambiguous {
                    listing.warnings.retain(|warning| {
                        !warning.starts_with("Own relay inventory unavailable")
                            && !(warning
                                .starts_with("Conflicting own listings with this reference")
                                && previous
                                    .as_ref()
                                    .is_some_and(|old| old.reference != listing.reference))
                            && !((warning == "Conflicting source values: reference"
                                || warning.starts_with("Conflicting scalar fact reference;"))
                                && previous.as_ref().is_some_and(|old| {
                                    old.facts.get("reference") != listing.facts.get("reference")
                                }))
                    });
                }
                for event in events {
                    self.save_event(&event)?;
                }
            }
        }
        let draft = self.build_draft(
            listing,
            baseline,
            existing.as_ref().and_then(|d| d.source.clone()),
            existing.map(|d| d.translations).unwrap_or_default(),
            true,
        )?;
        if (draft.baseline.is_some() || self.demo_snapshot(&draft.change.listing_id)?.is_some())
            && draft.change.fields.is_empty()
            && draft.change.issues.is_empty()
        {
            self.db.execute(
                "DELETE FROM drafts WHERE pubkey=?1 AND id=?2",
                params![self.public()?, draft.change.id],
            )?;
        } else {
            self.save_draft(&draft)?;
        }
        self.client_state()
    }
    pub fn discard_changes(&mut self, ids: Vec<String>) -> Result<AppState> {
        self.scan_generation = self.scan_generation.wrapping_add(1);
        for id in ids {
            if let Some(draft) = self.draft(&id)? {
                self.build_draft(
                    draft.change.draft,
                    draft.baseline,
                    draft.source,
                    draft.translations,
                    draft.manual,
                )?;
            }
            self.db.execute(
                "DELETE FROM drafts WHERE pubkey=?1 AND id=?2",
                params![self.public()?, id],
            )?;
        }
        self.client_state()
    }
    pub fn load_previews(&mut self, ids: Vec<String>) -> Result<AppState> {
        self.load_previews_using(ids, crate::net::Network::for_url)
    }
    fn load_previews_using<F: crate::net::Fetch>(
        &self,
        ids: Vec<String>,
        network: impl FnMut(&url::Url) -> Result<F>,
    ) -> Result<AppState> {
        let request = self.prepare_preview_request(ids)?.download(network);
        self.finish_preview_request(request)
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn load_previews_shared<F: crate::net::Fetch>(
        store: &std::sync::Mutex<Self>,
        ids: Vec<String>,
        network: impl FnMut(&url::Url) -> Result<F>,
    ) -> Result<AppState> {
        let lock = || {
            store
                .lock()
                .map_err(|_| fail("Client lock unavailable; restart the application"))
        };
        let request = lock()?.prepare_preview_request(ids)?;
        let request = request.download(network);
        lock()?.finish_preview_request(request)
    }
    fn prepare_preview_request(&self, ids: Vec<String>) -> Result<PreviewRequest> {
        let public = self.public()?;
        if ids.len() > 24 {
            return Err(fail("Request at most 24 listing previews at a time"));
        }
        if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return Err(fail("Duplicate preview listing ID"));
        }
        let state = self.client_state()?;
        // Validate the entire batch before fetching; URLs never come from the caller.
        let listings = ids
            .iter()
            .map(|id| {
                state
                    .listings
                    .iter()
                    .find(|listing| &listing.id == id)
                    .ok_or_else(|| fail("Unknown preview listing for this identity"))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut covers = Vec::new();
        for listing in listings {
            if state.previews.contains_key(&listing.id) {
                continue;
            }
            if let Some(source) = listing.images.first() {
                covers.push(PreviewCover {
                    id: listing.id.clone(),
                    source: source.clone(),
                    rendition: self.preview_source(source)?,
                    source_revision: self.preview_context(listing)?,
                    outcome: None,
                });
            }
        }
        Ok(PreviewRequest {
            public,
            session: self.nip05_session,
            covers,
        })
    }
    fn preview_source(&self, source: &str) -> Result<String> {
        let rendition = self
            .db
            .query_row(
                "SELECT rendition FROM preview_sources WHERE pubkey=?1 AND source=?2",
                params![self.public()?, source],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(rendition
            .filter(|rendition| {
                crate::net::https_url(source).is_ok() && crate::net::https_url(rendition).is_ok()
            })
            .unwrap_or_else(|| source.into()))
    }
    fn preview_context(&self, listing: &Listing) -> Result<String> {
        let source = self
            .draft(&listing.id)?
            .and_then(|draft| draft.source)
            .map(|source| (source.id, source.source_url));
        Ok(crate::media::hash(&serde_json::to_vec(&(
            listing.source_url.as_ref(),
            source,
        ))?))
    }
    fn finish_preview_request(&self, request: PreviewRequest) -> Result<AppState> {
        let state = self.client_state()?;
        if self.active.as_ref() != Some(&request.public) || self.nip05_session != request.session {
            return Ok(state);
        }
        // Foreground operations may have approved new jobs while downloads were unlocked.
        let protected = self.protected()?;
        for cover in request.covers {
            let current = state.listings.iter().find(|listing| {
                listing.id == cover.id && listing.images.first() == Some(&cover.source)
            });
            let Some(current) = current else {
                continue;
            };
            if self.preview_context(current)? != cover.source_revision
                || self.preview_source(&cover.source)? != cover.rendition
            {
                continue;
            }
            // A newer successful request already satisfied this same cover. A late
            // network failure must not replace that success with a stale error.
            if state.previews.contains_key(&cover.id) {
                continue;
            }
            let Some(outcome) = cover.outcome else {
                continue;
            };
            let outcome = outcome.and_then(|preview| self.cache.store_preview_for(&cover.source, &cover.rendition, &preview, &protected)
                .map_err(|_| "The cover was downloaded but could not be cached. Free disk space or resolve pending image deliveries, then retry.".to_owned()));
            match outcome {
                Ok(()) => {
                    self.db.execute(
                        "DELETE FROM preview_errors WHERE pubkey=?1 AND listing_id=?2",
                        params![request.public, cover.id],
                    )?;
                }
                Err(message) => {
                    self.db.execute("INSERT INTO preview_errors VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(pubkey,listing_id) DO UPDATE SET source=excluded.source,rendition=excluded.rendition,source_revision=excluded.source_revision,message=excluded.message", params![request.public, cover.id, cover.source, cover.rendition, cover.source_revision, message])?;
                }
            }
        }
        self.client_state()
    }
    pub fn scan_website(&mut self, url: &str) -> Result<AppState> {
        self.scan_website_with_progress(url, |_| {})
    }
    /// Runs synchronously with a plain callback. The desktop emitter binds `scan_id`
    /// to the caller's validated UUID; headless snapshots leave it empty.
    pub fn scan_website_with_progress(
        &mut self,
        url: &str,
        mut callback: impl FnMut(ScanProgress),
    ) -> Result<AppState> {
        self.scan_website_using(url, &mut callback, crate::net::Network::for_url)
    }
    /// Extraction and optional local interpretation run before ingestion, without the
    /// Store mutex. Every callback is also outside that mutex, including terminal ones.
    pub(crate) fn scan_website_shared(
        store: &std::sync::Mutex<Self>,
        url: &str,
        mut callback: impl FnMut(ScanProgress),
        assist: impl FnMut(
            &mut crate::scrape::Scan,
            &mut ScanProgress,
            &mut dyn FnMut(ScanProgress),
        ) -> Result<()>,
    ) -> Result<AppState> {
        Self::scan_website_shared_using(
            store,
            url,
            &mut callback,
            assist,
            crate::net::Network::for_url,
            crate::net::Network::for_url,
        )
    }
    fn scan_revision(&self) -> Result<String> {
        let mut values = Vec::new();
        for (table, column) in [
            ("drafts", "value"),
            (
                "mappings",
                "source_id || ':' || listing_id || ':' || snapshot",
            ),
            ("events", "raw"),
            ("scans", "report || inventory"),
            ("outbox", "raw || value"),
            ("demo_listings", "id || ':' || COALESCE(value,'')"),
        ] {
            let mut statement = self.db.prepare(&format!(
                "SELECT {column} FROM {table} WHERE pubkey=?1 ORDER BY rowid"
            ))?;
            values.push(
                statement
                    .query_map([self.public()?], |row| row.get::<_, String>(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()?,
            );
        }
        Ok(crate::media::hash(&serde_json::to_vec(&values)?))
    }
    fn begin_scan(&mut self) -> Result<ScanSnapshot> {
        let public = self.public()?;
        self.scan_generation = self.scan_generation.wrapping_add(1);
        Ok(ScanSnapshot {
            public,
            session: self.nip05_session,
            settings: self.settings.clone(),
            generation: self.scan_generation,
            revision: self.scan_revision()?,
        })
    }
    fn check_scan(&self, snapshot: &ScanSnapshot) -> Result<()> {
        if self.active.as_ref() != Some(&snapshot.public)
            || self.nip05_session != snapshot.session
            || self.settings != snapshot.settings
            || self.scan_generation != snapshot.generation
            || self.scan_revision()? != snapshot.revision
        {
            return Err(fail("Identity, settings, listing drafts or a newer scan changed while scanning; scan again to review current changes"));
        }
        Ok(())
    }
    fn scan_website_shared_using<F: crate::net::Fetch, P: crate::net::Fetch>(
        shared: &std::sync::Mutex<Self>,
        url: &str,
        callback: &mut dyn FnMut(ScanProgress),
        mut assist: impl FnMut(
            &mut crate::scrape::Scan,
            &mut ScanProgress,
            &mut dyn FnMut(ScanProgress),
        ) -> Result<()>,
        network: impl FnOnce(&url::Url) -> Result<F>,
        mut previews: impl FnMut(&url::Url) -> Result<P>,
    ) -> Result<AppState> {
        let lock = || {
            shared
                .lock()
                .map_err(|_| fail("Client lock unavailable; restart the application"))
        };
        let mut progress = ScanProgress::default();
        progress.emit(ScanPhase::Robots, None, "Starting website scan", callback);
        let result = (|| {
            let snapshot = lock()?.begin_scan()?;
            let url = crate::net::https_url(url)?;
            let mut network = network(&url)?;
            let mut scan = crate::scrape::scan_with_progress(
                &mut network,
                &url,
                &snapshot.settings.language,
                &mut progress,
                callback,
            )?;
            progress.emit(
                ScanPhase::Interpreting,
                None,
                "Reviewing extracted source evidence",
                callback,
            );
            if assist(&mut scan, &mut progress, callback).is_err() {
                const WARNING: &str = "Unresolved local interpretation: local AI could not finish; review the extracted source before publishing";
                progress.record_error(
                    "Local interpretation could not finish; extracted listings need review",
                );
                scan.report.errors.push(ScanError {
                    url: String::new(),
                    message: WARNING.into(),
                });
                for listing in &mut scan.listings {
                    listing.warnings.push(WARNING.into());
                }
            }
            progress.emit(
                ScanPhase::Matching,
                None,
                "Reading own relay inventory for matching",
                callback,
            );
            let (request, covers, relay_failed) = {
                let mut store = lock()?;
                store.check_scan(&snapshot)?;
                // Relay reads precede the short SQLite transaction. No callbacks here.
                let relay_url = store.settings.relay_url.clone();
                let events = nostr::inventory(store.relay.as_mut(), &relay_url, &snapshot.public);
                let relay_failed = events.is_err();
                if relay_failed {
                    for listing in &mut scan.listings {
                        listing
                            .warnings
                            .push("Own relay inventory unavailable; matching needs review".into());
                    }
                }
                let transaction = store.db.unchecked_transaction()?;
                if let Ok(events) = events {
                    for event in events {
                        store.save_event(&event)?;
                    }
                }
                store.ingest_scan(scan)?;
                transaction.commit()?;
                let covers: Vec<_> = store
                    .client_state()?
                    .listings
                    .into_iter()
                    .take(24)
                    .filter(|listing| !listing.images.is_empty())
                    .map(|listing| (listing.id, listing.images[0].clone()))
                    .collect();
                let request = store
                    .prepare_preview_request(covers.iter().map(|(id, _)| id.clone()).collect())?;
                (request, covers, relay_failed)
            };
            if relay_failed {
                progress
                    .record_error("Own relay inventory could not be read; matching needs review");
            }
            progress.emit(
                ScanPhase::Matching,
                None,
                "Listing comparison finished",
                callback,
            );
            progress.thumbnails_total = covers.len();
            progress.emit(
                ScanPhase::Thumbnails,
                None,
                "Processing cover thumbnails",
                callback,
            );
            let mut request = request;
            let mut download_errors = HashSet::new();
            let attempted: Vec<_> = request
                .covers
                .iter()
                .map(|cover| cover.id.clone())
                .collect();
            for (id, source) in covers {
                progress.emit(
                    ScanPhase::Thumbnails,
                    Some(&source),
                    "Processing cover thumbnail",
                    callback,
                );
                if let Some(cover) = request.covers.iter_mut().find(|cover| cover.id == id) {
                    let outcome = crate::media::fetch_preview(&cover.rendition, &mut previews)
                        .map_err(|error| crate::media::preview_error(&error));
                    if outcome.is_err() {
                        download_errors.insert(id.clone());
                        progress.record_error("A cover thumbnail could not be processed");
                    }
                    cover.outcome = Some(outcome);
                }
                progress.thumbnails_processed += 1;
                progress.emit(
                    ScanPhase::Thumbnails,
                    Some(&source),
                    "Cover thumbnail attempt processed",
                    callback,
                );
            }
            let state = lock()?.finish_preview_request(request)?;
            for id in attempted {
                if state.preview_errors.contains_key(&id) && !download_errors.contains(&id) {
                    progress.record_error("A cover thumbnail could not be cached");
                }
            }
            progress.complete = state.scan.as_ref().map(|report| report.complete);
            progress.emit(ScanPhase::Complete, None, "Website scan finished", callback);
            Ok(state)
        })();
        if result.is_err() {
            progress.failed(callback);
        }
        result
    }
    fn scan_website_using<F: crate::net::Fetch>(
        &mut self,
        url: &str,
        callback: &mut dyn FnMut(ScanProgress),
        network: impl FnOnce(&url::Url) -> Result<F>,
    ) -> Result<AppState> {
        let mut progress = ScanProgress::default();
        progress.emit(ScanPhase::Robots, None, "Starting website scan", callback);
        let result = (|| {
            let public = self.begin_scan()?.public;
            let url = crate::net::https_url(url)?;
            let mut network = network(&url)?;
            let mut scan = crate::scrape::scan_with_progress(
                &mut network,
                &url,
                &self.settings.language,
                &mut progress,
                callback,
            )?;
            progress.emit(
                ScanPhase::Matching,
                None,
                "Reading own relay inventory for matching",
                callback,
            );
            match nostr::inventory(self.relay.as_mut(), &self.settings.relay_url, &public) {
                Ok(events) => {
                    for event in events {
                        self.save_event(&event)?;
                    }
                }
                Err(e) => {
                    progress.record_error(
                        "Own relay inventory could not be read; matching needs review",
                    );
                    progress.emit(
                        ScanPhase::Matching,
                        None,
                        "Relay read failed; continuing with matching warnings",
                        callback,
                    );
                    for listing in &mut scan.listings {
                        listing.warnings.push(format!(
                            "Own relay inventory unavailable; matching needs review: {e}"
                        ));
                    }
                }
            }
            progress.emit(
                ScanPhase::Matching,
                None,
                "Comparing and saving listing changes",
                callback,
            );
            // A hard postprocessing failure must not replace the last stored inventory.
            let transaction = self.db.unchecked_transaction()?;
            self.ingest_scan(scan)?;
            transaction.commit()?;
            progress.emit(
                ScanPhase::Matching,
                None,
                "Listing comparison finished",
                callback,
            );
            // Warm the first 24 covers; visible/review cards can request later batches.
            let covers: Vec<_> = self
                .client_state()?
                .listings
                .into_iter()
                .take(24)
                .filter(|listing| !listing.images.is_empty())
                .map(|listing| (listing.id, listing.images[0].clone()))
                .collect();
            progress.thumbnails_total = covers.len();
            progress.emit(
                ScanPhase::Thumbnails,
                None,
                "Processing cover thumbnails",
                callback,
            );
            for (id, image) in covers {
                progress.emit(
                    ScanPhase::Thumbnails,
                    Some(&image),
                    "Processing cover thumbnail",
                    callback,
                );
                let state =
                    self.load_previews_using(vec![id.clone()], crate::net::Network::for_url)?;
                if state.preview_errors.contains_key(&id) {
                    progress.record_error("A cover thumbnail could not be processed");
                }
                progress.thumbnails_processed += 1;
                progress.emit(
                    ScanPhase::Thumbnails,
                    Some(&image),
                    "Cover thumbnail attempt processed",
                    callback,
                );
            }
            let state = self.client_state()?;
            progress.emit(ScanPhase::Complete, None, "Website scan finished", callback);
            Ok(state)
        })();
        if result.is_err() {
            progress.failed(callback);
        }
        result
    }
    fn ingest_scan(&self, scan: crate::scrape::Scan) -> Result<()> {
        let events = self.events()?;
        let drafts = self.rows::<Draft>("drafts")?;
        let completed = self.demo_snapshots()?;
        for draft in &drafts {
            if let Some(source) = draft.source.as_ref().filter(|source| {
                source
                    .source_url
                    .as_deref()
                    .is_some_and(crate::scrape::is_demo_url)
            }) {
                self.mark_demo(&source.id)?;
                self.mark_demo(&draft.change.listing_id)?;
            }
        }
        let mut stmt = self
            .db
            .prepare("SELECT source_id,listing_id,snapshot FROM mappings WHERE pubkey=?1")?;
        let mappings = stmt
            .query_map([self.public()?], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        // Resolve only exact IDs/aliases and exact references, before changing drafts.
        // Preflight the whole scan so two sources cannot silently claim one stable d.
        let mut plans = Vec::new();
        let mut assignments = BTreeMap::<String, usize>::new();
        for source in &scan.listings {
            let mut demo = scan.demo
                || source
                    .source_url
                    .as_deref()
                    .is_some_and(crate::scrape::is_demo_url);
            let mut ids = HashSet::from([source.id.as_str()]);
            ids.extend(
                scan.source_aliases
                    .get(&source.id)
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            );
            for id in &ids {
                demo |= self.is_demo(id)?;
            }
            let mut candidates = BTreeMap::<String, Option<Listing>>::new();
            for (source_id, listing_id, snapshot) in &mappings {
                if ids.contains(source_id.as_str()) {
                    let previous: Listing = serde_json::from_str(snapshot)?;
                    if previous
                        .source_url
                        .as_deref()
                        .is_some_and(crate::scrape::is_demo_url)
                    {
                        self.mark_demo(source_id)?;
                        self.mark_demo(listing_id)?;
                        demo = true;
                    }
                    candidates.insert(listing_id.clone(), Some(previous));
                }
            }
            for draft in drafts.iter().chain(&completed) {
                if ids.contains(draft.change.listing_id.as_str())
                    || draft
                        .source
                        .as_ref()
                        .is_some_and(|old| ids.contains(old.id.as_str()))
                    || draft
                        .demo_aliases
                        .iter()
                        .any(|alias| ids.contains(alias.as_str()))
                {
                    candidates
                        .entry(draft.change.listing_id.clone())
                        .or_insert_with(|| draft.source.clone());
                }
            }
            for event in &events {
                let live = nostr::parse(event)?;
                if ids.contains(live.id.as_str())
                    || (!demo
                        && source.reference.as_deref().is_some_and(|reference| {
                            live.reference.as_deref() == Some(reference)
                                || live
                                    .facts
                                    .get("reference")
                                    .is_some_and(|fact| fact.values().contains(&reference))
                        }))
                {
                    candidates.entry(live.id).or_insert(None);
                }
            }
            let target = if candidates.len() == 1 {
                candidates.keys().next().unwrap().clone()
            } else {
                source.id.clone()
            };
            demo |= self.is_demo(&target)?;
            if candidates.is_empty() {
                *assignments.entry(target.clone()).or_default() += 1;
            } else {
                for id in candidates.keys() {
                    *assignments.entry(id.clone()).or_default() += 1;
                }
            }
            plans.push((target, candidates, demo));
        }
        let mut inventory = Vec::new();
        for (mut source, (target, candidates, demo)) in scan.listings.into_iter().zip(plans) {
            source.infer_building_presence(false, "");
            if let Some(cover) = source
                .images
                .first()
                .filter(|cover| crate::net::https_url(cover).is_ok())
            {
                if let Some(rendition) = scan
                    .preview_sources
                    .get(cover)
                    .filter(|url| crate::net::https_url(url).is_ok())
                {
                    self.db.execute("INSERT INTO preview_sources VALUES(?1,?2,?3) ON CONFLICT(pubkey,source) DO UPDATE SET rendition=excluded.rendition", params![self.public()?, cover, rendition])?;
                } else {
                    self.db.execute(
                        "DELETE FROM preview_sources WHERE pubkey=?1 AND source=?2",
                        params![self.public()?, cover],
                    )?;
                }
            }
            let ambiguous = candidates.len() > 1
                || assignments.get(&target).is_some_and(|count| *count > 1)
                || candidates.keys().any(|id| assignments[id] > 1);
            if demo {
                self.mark_demo(&source.id)?;
                if !ambiguous {
                    self.mark_demo(&target)?;
                }
            }
            let mut listing = source.clone();
            let existing_id = if ambiguous { &source.id } else { &target };
            let saved = self.draft(existing_id)?;
            // Reusing draft contents is not a rebase onto a newly observed event.
            // build_draft holds the old revision until the user reconciles it.
            let baseline = match &saved {
                Some(draft) => draft.baseline.clone(),
                None if !ambiguous => self.baseline(&target)?,
                None => None,
            };
            let existing = saved.or(self.demo_snapshot(existing_id)?);
            let previous = candidates.get(&target).and_then(Option::as_ref);
            if !ambiguous {
                listing.id = target.clone();
                if let Some(draft) = &existing {
                    if draft.manual {
                        listing = draft.change.draft.clone();
                        if let Some(previous) = &draft.source {
                            let mut updates = source.clone();
                            updates
                                .warnings
                                .retain(|warning| warning == BUILDING_AREA_INFERENCE);
                            listing = merge_source(listing, previous, &updates, true);
                        }
                        // Keep user corrections, but refresh source safety holds.
                        let raw_warnings = baseline
                            .as_ref()
                            .map(nostr::parse)
                            .transpose()?
                            .map(|listing| listing.warnings)
                            .unwrap_or_default();
                        listing.warnings.retain(|warning| {
                            raw_warnings.contains(warning)
                                || !draft
                                    .source
                                    .as_ref()
                                    .is_some_and(|old| old.warnings.contains(warning))
                                || source.warnings.contains(warning)
                        });
                        for warning in &source.warnings {
                            if warning == BUILDING_AREA_INFERENCE {
                                continue;
                            }
                            if !listing.warnings.contains(warning)
                                && !draft
                                    .source
                                    .as_ref()
                                    .is_some_and(|old| old.warnings.contains(warning))
                            {
                                listing.warnings.push(warning.clone());
                            }
                        }
                    } else {
                        let mut live = draft.change.draft.clone();
                        let raw_warnings = baseline
                            .as_ref()
                            .map(nostr::parse)
                            .transpose()?
                            .map(|listing| listing.warnings)
                            .unwrap_or_default();
                        live.warnings.retain(|warning| {
                            raw_warnings.contains(warning)
                                || !draft
                                    .source
                                    .as_ref()
                                    .is_some_and(|old| old.warnings.contains(warning))
                        });
                        listing = merge_source(
                            live,
                            draft
                                .source
                                .as_ref()
                                .or(previous)
                                .unwrap_or(&Listing::default()),
                            &source,
                            false,
                        );
                    }
                } else if let Some(event) = &baseline {
                    listing = merge_source(
                        nostr::parse(event)?,
                        previous.unwrap_or(&Listing::default()),
                        &source,
                        false,
                    );
                }
                // Carry accepted URL-derived mappings forward without advancing their
                // accepted source snapshot until a newly approved event is accepted.
                if let Some(previous) = previous.filter(|_| {
                    !demo && {
                        mappings.iter().any(|(id, listing_id, _)| {
                            listing_id == &target
                                && (id == &source.id
                                    || scan
                                        .source_aliases
                                        .get(&source.id)
                                        .is_some_and(|aliases| aliases.contains(id)))
                        })
                    }
                }) {
                    self.db.execute("INSERT INTO mappings VALUES(?1,?2,?3,?4) ON CONFLICT(pubkey,source_id) DO NOTHING", params![self.public()?, source.id, target, serde_json::to_string(previous)?])?;
                }
            } else {
                if let Some(draft) = &existing {
                    listing = draft.change.draft.clone();
                }
                listing.warnings.push(
                    "Conflicting exact source identity matches; ambiguous one-to-one assignment requires manual review"
                        .into(),
                );
                for id in candidates.keys() {
                    if let Some(mut draft) = self.draft(id)? {
                        draft.change.draft.warnings.push("Conflicting source aliases; ambiguous one-to-one assignment requires manual review".into());
                        let held = self.build_draft(
                            draft.change.draft,
                            draft.baseline,
                            draft.source,
                            draft.translations,
                            draft.manual,
                        )?;
                        self.save_draft(&held)?;
                    }
                }
            }
            if let Some(event) = &baseline {
                listing.event_id = Some(event.id.to_hex());
                listing.updated_at = Some(event.created_at.as_secs());
            }
            if baseline.is_none()
                && existing.as_ref().is_some_and(|draft| {
                    draft
                        .change
                        .draft
                        .warnings
                        .iter()
                        .any(|warning| warning == BUILDING_AREA_INFERENCE)
                })
                && listing.facts.get("has_building").and_then(Fact::scalar) == Some("true")
                && source.facts.get("has_building").and_then(Fact::scalar) != Some("true")
            {
                listing.facts.remove("has_building");
                listing
                    .warnings
                    .retain(|warning| warning != BUILDING_AREA_INFERENCE);
            }
            let manual = existing.as_ref().is_some_and(|draft| draft.manual);
            if !ambiguous {
                let before = existing
                    .as_ref()
                    .map(|draft| draft.change.draft.clone())
                    .or(baseline.as_ref().map(nostr::parse).transpose()?)
                    .unwrap_or_default();
                let history: Vec<_> = existing
                    .as_ref()
                    .and_then(|draft| draft.source.as_ref())
                    .into_iter()
                    .chain(previous)
                    .collect();
                refresh_ai_provenance(
                    &mut listing,
                    &before,
                    &history,
                    &source,
                    !manual && baseline.is_none() && self.baseline(&target)?.is_none(),
                );
            }
            inventory.push(listing.clone());
            let mut translations = scan
                .translations
                .get(&source.id)
                .cloned()
                .unwrap_or_default();
            if let Some(existing) = &existing {
                let mut retained = existing.translations.clone();
                nostr::patch_translations(&mut retained, &translations);
                translations = retained;
            }
            let mut draft = self.build_draft(
                listing,
                baseline,
                Some(source.clone()),
                translations,
                manual,
            )?;
            if draft.change.demo && !ambiguous {
                for alias in std::iter::once(&source.id)
                    .chain(scan.source_aliases.get(&source.id).into_iter().flatten())
                {
                    if !draft.demo_aliases.contains(alias) {
                        draft.demo_aliases.push(alias.clone());
                    }
                    self.mark_demo(alias)?;
                }
            }
            if !draft.change.fields.is_empty() || !draft.change.issues.is_empty() {
                self.save_draft(&draft)?;
            } else {
                if draft.change.demo {
                    if let Some(mut snapshot) = self.demo_snapshot(&draft.change.listing_id)? {
                        snapshot.demo_aliases = draft.demo_aliases;
                        self.db.execute(
                            "UPDATE demo_listings SET value=?3 WHERE pubkey=?1 AND id=?2",
                            params![
                                self.public()?,
                                snapshot.change.listing_id,
                                serde_json::to_string(&snapshot)?
                            ],
                        )?;
                    }
                }
                self.db.execute(
                    "DELETE FROM drafts WHERE pubkey=?1 AND id=?2",
                    params![self.public()?, draft.change.id],
                )?;
            }
        }
        let json = serde_json::to_string(&inventory)?;
        self.db.execute("INSERT INTO scans VALUES(?1,?2,?3,?4) ON CONFLICT(pubkey) DO UPDATE SET report=excluded.report,inventory=excluded.inventory,complete_inventory=COALESCE(excluded.complete_inventory,scans.complete_inventory)", params![self.public()?, serde_json::to_string(&scan.report)?, json, if scan.report.complete { Some(&json) } else { None }])?;
        Ok(())
    }
    fn has_pending(&self, listing_id: &str) -> Result<bool> {
        let mut stmt = self
            .db
            .prepare("SELECT value FROM outbox WHERE pubkey=?1 AND listing_id=?2")?;
        let values = stmt
            .query_map(params![self.public()?, listing_id], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for value in values {
            if !["accepted", "rejected", "cancelled-images"]
                .contains(&serde_json::from_str::<Pending>(&value)?.status.as_str())
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn protected(&self) -> Result<HashSet<String>> {
        // All accounts' pending jobs are protected, including logged-out identities.
        let mut stmt = self.db.prepare("SELECT value FROM outbox")?;
        let values = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut protected = HashSet::new();
        for value in values {
            let job: Pending = serde_json::from_str(&value)?;
            if !["accepted", "cancelled-images"].contains(&job.status.as_str()) {
                protected.extend(job.images.into_iter().map(|i| i.digest));
            }
        }
        let mut stmt = self.db.prepare("SELECT value FROM profile_pictures")?;
        let values = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for value in values {
            protected.insert(serde_json::from_str::<ImageJob>(&value)?.digest);
        }
        Ok(protected)
    }
    fn queue(&self, event: &Event, listing_id: &str, pending: &Pending) -> Result<()> {
        self.db.execute(
            "INSERT INTO outbox VALUES(?1,?2,?3,?4,?5)",
            params![
                self.public()?,
                event.id.to_hex(),
                listing_id,
                event.as_json(),
                serde_json::to_string(pending)?
            ],
        )?;
        Ok(())
    }
    fn update_job(&self, id: &str, job: &Pending) -> Result<()> {
        self.db.execute(
            "UPDATE outbox SET value=?3 WHERE pubkey=?1 AND id=?2",
            params![self.public()?, id, serde_json::to_string(job)?],
        )?;
        Ok(())
    }
    pub fn publish_changes(&mut self, approvals: Vec<Approval>) -> Result<AppState> {
        self.publish_changes_using(approvals, &mut |_| {}).0
    }
    /// Like scanning, callbacks run synchronously at real work boundaries. Headless
    /// snapshots leave batch_id empty. Failures are returned in the terminal summary.
    pub fn publish_changes_with_progress(
        &mut self,
        approvals: Vec<Approval>,
        mut callback: impl FnMut(PublishProgress),
    ) -> PublishResponse {
        let (result, summary) = self.publish_changes_using(approvals, &mut callback);
        PublishResponse {
            state: result.ok().or_else(|| self.client_state().ok()),
            summary,
        }
    }
    fn publish_changes_using(
        &mut self,
        approvals: Vec<Approval>,
        callback: &mut dyn FnMut(PublishProgress),
    ) -> (Result<AppState>, PublishProgress) {
        let mut progress = PublishProgress::new(&approvals);
        progress.emit(PublishPhase::Preparing, "Validating approvals", callback);
        let mut active = None;
        let result = (|| {
            self.terms()?;
            let mut selected = Vec::new();
            let mut ids = HashSet::new();
            for (index, approval) in approvals.into_iter().enumerate() {
                active = Some(index);
                if !ids.insert(approval.id.clone()) {
                    progress.outcomes[index].status = PublishStatus::Held;
                    return Err(fail("Duplicate approval ID"));
                }
                let draft = self.draft(&approval.id)?.ok_or_else(|| {
                    progress.outcomes[index].status = PublishStatus::Held;
                    fail("The change no longer exists; review again")
                })?;
                let reviewed = self.build_draft(
                    draft.change.draft.clone(),
                    draft.baseline.clone(),
                    draft.source.clone(),
                    draft.translations.clone(),
                    draft.manual,
                )?;
                progress.outcomes[index].title = draft.change.title.clone();
                if draft.change.revision != approval.revision
                    || reviewed.change.revision != approval.revision
                    || !reviewed.change.can_publish
                    || !draft.change.can_publish
                    || reviewed.change.fields.is_empty()
                    || draft.change.fields.is_empty()
                {
                    progress.outcomes[index].status = PublishStatus::Held;
                    return Err(fail("The approved revision changed or still has unresolved issues; nothing was sent"));
                }
                if self.has_pending(&draft.change.listing_id)? {
                    progress.outcomes[index].status = PublishStatus::Held;
                    return Err(fail("An immutable approved delivery for this listing is pending; retry that event first"));
                }
                selected.push(reviewed);
            }
            active = None;
            // Validate the entire selection before preparing or sending any selected event.
            let public = self.public()?;
            for (index, draft) in selected.iter_mut().enumerate() {
                active = Some(index);
                // A later legacy source may have designated an earlier selected identity.
                if self.is_demo(&draft.change.listing_id)? != draft.change.demo {
                    progress.outcomes[index].status = PublishStatus::Held;
                    return Err(fail("Demo designation changed; review the refreshed revision before approving; nothing was sent"));
                }
                if draft.change.demo {
                    continue;
                }
                progress.current_title = Some(draft.change.title.clone());
                progress.emit(
                    PublishPhase::Preparing,
                    "Checking remote revision",
                    callback,
                );
                let remote = nostr::latest(
                    self.relay.as_mut(),
                    &self.settings.relay_url,
                    &public,
                    30402,
                    Some(&draft.change.listing_id),
                )?;
                if remote.as_ref().map(|e| e.id) != draft.baseline.as_ref().map(|e| e.id) {
                    draft.change.can_publish = false;
                    draft.change.issues.push("Remote revision changed or disappeared; reload and reconcile this draft before approving".into());
                    progress.outcomes[index].status = PublishStatus::Held;
                    progress.outcomes[index].error = draft.change.issues.last().cloned();
                    self.save_draft(draft)?;
                    return self.client_state();
                }
            }
            active = None;
            let mut staged = Vec::new();
            let mut protected = self.protected()?;
            for (index, mut draft) in selected.into_iter().enumerate() {
                active = Some(index);
                progress.current_title = Some(draft.change.title.clone());
                if draft.change.demo {
                    let transaction = self.db.unchecked_transaction()?;
                    self.db.execute(
                        "INSERT INTO demo_listings VALUES(?1,?2,?3) ON CONFLICT(pubkey,id) DO UPDATE SET value=excluded.value",
                        params![self.public()?, draft.change.listing_id, serde_json::to_string(&draft)?],
                    )?;
                    let deleted = self.db.execute(
                        "DELETE FROM drafts WHERE pubkey=?1 AND id=?2 AND json_extract(value,'$.change.revision')=?3",
                        params![self.public()?, draft.change.id, draft.change.revision],
                    )?;
                    if deleted != 1 {
                        return Err(fail("The demo draft changed; review again"));
                    }
                    transaction.commit()?;
                    progress.outcomes[index].status = PublishStatus::Demo;
                    progress.processed += 1;
                    progress.emit(
                        PublishPhase::Publishing,
                        "Demo completed locally; nothing was signed, sent or uploaded",
                        callback,
                    );
                    continue;
                }
                progress.emit(
                    PublishPhase::Preparing,
                    "Preparing listing and images",
                    callback,
                );
                let mut listing = draft.change.draft.clone();
                let existing_images = draft
                    .baseline
                    .as_ref()
                    .map(nostr::parse)
                    .transpose()?
                    .map(|l| l.images)
                    .unwrap_or_default();
                let mut images = Vec::new();
                for image in &mut listing.images {
                    if existing_images.contains(image) {
                        continue;
                    }
                    let job = match self.cache.prepare(
                        image,
                        &self.settings.blossom_url,
                        &protected,
                    ) {
                        Ok(job) => job,
                        Err(e) => {
                            draft.change.can_publish = false;
                            draft.change.issues.push(format!("Gallery image was not uploaded: {e}. Remove or replace unsupported images, then review again"));
                            progress.outcomes[index].status = PublishStatus::Held;
                            progress.outcomes[index].error = draft.change.issues.last().cloned();
                            self.save_draft(&draft)?;
                            return self.client_state();
                        }
                    };
                    protected.insert(job.digest.clone());
                    *image = job.url.clone();
                    images.push(job);
                }
                let event = if draft.translations.is_empty() {
                    nostr::sign(&listing, draft.baseline.as_ref(), self.unlocked()?)?
                } else {
                    nostr::sign_extra(
                        &listing,
                        draft.baseline.as_ref(),
                        self.unlocked()?,
                        &draft.translations,
                    )?
                };
                let pending = Pending {
                    title: listing.title.clone(),
                    target: self.settings.relay_url.clone(),
                    blossom: self.settings.blossom_url.clone(),
                    listing: Some(listing.clone()),
                    profile: None,
                    source: draft.source,
                    images,
                    done: HashSet::new(),
                    attempted: false,
                    accepted: false,
                    baseline_id: draft.baseline.map(|e| e.id.to_hex()),
                    revision: draft.change.revision,
                    status: "failed".into(),
                    error: Some("Approved event is queued; not yet confirmed".into()),
                };
                staged.push((index, event, listing.id, pending));
            }
            let mut queued = Vec::new();
            for (index, event, listing_id, pending) in staged {
                active = Some(index);
                self.queue(&event, &listing_id, &pending)?;
                progress.outcomes[index].id = event.id.to_hex();
                progress.outcomes[index].event_id = Some(event.id.to_hex());
                queued.push((index, event.id.to_hex()));
            }
            for (index, id) in queued {
                active = Some(index);
                progress.current_title = Some(progress.outcomes[index].title.clone());
                progress.emit(
                    PublishPhase::Publishing,
                    "Publishing listing and images",
                    callback,
                );
                let result = self.deliver_with_outcome(&id);
                progress.processed += 1;
                let job = result?;
                progress.outcomes[index].status = match job.status.as_str() {
                    "accepted" => PublishStatus::Accepted,
                    "pending-images" => PublishStatus::PendingImages,
                    "rejected" => PublishStatus::Rejected,
                    _ => PublishStatus::Failed,
                };
                progress.outcomes[index].error = job.error;
                progress.emit(
                    PublishPhase::Publishing,
                    "Delivery attempt finished",
                    callback,
                );
            }
            active = None;
            self.client_state()
        })();
        let mut message = "Publishing finished".to_owned();
        if let Err(error) = &result {
            message = error.to_string();
            if let Some(index) = active {
                let outcome = &mut progress.outcomes[index];
                if outcome.status == PublishStatus::NotAttempted {
                    outcome.status = PublishStatus::Failed;
                }
                outcome.error = Some(message.clone());
            }
        }
        let complete = result.is_ok()
            && progress
                .outcomes
                .iter()
                .all(|o| matches!(o.status, PublishStatus::Accepted | PublishStatus::Demo));
        if result.is_ok() && !complete {
            message =
                "Publishing finished with unresolved outcomes; review the batch summary".into();
        }
        progress.current_title = None;
        progress.emit(
            if complete {
                PublishPhase::Complete
            } else {
                PublishPhase::Failed
            },
            &message,
            callback,
        );
        (result, progress)
    }
    pub fn cancel_profile_upload(&mut self, id: String) -> Result<AppState> {
        let public = self.unlocked()?.public_key();
        let (raw, value, listing_id): (String, String, Option<String>) = self
            .db
            .query_row(
                "SELECT raw,value,listing_id FROM outbox WHERE pubkey=?1 AND id=?2",
                params![self.public()?, id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| fail("Unknown delivery for this identity"))?;
        let event = Event::from_json(&raw).map_err(|_| fail("Invalid immutable outbox event"))?;
        event
            .verify()
            .map_err(|_| fail("Stored signature verification failed"))?;
        let mut job: Pending = serde_json::from_str(&value)?;
        if event.id.to_hex() != id
            || event.pubkey != public
            || event.kind != Kind::Metadata
            || listing_id.as_deref() != Some("@profile")
            || job.profile.is_none()
            || job.listing.is_some()
            || !job.accepted
            || job.status != "pending-images"
            || job.images.is_empty()
        {
            return Err(fail("Only an accepted profile delivery with pending images can have its picture upload cancelled"));
        }
        job.status = "cancelled-images".into();
        job.error = Some("Picture upload cancelled. The accepted profile remains public and its picture URL may not load. Save a new profile to remove or replace the picture; this signed delivery will not be resent or uploaded".into());
        let transaction = self.db.unchecked_transaction()?;
        self.update_job(&id, &job)?;
        let mut account = self.account()?;
        account.onboarded = true;
        self.put_account(&account)?;
        transaction.commit()?;
        self.client_state()
    }
    pub fn retry_deliveries(&mut self, ids: Vec<String>) -> Result<AppState> {
        self.terms()?;
        let unique: HashSet<_> = ids.iter().collect();
        if unique.len() != ids.len() {
            return Err(fail("Duplicate delivery ID"));
        }
        for id in &ids {
            self.db
                .query_row(
                    "SELECT id FROM outbox WHERE pubkey=?1 AND id=?2",
                    params![self.public()?, id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .ok_or_else(|| fail("Unknown delivery for this identity"))?;
        }
        let mut outcomes = Vec::new();
        for id in ids {
            let value: String = self.db.query_row(
                "SELECT value FROM outbox WHERE pubkey=?1 AND id=?2",
                params![self.public()?, &id],
                |r| r.get(0),
            )?;
            let mut outcome: Pending = serde_json::from_str(&value)?;
            self.deliver(&id)?;
            let value: Option<String> = self
                .db
                .query_row(
                    "SELECT value FROM outbox WHERE pubkey=?1 AND id=?2",
                    params![self.public()?, &id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(value) = value {
                outcome = serde_json::from_str(&value)?;
            } else {
                // Only accepted jobs can be pruned from the bounded delivery history.
                outcome.status = "accepted".into();
                outcome.error = None;
            }
            outcomes.push(Delivery {
                id: id.clone(),
                kind: if outcome.profile.is_some() {
                    "profile"
                } else {
                    "listing"
                }
                .into(),
                title: outcome.title,
                status: outcome.status,
                error: outcome.error,
                event_id: Some(id),
            });
        }
        let mut state = self.client_state()?;
        for outcome in outcomes {
            if !state.deliveries.iter().any(|d| d.id == outcome.id) {
                state.deliveries.push(outcome);
            }
        }
        Ok(state)
    }
    fn deliver(&mut self, id: &str) -> Result<()> {
        self.deliver_with_outcome(id).map(|_| ())
    }
    fn deliver_with_outcome(&mut self, id: &str) -> Result<Pending> {
        self.terms()?;
        let (raw, value, listing_id): (String, String, Option<String>) = self.db.query_row(
            "SELECT raw,value,listing_id FROM outbox WHERE pubkey=?1 AND id=?2",
            params![self.public()?, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let event = Event::from_json(&raw).map_err(|_| fail("Invalid immutable outbox event"))?;
        event
            .verify()
            .map_err(|_| fail("Stored signature verification failed"))?;
        if event.id.to_hex() != id || event.pubkey != self.unlocked()?.public_key() {
            return Err(fail("Outbox event does not match this identity"));
        }
        let mut job: Pending = serde_json::from_str(&value)?;
        if (job.listing.is_some() || event.kind == Kind::from(30402))
            && (listing_id
                .as_deref()
                .map(|id| self.is_demo(id))
                .transpose()?
                .unwrap_or(false)
                || job
                    .listing
                    .as_ref()
                    .map(|listing| self.is_demo(&listing.id))
                    .transpose()?
                    .unwrap_or(false)
                || job
                    .source
                    .as_ref()
                    .map(|source| self.is_demo(&source.id))
                    .transpose()?
                    .unwrap_or(false)
                || job
                    .source
                    .as_ref()
                    .and_then(|source| source.source_url.as_deref())
                    .is_some_and(crate::scrape::is_demo_url)
                || job
                    .listing
                    .as_ref()
                    .and_then(|listing| listing.source_url.as_deref())
                    .is_some_and(crate::scrape::is_demo_url))
        {
            let transaction = self.db.unchecked_transaction()?;
            if let Some(id) = &listing_id {
                self.mark_demo(id)?;
            }
            if let Some(listing) = &job.listing {
                self.mark_demo(&listing.id)?;
            }
            if let Some(source) = &job.source {
                self.mark_demo(&source.id)?;
            }
            job.status = "rejected".into();
            job.error = Some(
                "Demo listing delivery blocked: no relay write or image upload is permitted".into(),
            );
            self.update_job(id, &job)?;
            transaction.commit()?;
            return Ok(job);
        }
        if ["accepted", "cancelled-images"].contains(&job.status.as_str()) {
            return Ok(job);
        }
        if !job.accepted {
            let outcome = self.confirm_or_send(&event, &mut job);
            match outcome {
                Ok(Outcome::Accepted) => {
                    job.accepted = true;
                    // This checkpoint precedes every media PUT, including recovery after a crash.
                    job.status = if job.images.is_empty() {
                        "accepted"
                    } else {
                        "pending-images"
                    }
                    .into();
                    job.error = None;
                    let transaction = self.db.unchecked_transaction()?;
                    self.accept_listing(&event, &job)?;
                    self.update_job(id, &job)?;
                    transaction.commit()?;
                }
                Ok(Outcome::Rejected(reason)) => {
                    job.status = "rejected".into();
                    job.error = Some(reason);
                    self.update_job(id, &job)?;
                    return Ok(job);
                }
                Err(e) => {
                    job.status = "failed".into();
                    job.error = Some(e.to_string());
                    self.update_job(id, &job)?;
                    return Ok(job);
                }
            }
        }
        for image in &job.images {
            if job.done.contains(&image.digest) {
                continue;
            }
            let result = self.cache.read(image).and_then(|bytes| {
                let keys = self.keys.as_ref().ok_or_else(|| fail("Identity locked"))?;
                self.uploader.upload(&job.blossom, image, &bytes, keys)
            });
            if let Err(e) = result {
                job.status = "pending-images".into();
                job.error = Some(if job.profile.is_some() {
                    format!("Profile accepted, but picture upload to {} failed: {e}. Confirm this service authorizes kind-0 profile pictures, then retry this exact delivery; no fallback host was used", job.blossom)
                } else {
                    e.to_string()
                });
                self.update_job(id, &job)?;
                return Ok(job);
            }
            job.done.insert(image.digest.clone());
            self.update_job(id, &job)?;
        }
        job.status = "accepted".into();
        job.error = None;
        let transaction = self.db.unchecked_transaction()?;
        self.update_job(id, &job)?;
        if job.profile.is_some() {
            let mut account = self.account()?;
            account.onboarded = true;
            self.put_account(&account)?;
        }
        transaction.commit()?;
        self.db.execute("DELETE FROM outbox WHERE pubkey=?1 AND json_extract(value,'$.status')='accepted' AND rowid NOT IN (SELECT rowid FROM outbox WHERE pubkey=?1 AND json_extract(value,'$.status')='accepted' ORDER BY rowid DESC LIMIT 200)", [self.public()?])?;
        Ok(job)
    }
    fn confirm_or_send(&mut self, event: &Event, job: &mut Pending) -> Result<Outcome> {
        let public = self.public()?;
        if job.attempted {
            let found = self
                .relay
                .query(&job.target, json!({"ids":[event.id.to_hex()],"limit":1}))?;
            if found.iter().any(|e| e.id == event.id && e.verify().is_ok()) {
                return Ok(Outcome::Accepted);
            }
        }
        let kind = if job.profile.is_some() { 0 } else { 30402 };
        let id = job.listing.as_ref().map(|l| l.id.as_str());
        let remote = nostr::latest(self.relay.as_mut(), &job.target, &public, kind, id)?;
        if remote.as_ref().map(|e| e.id.to_hex()) != job.baseline_id {
            return Err(fail(
                "Remote revision changed before delivery; held for review, not resent",
            ));
        }
        job.attempted = true;
        self.update_job(&event.id.to_hex(), job)?;
        self.relay.send(&job.target, event)
    }
    fn accept_listing(&self, event: &Event, job: &Pending) -> Result<()> {
        if let Some(listing) = &job.listing {
            self.save_event(event)?;
            if let Some(source) = &job.source {
                self.db.execute("INSERT INTO mappings VALUES(?1,?2,?3,?4) ON CONFLICT(pubkey,source_id) DO UPDATE SET listing_id=excluded.listing_id,snapshot=excluded.snapshot", params![self.public()?, source.id, listing.id, serde_json::to_string(source)?])?;
                // URL aliases remain usable after the canonical reference ID changes
                // again. They must compare against the latest accepted source, not a
                // historical snapshot that could overwrite subsequent user edits.
                self.db.execute(
                    "UPDATE mappings SET snapshot=?3 WHERE pubkey=?1 AND listing_id=?2",
                    params![self.public()?, listing.id, serde_json::to_string(source)?],
                )?;
            }
            if self
                .draft(&listing.id)?
                .is_some_and(|d| d.change.revision == job.revision)
            {
                self.db.execute(
                    "DELETE FROM drafts WHERE pubkey=?1 AND id=?2",
                    params![self.public()?, listing.id],
                )?;
            }
        }
        if let Some(profile) = &job.profile {
            let mut account = self.account()?;
            account.profile = Some(profile.clone());
            // Initial signup waits for media, but an existing account never regresses.
            account.onboarded |= job
                .images
                .iter()
                .all(|image| job.done.contains(&image.digest));
            self.put_account(&account)?;
        }
        Ok(())
    }
}

fn refresh_ai_provenance(
    listing: &mut Listing,
    before: &Listing,
    history: &[&Listing],
    source: &Listing,
    private: bool,
) {
    let mut suggestions = BTreeMap::<&str, BTreeMap<&str, String>>::new();
    for warning in before
        .warnings
        .iter()
        .chain(history.iter().flat_map(|listing| &listing.warnings))
        .chain(&source.warnings)
    {
        let warning = warning.strip_prefix("Historical ").unwrap_or(warning);
        let Some(declaration) = warning
            .strip_prefix("Local AI suggestion: ")
            .and_then(|text| {
                text.split_once("; source: ")
                    .map(|(declaration, _)| declaration)
            })
        else {
            continue;
        };
        let Some((key, value)) = declaration.split_once('=') else {
            continue;
        };
        suggestions
            .entry(key)
            .or_default()
            .entry(value)
            .or_insert_with(|| warning.to_owned());
    }
    for (key, suggestions) in suggestions {
        let value = |listing: &Listing| {
            if key == "price_frequency" {
                listing
                    .price
                    .as_ref()
                    .and_then(|price| price.frequency.clone())
            } else {
                listing
                    .facts
                    .get(key)
                    .and_then(Fact::scalar)
                    .map(str::to_owned)
            }
        };
        let old = value(before);
        let supported = value(source);
        // A missing recurrence is not a source-authorized removal of an existing
        // public/manual value when the rest of the price was refreshed.
        if key == "price_frequency"
            && !private
            && supported.is_none()
            && value(listing).is_none()
            && old
                .as_ref()
                .is_some_and(|old| suggestions.contains_key(old.as_str()))
        {
            if let Some(price) = &mut listing.price {
                price.frequency = old.clone();
            }
        }
        let current = value(listing);
        let remove = private
            && supported.is_none()
            && current == old
            && current
                .as_ref()
                .is_some_and(|current| suggestions.contains_key(current.as_str()));
        if remove {
            if key == "price_frequency" {
                if let Some(price) = &mut listing.price {
                    price.frequency = None;
                }
            } else {
                listing.facts.remove(key);
            }
        }
        let prefix = format!("Local AI suggestion: {key}=");
        let historical = format!("Historical {prefix}");
        let hold = if key == "price_frequency" {
            "Unresolved asking price: retained local AI suggestion for price_frequency".into()
        } else {
            format!("Unresolved {key}: retained local AI suggestion")
        };
        listing.warnings.retain(|warning| {
            !warning.starts_with(&prefix)
                && !warning.starts_with(&historical)
                && !warning.starts_with(&hold)
        });
        let mut stale = false;
        for (suggested, provenance) in suggestions {
            if remove && current.as_deref() == Some(suggested) {
                continue;
            }
            let matches = current.as_deref() == Some(suggested);
            let fresh = matches && current == supported && source.warnings.contains(&provenance);
            if matches && current != supported {
                stale = true;
            }
            listing
                .warnings
                .push(if fresh || matches && current != supported {
                    provenance
                } else {
                    format!("Historical {provenance}")
                });
        }
        if stale {
            listing.warnings.push(format!("{hold} is not supported by the current scan. Replace or remove this value, or rescan with fresh source evidence, before approving"));
        }
    }
}

fn merge_source(
    mut live: Listing,
    previous: &Listing,
    source: &Listing,
    preserve_edits: bool,
) -> Listing {
    let building_was_missing = !live.facts.contains_key("has_building");
    let building_was_inferred = live
        .warnings
        .iter()
        .any(|warning| warning == BUILDING_AREA_INFERENCE)
        || (previous
            .warnings
            .iter()
            .any(|warning| warning == BUILDING_AREA_INFERENCE)
            && live.facts.get("has_building") == previous.facts.get("has_building"));
    if previous.title != source.title
        && !source.title.is_empty()
        && (!preserve_edits || live.title == previous.title)
    {
        live.title = source.title.clone();
    }
    if previous.summary != source.summary
        && source.summary.is_some()
        && (!preserve_edits || live.summary == previous.summary)
    {
        live.summary = source.summary.clone();
    }
    if previous.status != source.status
        && source.status.is_some()
        && (!preserve_edits || live.status == previous.status)
    {
        live.status = source.status.clone();
    }
    if previous.description != source.description
        && !source.description.is_empty()
        && (!preserve_edits || live.description == previous.description)
    {
        live.description = source.description.clone();
    }
    if previous.location != source.location
        && !source.location.is_empty()
        && (!preserve_edits || live.location == previous.location)
    {
        live.location = source.location.clone();
    }
    if previous.price != source.price
        && source.price.is_some()
        && (!preserve_edits || live.price == previous.price)
    {
        live.price = source.price.clone();
    }
    if previous.images != source.images
        && !source.images.is_empty()
        && (!preserve_edits || live.images == previous.images)
    {
        live.images = source.images.clone();
    }
    if previous.language != source.language
        && !source.language.is_empty()
        && (!preserve_edits || live.language == previous.language)
    {
        live.language = source.language.clone();
    }
    if previous.reference != source.reference
        && source.reference.is_some()
        && (!preserve_edits || live.reference == previous.reference)
    {
        live.reference = source.reference.clone();
    }
    for (key, value) in &source.facts {
        if key == "has_building"
            && live.facts.contains_key(key)
            && source
                .warnings
                .iter()
                .any(|warning| warning == BUILDING_AREA_INFERENCE)
        {
            continue;
        }
        if previous.facts.get(key) != source.facts.get(key)
            && (!preserve_edits || live.facts.get(key) == previous.facts.get(key))
        {
            live.facts.insert(key.clone(), value.clone());
        }
    }
    if source.source_url.is_some() && (!preserve_edits || live.source_url == previous.source_url) {
        live.source_url = source.source_url.clone();
    }
    for warning in &source.warnings {
        if warning == BUILDING_AREA_INFERENCE
            && (!(building_was_missing || building_was_inferred)
                || live.facts.get("has_building") != source.facts.get("has_building"))
        {
            continue;
        }
        if !live.warnings.contains(warning) {
            live.warnings.push(warning.clone());
        }
    }
    live
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::nostr::{SecretKey, Tag};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct RelayData {
        events: Vec<Event>,
        sent: Vec<Event>,
        trace: Vec<String>,
        queries: Vec<Value>,
        uncertain: bool,
        accepted_uncertain: bool,
        rejected: bool,
        image_failure: bool,
        profile_image_denied: bool,
        read_failure: bool,
        database: Option<std::path::PathBuf>,
    }
    struct FakeRelay(Arc<Mutex<RelayData>>);
    impl Relay for FakeRelay {
        fn query(&mut self, _: &str, filter: Value) -> Result<Vec<Event>> {
            let mut data = self.0.lock().unwrap();
            data.queries.push(filter.clone());
            if data.read_failure {
                return Err(fail("Relay inventory unavailable"));
            }
            let mut events: Vec<_> = data
                .events
                .iter()
                .filter(|e| {
                    filter.get("ids").is_none_or(|ids| {
                        ids.as_array()
                            .unwrap()
                            .iter()
                            .any(|id| id == &e.id.to_hex())
                    }) && filter.get("authors").is_none_or(|authors| {
                        authors
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|p| p == &e.pubkey.to_hex())
                    }) && filter.get("kinds").is_none_or(|kinds| {
                        kinds
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|k| k.as_u64() == Some(e.kind.as_u16() as u64))
                    }) && filter
                        .get("until")
                        .is_none_or(|until| e.created_at.as_secs() <= until.as_u64().unwrap())
                        && filter.get("#d").is_none_or(|ids| {
                            ids.as_array().unwrap().iter().any(|id| {
                                nostr::tags(e)
                                    .iter()
                                    .any(|t| t[0] == "d" && t.get(1).is_some_and(|s| id == s))
                            })
                        })
                })
                .cloned()
                .collect();
            events.sort_by(|a, b| {
                b.created_at
                    .cmp(&a.created_at)
                    .then_with(|| a.id.cmp(&b.id))
            });
            events.truncate(filter["limit"].as_u64().unwrap_or(100) as usize);
            Ok(events)
        }
        fn send(&mut self, _: &str, event: &Event) -> Result<Outcome> {
            event.verify().unwrap();
            let mut data = self.0.lock().unwrap();
            if let Some(path) = &data.database {
                let db = Connection::open(path).unwrap();
                let raw: String = db
                    .query_row(
                        "SELECT raw FROM outbox WHERE id=?1",
                        [event.id.to_hex()],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(
                    raw,
                    event.as_json(),
                    "signature must be persisted before the first send"
                );
            }
            data.sent.push(event.clone());
            data.trace.push(format!("event:{}", event.id));
            if data.rejected {
                return Ok(Outcome::Rejected("restricted: rejected".into()));
            }
            if data.uncertain {
                data.uncertain = false;
                if data.accepted_uncertain {
                    data.events.push(event.clone());
                }
                return Err(fail("Lost connection after transmit"));
            }
            data.events.push(event.clone());
            Ok(Outcome::Accepted)
        }
    }
    struct FakeUploader(Arc<Mutex<RelayData>>);
    impl Uploader for FakeUploader {
        fn upload(
            &mut self,
            root: &str,
            image: &ImageJob,
            bytes: &[u8],
            keys: &Keys,
        ) -> Result<()> {
            assert_eq!(crate::media::hash(bytes), image.digest);
            let mut data = self.0.lock().unwrap();
            assert!(data.events.iter().any(|e| e.pubkey == keys.public_key() && (
                (e.kind == Kind::Metadata && serde_json::from_str::<Value>(&e.content).ok()
                    .is_some_and(|v| v["picture"].as_str() == Some(&image.url)))
                || nostr::tags(e).iter().any(|t| t[0] == "image" && t.get(1) == Some(&image.url))
            )), "Blossom requires an already accepted same-key profile or listing referencing the exact public URL");
            if let Some(path) = &data.database {
                let db = Connection::open(path).unwrap();
                let mut stmt = db
                    .prepare("SELECT value FROM outbox WHERE pubkey=?1")
                    .unwrap();
                let jobs = stmt
                    .query_map([keys.public_key().to_hex()], |r| r.get::<_, String>(0))
                    .unwrap()
                    .map(|r| serde_json::from_str::<Pending>(&r.unwrap()).unwrap())
                    .collect::<Vec<_>>();
                assert!(
                    jobs.iter().any(|job| job.accepted
                        && job.status == "pending-images"
                        && job.blossom == root
                        && job.images.iter().any(|i| i.url == image.url
                            && i.digest == image.digest
                            && i.size == bytes.len())),
                    "Accepted image job must be durably checkpointed before PUT"
                );
            }
            data.trace.push(format!("put:{}", image.digest));
            if data.profile_image_denied {
                return Err(fail("Blossom HTTP 403"));
            }
            if data.image_failure {
                data.image_failure = false;
                return Err(fail("Temporary image failure"));
            }
            Ok(())
        }
    }
    #[derive(Clone, Default)]
    struct FakeVault(
        Arc<Mutex<BTreeMap<String, String>>>,
        Arc<Mutex<BTreeMap<String, String>>>,
        Arc<Mutex<Option<&'static str>>>,
    );
    impl Vault for FakeVault {
        fn put(&self, keys: &Keys) -> Result<()> {
            if *self.2.lock().unwrap() == Some("put_key") {
                return Err(fail("OS key store refused the secret"));
            }
            self.0.lock().unwrap().insert(
                keys.public_key().to_hex(),
                if *self.2.lock().unwrap() == Some("put_key_corrupt") {
                    "invalid stored key".into()
                } else {
                    keys.secret_key().to_secret_hex()
                },
            );
            Ok(())
        }
        fn get(&self, public: &str) -> Result<Keys> {
            if *self.2.lock().unwrap() == Some("get_key") {
                return Err(fail("OS key store unavailable"));
            }
            self.0
                .lock()
                .unwrap()
                .get(public)
                .ok_or_else(|| fail("OS key store unavailable"))
                .and_then(|s| {
                    SecretKey::from_hex(s)
                        .map(Keys::new)
                        .map_err(|_| fail("Invalid stored key"))
                })
        }
        fn put_phrase(&self, public: &str, phrase: &str) -> Result<()> {
            if *self.2.lock().unwrap() == Some("put_phrase") {
                return Err(fail("OS key store refused the recovery phrase"));
            }
            self.1.lock().unwrap().insert(
                public.into(),
                if *self.2.lock().unwrap() == Some("put_phrase_corrupt") {
                    "invalid stored phrase".into()
                } else {
                    phrase.into()
                },
            );
            Ok(())
        }
        fn get_phrase(&self, public: &str) -> Result<Option<zeroize::Zeroizing<String>>> {
            if *self.2.lock().unwrap() == Some("get_phrase") {
                return Err(fail("OS recovery phrase store unavailable"));
            }
            Ok(self
                .1
                .lock()
                .unwrap()
                .get(public)
                .cloned()
                .map(zeroize::Zeroizing::new))
        }
    }
    struct Harness {
        store: Store,
        data: Arc<Mutex<RelayData>>,
        vault: FakeVault,
        dir: tempfile::TempDir,
    }
    impl Harness {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let data = Arc::new(Mutex::new(RelayData {
                database: Some(dir.path().join("client.sqlite3")),
                ..RelayData::default()
            }));
            let vault = FakeVault::default();
            let store = Store::init(
                Connection::open(dir.path().join("client.sqlite3")).unwrap(),
                Cache::new(dir.path().join("images")).unwrap(),
                Box::new(vault.clone()),
                Box::new(FakeRelay(data.clone())),
                Box::new(FakeUploader(data.clone())),
            )
            .unwrap();
            Self {
                store,
                data,
                vault,
                dir,
            }
        }
        fn ready(&mut self) {
            self.store.create_identity().unwrap();
            self.store
                .export_to(&self.dir.path().join("key.txt"))
                .unwrap();
            self.store.save_profile(profile(), true).unwrap();
            self.data.lock().unwrap().sent.clear();
            self.data.lock().unwrap().trace.clear();
        }
        fn seed(&mut self, id: &str) -> Event {
            let keys = self.store.unlocked().unwrap();
            let e = nostr::sign(&listing(id), None, keys).unwrap();
            self.store.save_event(&e).unwrap();
            self.data.lock().unwrap().events.push(e.clone());
            e
        }
        fn approve(&mut self, id: &str) -> AppState {
            let c = self.store.draft(id).unwrap().unwrap().change;
            self.store
                .publish_changes(vec![Approval {
                    id: c.id,
                    revision: c.revision,
                }])
                .unwrap()
        }
    }
    fn profile() -> Profile {
        Profile {
            name: "Contact".into(),
            business_name: "Agency".into(),
            website: "https://agency.be/".into(),
            phone: "+32 123".into(),
            picture: Some("https://cdn.agency.be/profile.jpg".into()),
            nip05: None,
        }
    }
    fn checked_nip05(store: &mut Store, identifier: &str) -> AppState {
        let document = store.prepare_nip05(identifier).unwrap();
        let request = store.prepare_nip05_request(identifier).unwrap();
        let outcome = crate::nip05::outcome(
            &request.public,
            &request.identifier,
            Ok(crate::nip05::Response {
                status: 200,
                body: document.json.into_bytes(),
            }),
        );
        store.finish_nip05_request(request, outcome).unwrap()
    }
    #[test]
    fn nip05_old_accounts_and_profile_dtos_default_to_unchecked() {
        let account: Account = serde_json::from_value(json!({
            "generated": false, "exported": false, "terms": null, "onboarded": false,
            "profile": {"name":"Agent", "businessName":"Agency", "website":"", "phone":"", "picture":null}
        })).unwrap();
        assert_eq!(account.profile.unwrap().nip05, None);
        assert!(account.nip05.evidence.is_none());
        assert_eq!(
            serde_json::to_value(Nip05State::default()).unwrap(),
            json!({
                "setup":"not-started", "identifier":null, "checkedAt":null,
                "status":"unchecked", "message":null
            })
        );
    }
    #[test]
    fn nip05_generation_export_check_and_skip_never_publish() {
        let mut h = Harness::new();
        h.ready();
        let queries = h.data.lock().unwrap().queries.len();
        let document = h.store.prepare_nip05("agent@agency.be").unwrap();
        assert_eq!(
            h.store.client_state().unwrap().nip05.status,
            Nip05Status::Unchecked
        );
        let store = Mutex::new(h.store);
        let path = h.dir.path().join("nostr.json");
        assert!(!Store::export_nip05_shared(&store, "agent@agency.be", || {
            assert!(
                store.try_lock().is_ok(),
                "save dialog must not own the Store lock"
            );
            Ok(None)
        })
        .unwrap());
        assert!(!path.exists());
        assert!(Store::export_nip05_shared(&store, "agent@agency.be", || {
            assert!(store.try_lock().is_ok());
            Ok(Some(path.clone()))
        })
        .unwrap());
        assert_eq!(std::fs::read_to_string(path).unwrap(), document.json);
        let state = Store::check_nip05_shared(&store, "agent@agency.be", |url| {
            assert!(
                store.try_lock().is_ok(),
                "network must not own the Store lock"
            );
            assert_eq!(
                url.as_str(),
                "https://agency.be/.well-known/nostr.json?name=agent"
            );
            Ok(crate::nip05::Response {
                status: 200,
                body: document.json.into_bytes(),
            })
        })
        .unwrap();
        assert_eq!(state.nip05.status, Nip05Status::Match);
        assert_eq!(state.nip05.setup, Nip05Setup::NotStarted);
        let state = store.lock().unwrap().skip_nip05().unwrap();
        assert_eq!(state.nip05.setup, Nip05Setup::Skipped);
        assert_eq!(state.nip05.status, Nip05Status::Unchecked);
        assert_eq!(state.nip05.checked_at, None);
        assert!(store
            .lock()
            .unwrap()
            .publish_nip05("agent@agency.be")
            .is_err());
        let data = h.data.lock().unwrap();
        assert!(data.sent.is_empty());
        assert_eq!(data.queries.len(), queries);
    }
    #[test]
    fn nip05_evidence_is_exact_account_scoped_and_expires_from_request_time() {
        let mut h = Harness::new();
        h.ready();
        checked_nip05(&mut h.store, "agent@agency.be");
        assert!(h.store.require_nip05_match("agent@agency.be").is_ok());
        assert!(h.store.require_nip05_match("other@agency.be").is_err());
        assert!(h.store.require_nip05_match("agent@www.agency.be").is_err());
        let now = crate::now();
        let mut account = h.store.account().unwrap();
        let evidence = account.nip05.evidence.as_mut().unwrap();
        evidence.checked_at = Some(now - crate::nip05::MAX_AGE);
        assert!(evidence.fresh(now));
        assert!(!evidence.fresh(now + 1));
        evidence.checked_at = Some(now - crate::nip05::MAX_AGE - 1);
        h.store.put_account(&account).unwrap();
        assert_eq!(
            h.store.client_state().unwrap().nip05.status,
            Nip05Status::Stale
        );
        assert!(h.store.publish_nip05("agent@agency.be").is_err());
        account.nip05.evidence.as_mut().unwrap().checked_at = Some(now + 100);
        h.store.put_account(&account).unwrap();
        assert_eq!(
            h.store.client_state().unwrap().nip05.status,
            Nip05Status::Stale
        );
        assert!(h.store.publish_nip05("agent@agency.be").is_err());
        account.nip05.evidence.as_mut().unwrap().checked_at = Some(now);
        account.nip05.evidence.as_mut().unwrap().public = Keys::generate().public_key().to_hex();
        h.store.put_account(&account).unwrap();
        assert!(h.store.publish_nip05("agent@agency.be").is_err());
        assert_eq!(
            h.store.client_state().unwrap().nip05.status,
            Nip05Status::Unchecked
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn nip05_late_checks_cannot_replace_newer_checks_skips_claims_or_accounts() {
        let mut h = Harness::new();
        h.ready();
        let old = h.store.prepare_nip05_request("old@agency.be").unwrap();
        checked_nip05(&mut h.store, "new@agency.be");
        let state = h
            .store
            .finish_nip05_request(old, (Nip05Status::Match, "old".into()))
            .unwrap();
        assert_eq!(state.nip05.identifier.as_deref(), Some("new@agency.be"));
        let old = h.store.prepare_nip05_request("old@agency.be").unwrap();
        h.store.skip_nip05().unwrap();
        assert_eq!(
            h.store
                .finish_nip05_request(old, (Nip05Status::Match, "old".into()))
                .unwrap()
                .nip05
                .status,
            Nip05Status::Unchecked
        );
        let old = h.store.prepare_nip05_request("old@agency.be").unwrap();
        let mut account = h.store.account().unwrap();
        account.profile.as_mut().unwrap().nip05 = Some("imported@agency.be".into());
        h.store.put_account(&account).unwrap();
        assert_eq!(
            h.store
                .finish_nip05_request(old, (Nip05Status::Match, "old".into()))
                .unwrap()
                .nip05
                .status,
            Nip05Status::Unchecked
        );
        let old = h.store.prepare_nip05_request("old@agency.be").unwrap();
        let keys = h.store.unlocked().unwrap().clone();
        h.store.logout().unwrap();
        h.store.activate(Keys::generate(), false).unwrap();
        assert_eq!(
            h.store
                .finish_nip05_request(old, (Nip05Status::Match, "old".into()))
                .unwrap()
                .nip05
                .status,
            Nip05Status::Unchecked
        );
        h.store.activate(keys, true).unwrap();
        let old = h.store.prepare_nip05_request("old@agency.be").unwrap();
        let keys = h.store.unlocked().unwrap().clone();
        h.store.logout().unwrap();
        h.store.activate(keys, true).unwrap();
        assert_eq!(
            h.store
                .finish_nip05_request(old, (Nip05Status::Match, "old".into()))
                .unwrap()
                .nip05
                .status,
            Nip05Status::Unchecked
        );
    }
    #[test]
    fn nip05_export_rejects_identity_change_during_unlocked_dialog() {
        let mut h = Harness::new();
        h.ready();
        let store = Mutex::new(h.store);
        let path = h.dir.path().join("nostr.json");
        assert!(Store::export_nip05_shared(&store, "agent@agency.be", || {
            store
                .lock()
                .unwrap()
                .activate(Keys::generate(), false)
                .unwrap();
            Ok(Some(path.clone()))
        })
        .is_err());
        assert!(!path.exists());
    }
    #[test]
    fn nip05_publication_preserves_unknown_metadata_and_retries_the_exact_signed_job() {
        let mut h = Harness::new();
        h.ready();
        let remote = EventBuilder::new(Kind::Metadata, json!({
            "name":"Contact", "about":"Keep exactly", "future":{"a":[1,2]}, "nip05":"imported@agency.be"
        }).to_string()).custom_created_at(Timestamp::from(crate::now()+2))
            .sign_with_keys(h.store.unlocked().unwrap()).unwrap();
        h.data.lock().unwrap().events.push(remote);
        h.store.refresh_profile().unwrap();
        let imported = h.store.client_state().unwrap();
        assert_eq!(
            imported.profile.unwrap().nip05.as_deref(),
            Some("imported@agency.be")
        );
        assert_eq!(imported.nip05.status, Nip05Status::Unchecked);
        // Fill required contact fields without requiring a check of the unchanged imported claim.
        let mut edited = profile();
        edited.nip05 = Some("imported@agency.be".into());
        h.store.save_profile(edited, false).unwrap();
        h.data.lock().unwrap().sent.clear();
        checked_nip05(&mut h.store, "agent@agency.be");
        h.data.lock().unwrap().uncertain = true;
        let state = h.store.publish_nip05("agent@agency.be").unwrap();
        assert_eq!(state.deliveries[0].status, "failed");
        assert_eq!(
            state.profile.unwrap().nip05.as_deref(),
            Some("imported@agency.be")
        );
        let signed = h.data.lock().unwrap().sent[0].clone();
        let value: Value = serde_json::from_str(&signed.content).unwrap();
        assert_eq!(value["nip05"], "agent@agency.be");
        assert_eq!(value["about"], "Keep exactly");
        assert_eq!(value["future"], json!({"a":[1,2]}));
        assert!(h
            .store
            .publish_nip05("agent@agency.be")
            .unwrap_err()
            .to_string()
            .contains("retry that exact delivery"));
        // Expiring the evidence does not alter or re-sign an already approved immutable job.
        let mut account = h.store.account().unwrap();
        account.nip05.evidence.as_mut().unwrap().checked_at =
            Some(crate::now() - crate::nip05::MAX_AGE - 1);
        h.store.put_account(&account).unwrap();
        let state = h.store.retry_deliveries(vec![signed.id.to_hex()]).unwrap();
        assert_eq!(state.nip05.setup, Nip05Setup::Configured);
        assert_eq!(state.nip05.status, Nip05Status::Stale);
        assert_eq!(
            state.profile.unwrap().nip05.as_deref(),
            Some("agent@agency.be")
        );
        assert!(h
            .data
            .lock()
            .unwrap()
            .sent
            .iter()
            .all(|e| e.as_json() == signed.as_json()));
    }
    #[test]
    fn nip05_publication_only_patches_identifier_and_caches_fresh_remote_contacts() {
        let mut h = Harness::new();
        h.ready();
        let cached = h.store.client_state().unwrap().profile.unwrap();
        assert!(!cached.phone.is_empty());
        checked_nip05(&mut h.store, "agent@agency.be");
        let metadata = json!({
            "name":"New contact", "display_name":"New agency",
            "website":"https://new-agency.be/", "picture":"https://new-agency.be/new.jpg",
            "about":"Keep exactly", "future":{"nested":[false,null,{"x":1}]}
        });
        let remote = EventBuilder::new(Kind::Metadata, metadata.to_string())
            .custom_created_at(Timestamp::from(crate::now() + 2))
            .sign_with_keys(h.store.unlocked().unwrap())
            .unwrap();
        {
            let mut data = h.data.lock().unwrap();
            data.events.push(remote.clone());
            data.uncertain = true;
        }
        let state = h.store.publish_nip05("agent@agency.be").unwrap();
        assert_eq!(state.profile, Some(cached));
        let signed = h.data.lock().unwrap().sent[0].clone();
        let mut expected = metadata;
        expected["nip05"] = json!("agent@agency.be");
        let actual: Value = serde_json::from_str(&signed.content).unwrap();
        assert_eq!(actual, expected);
        assert!(
            actual.get("phone").is_none(),
            "a removed phone must never be restored from cache"
        );
        let pending = h
            .store
            .rows::<Pending>("outbox")
            .unwrap()
            .into_iter()
            .find(|job| job.revision == signed.id.to_hex())
            .unwrap();
        assert_eq!(pending.baseline_id, Some(remote.id.to_hex()));
        assert!(pending.images.is_empty());
        let expected_profile = Profile {
            name: "New contact".into(),
            business_name: "New agency".into(),
            website: "https://new-agency.be/".into(),
            phone: String::new(),
            picture: Some("https://new-agency.be/new.jpg".into()),
            nip05: Some("agent@agency.be".into()),
        };
        assert_eq!(pending.profile, Some(expected_profile.clone()));
        let state = h.store.retry_deliveries(vec![signed.id.to_hex()]).unwrap();
        assert_eq!(state.profile, Some(expected_profile));
        assert!(h
            .data
            .lock()
            .unwrap()
            .sent
            .iter()
            .all(|event| event.as_json() == signed.as_json()));
    }
    #[test]
    fn nip05_publication_preserves_removed_and_malformed_remote_fields_without_normalizing() {
        for (metadata, expected_profile) in [
            (json!({"about":"Only this remains"}), Profile::default()),
            (
                json!({
                    "name":["raw"], "display_name":{"raw":true}, "business_name":"Legacy agency",
                    "website":42, "phone":false, "picture":{"url":"raw"},
                    "unknown":{"phone":null,"deep":[1,2,3]}
                }),
                Profile {
                    business_name: "Legacy agency".into(),
                    ..Profile::default()
                },
            ),
        ] {
            let mut h = Harness::new();
            h.ready();
            checked_nip05(&mut h.store, "agent@agency.be");
            let remote = EventBuilder::new(Kind::Metadata, metadata.to_string())
                .custom_created_at(Timestamp::from(crate::now() + 2))
                .sign_with_keys(h.store.unlocked().unwrap())
                .unwrap();
            h.data.lock().unwrap().events.push(remote);
            let state = h.store.publish_nip05("agent@agency.be").unwrap();
            let mut expected_metadata = metadata;
            expected_metadata["nip05"] = json!("agent@agency.be");
            let signed = h.data.lock().unwrap().sent[0].clone();
            assert_eq!(
                serde_json::from_str::<Value>(&signed.content).unwrap(),
                expected_metadata
            );
            assert_eq!(
                state.profile,
                Some(Profile {
                    nip05: Some("agent@agency.be".into()),
                    ..expected_profile
                })
            );
        }
    }
    #[test]
    fn nip05_matching_remote_claim_refreshes_contacts_without_another_write() {
        let mut h = Harness::new();
        h.ready();
        checked_nip05(&mut h.store, "agent@agency.be");
        let metadata = json!({"name":"New contact", "nip05":"agent@agency.be", "picture":null});
        let remote = EventBuilder::new(Kind::Metadata, metadata.to_string())
            .custom_created_at(Timestamp::from(crate::now() + 2))
            .sign_with_keys(h.store.unlocked().unwrap())
            .unwrap();
        h.data.lock().unwrap().events.push(remote);
        let state = h.store.publish_nip05("agent@agency.be").unwrap();
        assert_eq!(
            state.profile,
            Some(Profile {
                name: "New contact".into(),
                nip05: Some("agent@agency.be".into()),
                ..Profile::default()
            })
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn nip05_publication_requires_a_prior_profile_and_a_present_fresh_remote_profile() {
        let mut h = Harness::new();
        h.ready();
        checked_nip05(&mut h.store, "agent@agency.be");
        let mut account = h.store.account().unwrap();
        let profile = account.profile.take();
        h.store.put_account(&account).unwrap();
        assert!(h.store.publish_nip05("agent@agency.be").is_err());
        account.profile = profile;
        h.store.put_account(&account).unwrap();
        let before = h.store.rows::<Pending>("outbox").unwrap().len();
        h.data.lock().unwrap().events.clear();
        assert!(h.store.publish_nip05("agent@agency.be").is_err());
        assert_eq!(h.store.rows::<Pending>("outbox").unwrap().len(), before);
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn nip05_evidence_and_skip_survive_restart_without_crossing_accounts() {
        let mut h = Harness::new();
        h.ready();
        let keys = h.store.unlocked().unwrap().clone();
        let checked = checked_nip05(&mut h.store, "agent@agency.be");
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        let state = reopened.client_state().unwrap();
        assert!(state.identity.locked);
        assert_eq!(state.nip05.status, Nip05Status::Match);
        assert_eq!(state.nip05.checked_at, checked.nip05.checked_at);
        let evidence = reopened.account().unwrap().nip05.evidence.unwrap();
        assert_eq!(evidence.public, keys.public_key().to_hex());
        assert_eq!(evidence.identifier, "agent@agency.be");
        reopened.activate(Keys::generate(), false).unwrap();
        assert_eq!(
            reopened.client_state().unwrap().nip05.status,
            Nip05Status::Unchecked
        );
        reopened.activate(keys.clone(), true).unwrap();
        assert_eq!(
            reopened.client_state().unwrap().nip05.status,
            Nip05Status::Match
        );
        reopened.skip_nip05().unwrap();
        reopened.activate(Keys::generate(), false).unwrap();
        let state = reopened.activate(keys, true).unwrap();
        assert_eq!(state.nip05.setup, Nip05Setup::Skipped);
        assert_eq!(state.nip05.status, Nip05Status::Unchecked);
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn nip05_failed_recheck_revokes_match_and_completion_never_renews_request_time() {
        let mut h = Harness::new();
        h.ready();
        checked_nip05(&mut h.store, "agent@agency.be");
        let store = Mutex::new(h.store);
        let state = Store::check_nip05_shared(&store, "agent@agency.be", |_| {
            Err(fail("offline nsec1DO_NOT_ECHO"))
        })
        .unwrap();
        assert_eq!(state.nip05.status, Nip05Status::Unavailable);
        assert!(!state.nip05.message.unwrap().contains("nsec"));
        let mut store = store.lock().unwrap();
        assert!(store.publish_nip05("agent@agency.be").is_err());
        let mut request = store.prepare_nip05_request("agent@agency.be").unwrap();
        assert_eq!(
            store.client_state().unwrap().nip05.status,
            Nip05Status::Unchecked
        );
        request.started_at = crate::now() - crate::nip05::MAX_AGE - 1;
        let state = store
            .finish_nip05_request(request, (Nip05Status::Match, "matched".into()))
            .unwrap();
        assert_eq!(state.nip05.status, Nip05Status::Stale);
        assert!(store.publish_nip05("agent@agency.be").is_err());
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn nip05_changed_claim_and_failed_fresh_profile_read_fail_closed() {
        let mut h = Harness::new();
        h.ready();
        let mut edited = profile();
        edited.nip05 = Some("agent@agency.be".into());
        let state = h.store.save_profile(edited.clone(), false).unwrap();
        assert_eq!(
            state.profile.unwrap().nip05,
            None,
            "contact approval cannot add a cached claim"
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
        checked_nip05(&mut h.store, "agent@agency.be");
        let before = h.store.rows::<Pending>("outbox").unwrap().len();
        h.data.lock().unwrap().read_failure = true;
        assert!(h.store.publish_nip05("agent@agency.be").is_err());
        assert_eq!(h.store.rows::<Pending>("outbox").unwrap().len(), before);
        assert!(h.data.lock().unwrap().sent.is_empty());
        h.data.lock().unwrap().read_failure = false;
        h.store.publish_nip05("agent@agency.be").unwrap();
        h.store.skip_nip05().unwrap();
        let sent = h.data.lock().unwrap().sent.len();
        let state = h.store.save_profile(profile(), false).unwrap();
        assert_eq!(
            state.profile.unwrap().nip05.as_deref(),
            Some("agent@agency.be")
        );
        assert_eq!(h.data.lock().unwrap().sent.len(), sent);

        let latest = h
            .data
            .lock()
            .unwrap()
            .events
            .iter()
            .filter(|e| e.kind == Kind::Metadata)
            .max_by_key(|e| e.created_at)
            .cloned()
            .unwrap();
        let mut metadata: Value = serde_json::from_str(&latest.content).unwrap();
        metadata["nip05"] = json!("external@agency.be");
        let remote = EventBuilder::new(Kind::Metadata, metadata.to_string())
            .custom_created_at(Timestamp::from(latest.created_at.as_secs() + 10))
            .sign_with_keys(h.store.unlocked().unwrap())
            .unwrap();
        h.data.lock().unwrap().events.push(remote);
        let state = h.store.save_profile(edited, false).unwrap();
        assert_eq!(
            state.profile.unwrap().nip05.as_deref(),
            Some("external@agency.be")
        );
    }
    fn listing(id: &str) -> Listing {
        Listing {
            id: id.into(),
            reference: Some(id.into()),
            title: "Home".into(),
            description: "## Home\n\nFull description".into(),
            language: "nl".into(),
            price: Some(Price {
                amount: "250000.25".into(),
                currency: "EUR".into(),
                frequency: None,
            }),
            facts: [
                ("category", "residential"),
                ("transaction", "sale"),
                ("country", "BE"),
                ("jurisdiction", "BE-VLG"),
                ("has_building", "true"),
                ("price_basis", "total"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), Fact::One(v.into())))
            .collect(),
            ..Listing::default()
        }
    }
    struct ScanFetch(BTreeMap<&'static str, Vec<u8>>);
    impl crate::net::Fetch for ScanFetch {
        fn get(&mut self, url: &url::Url, _: usize) -> Result<crate::net::Reply> {
            self.0
                .get(url.path())
                .cloned()
                .map(|body| crate::net::Reply {
                    url: url.clone(),
                    body,
                })
                .ok_or_else(|| {
                    fail("HTTP 404 https://user:password@agency.be/?secret=nsec1ERROR#private")
                })
        }
    }
    fn progress_fetch() -> ScanFetch {
        ScanFetch(BTreeMap::from([
            ("/robots.txt", b"Sitemap: https://agency.be/root.xml?secret=nsec1SITEMAP".to_vec()),
            ("/root.xml", b"<urlset/>".to_vec()),
            ("/", br#"<html lang="nl"><script type="application/ld+json">{"@type":"RealEstateListing","name":"PRIVATE-TITLE","sku":"SCAN-REF","description":"nsec1DESCRIPTION private listing text","image":"https://agency.be/cover.jpg?secret=nsec1IMAGE","itemOffered":{"@type":"House"}}</script></html>"#.to_vec()),
        ]))
    }
    fn cached_cover(h: &Harness, source: &str, color: u8) -> String {
        use base64::Engine;
        let mut image = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 3, image::Rgb([color; 3])))
            .write_to(&mut image, image::ImageFormat::Jpeg)
            .unwrap();
        let preview = crate::media::thumbnail(image.get_ref()).unwrap();
        std::fs::write(
            h.dir.path().join("images").join(format!(
                "thumb-{}.jpg",
                crate::media::hash(source.as_bytes())
            )),
            base64::engine::general_purpose::STANDARD
                .decode(preview.split_once(',').unwrap().1)
                .unwrap(),
        )
        .unwrap();
        preview
    }
    fn cached_progress_cover(h: &Harness) {
        cached_cover(h, "https://agency.be/cover.jpg?secret=nsec1IMAGE", 0);
    }
    #[test]
    fn demo_scan_root_restriction_survives_edits_discard_completion_and_reopen() {
        let mut h = Harness::new();
        h.ready();
        let mut fetch = ScanFetch(BTreeMap::from([
            ("/robots.txt", b"Sitemap: /sitemap.xml".to_vec()),
            ("/sitemap.xml", b"<urlset/>".to_vec()),
            ("/fr/start", br#"<html lang="fr"><script type="application/ld+json">{"@type":"RealEstateListing","name":"Demo house","sku":"DEMO-17","description":"A complete property description","itemOffered":{"@type":"House"}}</script></html>"#.to_vec()),
        ]));
        let mut scan = crate::scrape::scan(
            &mut fetch,
            &url::Url::parse("https://demo.screenestate.com/fr/start").unwrap(),
            "fr",
        )
        .unwrap();
        assert!(scan.demo);
        assert_eq!(scan.listings.len(), 1);
        // Even a changed extraction URL cannot override the validated scan-root restriction.
        scan.listings[0].source_url = Some("https://agency.be/not-the-root".into());
        scan.listings[0].images = vec!["https://demo.screenestate.com/never-fetch-demo.jpg".into()];
        let source = scan.listings[0].clone();
        h.store.ingest_scan(scan).unwrap();
        let mut edit = h.store.client_state().unwrap().changes.remove(0).draft;
        edit.source_url = None;
        edit.title = "Reviewed demo title".into();
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(change.demo);
        assert!(change.can_publish, "{:?}", change.issues);
        let edited = change.draft;
        h.store.discard_changes(vec![edited.id.clone()]).unwrap();
        let change = h
            .store
            .edit_listing(edited.clone())
            .unwrap()
            .changes
            .remove(0);
        assert!(change.demo);
        let outbox = h.store.rows::<Pending>("outbox").unwrap().len();
        let events = h.store.events().unwrap();
        let cached = std::fs::read_dir(h.dir.path().join("images"))
            .unwrap()
            .count();
        h.data.lock().unwrap().queries.clear();
        h.data.lock().unwrap().read_failure = true;
        let response = h.store.publish_changes_with_progress(
            vec![Approval {
                id: change.id.clone(),
                revision: change.revision,
            }],
            |_| {},
        );
        assert_eq!(response.summary.phase, PublishPhase::Complete);
        assert_eq!(response.summary.processed, 1);
        assert_eq!(response.summary.accepted, 0);
        assert_eq!(
            response.summary.outcomes[0],
            PublishOutcome {
                id: change.id,
                title: edited.title.clone(),
                status: PublishStatus::Demo,
                event_id: None,
                error: None
            }
        );
        let state = response.state.unwrap();
        assert!(state.changes.is_empty());
        assert_eq!(state.listings[0], edited);
        assert!(state.listings[0].event_id.is_none());
        assert_eq!(h.store.events().unwrap().len(), events.len());
        assert_eq!(h.store.rows::<Pending>("outbox").unwrap().len(), outbox);
        assert_eq!(
            std::fs::read_dir(h.dir.path().join("images"))
                .unwrap()
                .count(),
            cached
        );
        assert!(h.data.lock().unwrap().queries.is_empty());
        assert!(h.data.lock().unwrap().trace.is_empty());
        let mappings: usize = h
            .store
            .db
            .query_row("SELECT count(*) FROM mappings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mappings, 0);
        let keys = h.store.unlocked().unwrap().clone();
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        assert_eq!(reopened.client_state().unwrap().listings[0], edited);
        reopened.unlock_identity().unwrap();
        reopened
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        assert!(reopened.client_state().unwrap().changes.is_empty());
        let mut next = edited.clone();
        next.title = "Second reviewed title".into();
        let change = reopened.edit_listing(next).unwrap().changes.remove(0);
        assert!(change.demo);
        assert_eq!(change.kind, "update");
        assert_eq!(
            change
                .fields
                .iter()
                .map(|field| field.field.as_str())
                .collect::<Vec<_>>(),
            vec!["title"]
        );
        reopened.activate(Keys::generate(), false).unwrap();
        let change = reopened.edit_listing(edited).unwrap().changes.remove(0);
        assert!(!change.demo, "designation must be account scoped");
        reopened.activate(keys, true).unwrap();
        assert!(reopened.client_state().unwrap().changes[0].demo);
    }
    #[test]
    fn demo_legacy_source_seeds_durable_mode_and_invalidates_old_approval() {
        let mut h = Harness::new();
        h.ready();
        let item = listing("legacy-demo");
        let mut saved = h
            .store
            .build_draft(item.clone(), None, Some(item), vec![], false)
            .unwrap();
        let old_revision = saved.change.revision.clone();
        saved.source.as_mut().unwrap().source_url =
            Some("https://demo.screenestate.com/en/home".into());
        h.store.save_draft(&saved).unwrap();
        let response = h.store.publish_changes_with_progress(
            vec![Approval {
                id: saved.change.id.clone(),
                revision: old_revision.clone(),
            }],
            |_| {},
        );
        assert_eq!(response.summary.held, 1);
        assert_eq!(response.summary.processed, 0);
        assert!(h.store.demo_snapshot(&saved.change.id).unwrap().is_none());
        let change = h.store.client_state().unwrap().changes.remove(0);
        assert!(change.demo);
        assert_ne!(change.revision, old_revision);
        h.approve(&change.id);
        assert!(h.data.lock().unwrap().sent.is_empty());
        assert!(h.store.baseline(&change.id).unwrap().is_none());
        // A demo URL supplied only in an editable listing does not seed designation.
        let mut editable = listing("editable-only");
        editable.source_url = Some("https://demo.screenestate.com/".into());
        assert!(!h.store.edit_listing(editable).unwrap().changes[0].demo);
    }
    #[test]
    fn demo_and_real_interleaved_outcomes_keep_approval_indexes() {
        for fail_last in [false, true] {
            let mut h = Harness::new();
            h.ready();
            h.store
                .ingest_scan(crate::scrape::Scan {
                    demo: true,
                    listings: vec![listing("demo-a"), listing("demo-b")],
                    ..Default::default()
                })
                .unwrap();
            for id in ["real-a", "real-b"] {
                let mut item = listing(id);
                item.title = id.into();
                h.store.edit_listing(item).unwrap();
            }
            let approvals = ["demo-a", "real-a", "demo-b", "real-b"]
                .into_iter()
                .map(|id| {
                    let change = h.store.draft(id).unwrap().unwrap().change;
                    Approval {
                        id: change.id,
                        revision: change.revision,
                    }
                })
                .collect();
            h.data.lock().unwrap().queries.clear();
            let data = h.data.clone();
            let response = h
                .store
                .publish_changes_with_progress(approvals, |progress| {
                    if fail_last
                        && progress.message == "Publishing listing and images"
                        && progress.current_title.as_deref() == Some("real-b")
                    {
                        data.lock().unwrap().uncertain = true;
                    }
                });
            let summary = response.summary;
            assert_eq!(
                summary.phase,
                if fail_last {
                    PublishPhase::Failed
                } else {
                    PublishPhase::Complete
                }
            );
            assert_eq!(summary.processed, 4);
            assert_eq!(summary.accepted, if fail_last { 1 } else { 2 });
            assert_eq!(
                summary
                    .outcomes
                    .iter()
                    .map(|outcome| outcome.status)
                    .collect::<Vec<_>>(),
                vec![
                    PublishStatus::Demo,
                    PublishStatus::Accepted,
                    PublishStatus::Demo,
                    if fail_last {
                        PublishStatus::Failed
                    } else {
                        PublishStatus::Accepted
                    }
                ]
            );
            for index in [0, 2] {
                assert_eq!(
                    summary.outcomes[index].id,
                    if index == 0 { "demo-a" } else { "demo-b" }
                );
                assert!(summary.outcomes[index].event_id.is_none());
                assert!(summary.outcomes[index].error.is_none());
            }
            for index in [1, 3] {
                assert_eq!(
                    summary.outcomes[index].event_id.as_ref(),
                    Some(&summary.outcomes[index].id)
                );
            }
            let data = h.data.lock().unwrap();
            assert_eq!(
                data.sent
                    .iter()
                    .map(|event| nostr::parse(event).unwrap().id)
                    .collect::<Vec<_>>(),
                vec!["real-a", "real-b"]
            );
            assert!(data.sent.iter().all(|event| event.verify().is_ok()));
            assert!(data.queries.iter().all(
                |filter| filter["#d"] != json!(["demo-a"]) && filter["#d"] != json!(["demo-b"])
            ));
        }
    }
    #[test]
    fn demo_whole_batch_validation_precedes_every_simulation() {
        for stale_index in [0, 1] {
            let mut h = Harness::new();
            h.ready();
            h.store
                .ingest_scan(crate::scrape::Scan {
                    demo: true,
                    listings: vec![listing("demo")],
                    ..Default::default()
                })
                .unwrap();
            h.store.edit_listing(listing("real")).unwrap();
            let mut approvals: Vec<_> = ["demo", "real"]
                .into_iter()
                .map(|id| {
                    let change = h.store.draft(id).unwrap().unwrap().change;
                    Approval {
                        id: change.id,
                        revision: change.revision,
                    }
                })
                .collect();
            approvals[stale_index].revision = "obsolete".into();
            let response = h.store.publish_changes_with_progress(approvals, |_| {});
            assert_eq!(response.summary.phase, PublishPhase::Failed);
            assert_eq!(response.summary.processed, 0);
            assert_eq!(response.summary.held, 1);
            assert!(h.store.demo_snapshot("demo").unwrap().is_none());
            assert!(h.store.draft("demo").unwrap().is_some());
            assert!(h.data.lock().unwrap().trace.is_empty());
        }
        let mut h = Harness::new();
        h.ready();
        h.store.edit_listing(listing("source-alias")).unwrap();
        let mut source = listing("source-alias");
        source.source_url = Some("https://demo.screenestate.com/en/home".into());
        let target = h
            .store
            .build_draft(listing("demo-target"), None, Some(source), vec![], false)
            .unwrap();
        h.store.save_draft(&target).unwrap();
        // Reproduce a legacy target-only designation before its source alias was seeded.
        h.store
            .db
            .execute(
                "DELETE FROM demo_listings WHERE pubkey=?1 AND id='source-alias'",
                [h.store.public().unwrap()],
            )
            .unwrap();
        let outbox = h.store.rows::<Pending>("outbox").unwrap().len();
        let approvals = ["source-alias", "demo-target"]
            .into_iter()
            .map(|id| {
                let change = h.store.draft(id).unwrap().unwrap().change;
                Approval {
                    id: change.id,
                    revision: change.revision,
                }
            })
            .collect();
        let response = h.store.publish_changes_with_progress(approvals, |_| {});
        assert_eq!(response.summary.phase, PublishPhase::Failed);
        assert_eq!(response.summary.processed, 0);
        assert_eq!(response.summary.outcomes[0].status, PublishStatus::Held);
        assert!(h.store.demo_snapshot("demo-target").unwrap().is_none());
        assert_eq!(h.store.rows::<Pending>("outbox").unwrap().len(), outbox);
        assert!(h.data.lock().unwrap().trace.is_empty());
    }
    #[test]
    fn demo_legacy_and_newly_restricted_jobs_never_send_or_upload_on_retry() {
        for legacy_source in [false, true] {
            for accepted in [false, true] {
                let mut h = Harness::new();
                h.ready();
                let item = listing("queued-demo");
                let event = nostr::sign(&item, None, h.store.unlocked().unwrap()).unwrap();
                let image = h.store.cache.test_image(vec![1, 2, 3]);
                let mut source = item.clone();
                let source_id = format!("{}-source", item.id);
                source.id = source_id.clone();
                if legacy_source {
                    source.source_url = Some("https://demo.screenestate.com/nl/home".into());
                }
                let job = Pending {
                    title: item.title.clone(),
                    target: h.store.settings.relay_url.clone(),
                    blossom: h.store.settings.blossom_url.clone(),
                    listing: Some(item.clone()),
                    profile: None,
                    source: Some(source),
                    images: vec![image],
                    done: HashSet::new(),
                    attempted: true,
                    accepted,
                    baseline_id: None,
                    revision: "legacy".into(),
                    status: if accepted { "pending-images" } else { "failed" }.into(),
                    error: None,
                };
                h.store.queue(&event, &item.id, &job).unwrap();
                if !legacy_source {
                    h.store
                        .ingest_scan(crate::scrape::Scan {
                            demo: true,
                            listings: vec![item.clone()],
                            ..Default::default()
                        })
                        .unwrap();
                }
                h.data.lock().unwrap().queries.clear();
                for _ in 0..2 {
                    let state = h.store.retry_deliveries(vec![event.id.to_hex()]).unwrap();
                    let delivery = state
                        .deliveries
                        .iter()
                        .find(|delivery| delivery.id == event.id.to_hex())
                        .unwrap();
                    assert_eq!(delivery.status, "rejected");
                    assert!(delivery
                        .error
                        .as_ref()
                        .unwrap()
                        .contains("Demo listing delivery blocked"));
                }
                let (raw, value): (String, String) = h
                    .store
                    .db
                    .query_row(
                        "SELECT raw,value FROM outbox WHERE id=?1",
                        [event.id.to_hex()],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .unwrap();
                assert_eq!(raw, event.as_json());
                let rejected: Pending = serde_json::from_str(&value).unwrap();
                assert!(rejected.done.is_empty());
                assert_eq!(
                    rejected.accepted, accepted,
                    "historical acceptance is not rewritten"
                );
                assert!(h.data.lock().unwrap().queries.is_empty());
                assert!(h.data.lock().unwrap().trace.is_empty());
                assert!(h.store.baseline(&item.id).unwrap().is_none());
                assert!(h.store.is_demo(&source_id).unwrap());
            }
        }
    }
    #[test]
    fn demo_reference_collision_stays_separate_and_completed_alias_rescan_is_a_noop() {
        let mut h = Harness::new();
        h.ready();
        let real = h.seed("real-d");
        let mut source = listing("demo-d");
        source.reference = Some("real-d".into());
        let translations = vec![vec![
            "vastgoed-i18n".into(),
            "fr".into(),
            "Maison".into(),
            "".into(),
            "Description complete".into(),
        ]];
        h.store
            .ingest_scan(crate::scrape::Scan {
                demo: true,
                listings: vec![source.clone()],
                translations: BTreeMap::from([(source.id.clone(), translations.clone())]),
                source_aliases: BTreeMap::from([(source.id.clone(), vec!["demo-route".into()])]),
                ..Default::default()
            })
            .unwrap();
        let change = h.store.client_state().unwrap().changes.remove(0);
        assert_eq!(change.id, "demo-d");
        assert!(change.demo);
        assert!(!h.store.is_demo("real-d").unwrap());
        h.approve(&change.id);
        source.id = "demo-new-reference-id".into();
        h.store
            .ingest_scan(crate::scrape::Scan {
                demo: true,
                listings: vec![source.clone()],
                translations: BTreeMap::from([(source.id.clone(), translations)]),
                source_aliases: BTreeMap::from([(
                    source.id.clone(),
                    vec!["demo-route".into(), "demo-new-route".into()],
                )]),
                ..Default::default()
            })
            .unwrap();
        assert!(h.store.client_state().unwrap().changes.is_empty());
        source.id = "demo-third-reference-id".into();
        h.store
            .ingest_scan(crate::scrape::Scan {
                demo: true,
                listings: vec![source.clone()],
                source_aliases: BTreeMap::from([(
                    source.id.clone(),
                    vec!["demo-new-route".into()],
                )]),
                ..Default::default()
            })
            .unwrap();
        assert!(h.store.client_state().unwrap().changes.is_empty());
        assert_eq!(
            h.store.baseline("real-d").unwrap().unwrap().as_json(),
            real.as_json()
        );
        assert!(h.store.baseline("demo-d").unwrap().is_none());
        // An exact existing ID can be restricted without replacing its genuine baseline.
        let mut exact = nostr::parse(&real).unwrap();
        exact.title = "Simulated update of a genuine listing".into();
        h.store
            .ingest_scan(crate::scrape::Scan {
                demo: true,
                listings: vec![exact],
                ..Default::default()
            })
            .unwrap();
        h.approve("real-d");
        assert_eq!(
            h.store.baseline("real-d").unwrap().unwrap().as_json(),
            real.as_json()
        );
        assert_eq!(
            h.store
                .client_state()
                .unwrap()
                .listings
                .iter()
                .find(|listing| listing.id == "real-d")
                .unwrap()
                .title,
            "Simulated update of a genuine listing"
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn demo_completed_snapshots_do_not_freeze_future_signed_baselines() {
        for rescan in [false, true] {
            let mut h = Harness::new();
            h.ready();
            let original = h.seed("demo-with-baseline");
            let mut source = nostr::parse(&original).unwrap();
            source.title = "First simulation".into();
            h.store
                .ingest_scan(crate::scrape::Scan {
                    demo: true,
                    listings: vec![source],
                    ..Default::default()
                })
                .unwrap();
            h.approve("demo-with-baseline");
            let mut remote = nostr::parse(&original).unwrap();
            remote.title = "New genuine relay revision".into();
            let remote =
                nostr::sign(&remote, Some(&original), h.store.unlocked().unwrap()).unwrap();
            h.store.save_event(&remote).unwrap();
            h.data.lock().unwrap().events.push(remote.clone());
            let mut edit = h.store.client_state().unwrap().listings.remove(0);
            assert_eq!(edit.title, "First simulation");
            assert_eq!(edit.event_id, Some(remote.id.to_hex()));
            edit.title = "Next simulation".into();
            if rescan {
                h.store
                    .ingest_scan(crate::scrape::Scan {
                        demo: true,
                        listings: vec![edit],
                        ..Default::default()
                    })
                    .unwrap();
            } else {
                h.store.edit_listing(edit).unwrap();
            }
            let draft = h.store.draft("demo-with-baseline").unwrap().unwrap();
            assert!(draft.change.demo);
            assert!(draft.change.can_publish, "{:?}", draft.change.issues);
            assert_eq!(draft.baseline.unwrap().as_json(), remote.as_json());
            h.approve("demo-with-baseline");
            assert_eq!(
                h.store
                    .baseline("demo-with-baseline")
                    .unwrap()
                    .unwrap()
                    .as_json(),
                remote.as_json()
            );
            assert_eq!(
                h.store.client_state().unwrap().listings[0].title,
                "Next simulation"
            );
            assert!(h.data.lock().unwrap().sent.is_empty());
        }
    }
    #[test]
    fn demo_ambiguous_aliases_do_not_restrict_unrelated_real_candidates() {
        let mut h = Harness::new();
        h.ready();
        for id in ["real-a", "real-b"] {
            h.store.edit_listing(listing(id)).unwrap();
        }
        h.store
            .ingest_scan(crate::scrape::Scan {
                demo: true,
                listings: vec![listing("ambiguous-demo")],
                source_aliases: BTreeMap::from([(
                    "ambiguous-demo".into(),
                    vec!["real-a".into(), "real-b".into()],
                )]),
                ..Default::default()
            })
            .unwrap();
        let state = h.store.client_state().unwrap();
        let demo = state
            .changes
            .iter()
            .find(|change| change.id == "ambiguous-demo")
            .unwrap();
        assert!(demo.demo);
        assert!(!demo.can_publish);
        for id in ["real-a", "real-b"] {
            assert!(!h.store.is_demo(id).unwrap());
            assert!(
                !state
                    .changes
                    .iter()
                    .find(|change| change.id == id)
                    .unwrap()
                    .demo
            );
        }
    }
    #[test]
    fn demo_completion_requires_commit_and_mixed_queue_failure_keeps_completed_outcomes() {
        let mut h = Harness::new();
        h.ready();
        h.store
            .ingest_scan(crate::scrape::Scan {
                demo: true,
                listings: vec![listing("demo-a"), listing("demo-b")],
                ..Default::default()
            })
            .unwrap();
        h.store.db.execute_batch("CREATE TRIGGER fail_demo_delete BEFORE DELETE ON drafts BEGIN SELECT RAISE(ABORT,'test local failure'); END;").unwrap();
        let change = h.store.draft("demo-a").unwrap().unwrap().change;
        let response = h.store.publish_changes_with_progress(
            vec![Approval {
                id: change.id,
                revision: change.revision,
            }],
            |_| {},
        );
        assert_eq!(response.summary.phase, PublishPhase::Failed);
        assert_eq!(response.summary.processed, 0);
        assert_ne!(response.summary.outcomes[0].status, PublishStatus::Demo);
        assert!(h.store.demo_snapshot("demo-a").unwrap().is_none());
        assert!(h.store.draft("demo-a").unwrap().is_some());
        h.store.db.execute_batch("DROP TRIGGER fail_demo_delete; CREATE TRIGGER fail_real_queue BEFORE INSERT ON outbox BEGIN SELECT RAISE(ABORT,'test queue failure'); END;").unwrap();
        h.store.edit_listing(listing("real")).unwrap();
        let approvals = ["demo-a", "real", "demo-b"]
            .into_iter()
            .map(|id| {
                let change = h.store.draft(id).unwrap().unwrap().change;
                Approval {
                    id: change.id,
                    revision: change.revision,
                }
            })
            .collect();
        let response = h.store.publish_changes_with_progress(approvals, |_| {});
        assert_eq!(response.summary.phase, PublishPhase::Failed);
        assert_eq!(response.summary.processed, 2);
        assert_eq!(
            response
                .summary
                .outcomes
                .iter()
                .map(|outcome| outcome.status)
                .collect::<Vec<_>>(),
            vec![
                PublishStatus::Demo,
                PublishStatus::Failed,
                PublishStatus::Demo
            ]
        );
        assert!(h.store.demo_snapshot("demo-a").unwrap().is_some());
        assert!(h.store.demo_snapshot("demo-b").unwrap().is_some());
        assert!(h.data.lock().unwrap().trace.is_empty());
    }
    #[test]
    fn rescans_hold_saved_drafts_on_their_original_baseline_after_a_remote_edit() {
        for manual in [false, true] {
            for alias in [false, true] {
                let mut h = Harness::new();
                h.ready();
                let baseline = h.seed("stable-d");
                let mut source = listing("stable-d");
                source
                    .facts
                    .insert("bedrooms".into(), Fact::One("2".into()));
                h.store
                    .ingest_scan(crate::scrape::Scan {
                        listings: vec![source.clone()],
                        ..Default::default()
                    })
                    .unwrap();
                if manual {
                    let mut edited = h.store.draft("stable-d").unwrap().unwrap().change.draft;
                    edited
                        .facts
                        .insert("bedrooms".into(), Fact::One("4".into()));
                    h.store.edit_listing(edited).unwrap();
                }
                let original = h.store.draft("stable-d").unwrap().unwrap().change;
                assert!(original.can_publish);
                let mut remote = nostr::parse(&baseline).unwrap();
                remote.title = "Concurrent remote title".into();
                let remote =
                    nostr::sign(&remote, Some(&baseline), h.store.unlocked().unwrap()).unwrap();
                h.data.lock().unwrap().events.push(remote.clone());
                h.store.load_listings().unwrap();
                if alias {
                    source.id = "new-reference-id".into();
                }
                let outbox = h.store.rows::<Pending>("outbox").unwrap().len();
                for _ in 0..2 {
                    h.store
                        .ingest_scan(crate::scrape::Scan {
                            listings: vec![source.clone()],
                            source_aliases: if alias {
                                BTreeMap::from([(source.id.clone(), vec!["stable-d".into()])])
                            } else {
                                BTreeMap::new()
                            },
                            ..Default::default()
                        })
                        .unwrap();
                    let draft = h.store.draft("stable-d").unwrap().unwrap();
                    assert_eq!(
                        draft.baseline.as_ref().map(|event| event.id),
                        Some(baseline.id)
                    );
                    assert_eq!(draft.change.draft.event_id, Some(baseline.id.to_hex()));
                    assert_eq!(draft.change.draft.title, original.draft.title);
                    assert_eq!(
                        draft.change.draft.facts.get("bedrooms"),
                        original.draft.facts.get("bedrooms")
                    );
                    assert!(!draft
                        .change
                        .fields
                        .iter()
                        .any(|field| field.field == "title"));
                    assert!(!draft.change.can_publish);
                    assert!(draft
                        .change
                        .issues
                        .iter()
                        .any(|issue| issue.contains("Discard the draft")
                            && issue.contains("reapply your edits")));
                    assert_eq!(h.store.client_state().unwrap().listings.len(), 1);
                    for revision in [&original.revision, &draft.change.revision] {
                        assert!(h
                            .store
                            .publish_changes(vec![Approval {
                                id: "stable-d".into(),
                                revision: revision.clone()
                            }])
                            .is_err());
                    }
                    // A normal editor save cannot acknowledge or silently rebase this conflict.
                    let state = h.store.edit_listing(draft.change.draft).unwrap();
                    assert!(!state.changes[0].can_publish);
                }
                assert_eq!(h.store.baseline("stable-d").unwrap().unwrap().id, remote.id);
                assert_eq!(h.store.rows::<Pending>("outbox").unwrap().len(), outbox);
                assert!(h.data.lock().unwrap().sent.is_empty());
                let state = h.store.discard_changes(vec!["stable-d".into()]).unwrap();
                assert_eq!(state.listings[0].title, "Concurrent remote title");
                let mut reconciled = state.listings[0].clone();
                reconciled
                    .facts
                    .insert("bedrooms".into(), Fact::One("4".into()));
                let state = h.store.edit_listing(reconciled).unwrap();
                assert!(state.changes[0].can_publish);
                assert!(!state.changes[0]
                    .fields
                    .iter()
                    .any(|field| field.field == "title"));
                assert_eq!(state.changes[0].draft.event_id, Some(remote.id.to_hex()));
                assert!(h.data.lock().unwrap().sent.is_empty());
            }
        }
    }
    #[test]
    fn missing_ai_support_removes_only_untouched_ai_facts_from_private_automatic_drafts() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("old-url-id");
        source
            .facts
            .insert("bedrooms".into(), Fact::One("3".into()));
        source
            .facts
            .insert("bathrooms".into(), Fact::One("2".into()));
        source.warnings.push(
            "Local AI suggestion: bedrooms=3; source: Three bedrooms beside the garden.".into(),
        );
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source.clone()],
                ..Default::default()
            })
            .unwrap();
        let old_revision = h.store.draft(&source.id).unwrap().unwrap().change.revision;
        source.id = "new-reference-id".into();
        source.facts.remove("bedrooms");
        source.facts.remove("bathrooms");
        source.warnings.clear();
        for _ in 0..3 {
            h.store
                .ingest_scan(crate::scrape::Scan {
                    listings: vec![source.clone()],
                    source_aliases: BTreeMap::from([(
                        source.id.clone(),
                        vec!["old-url-id".into()],
                    )]),
                    ..Default::default()
                })
                .unwrap();
            let draft = h.store.draft("old-url-id").unwrap().unwrap();
            assert!(!draft.manual);
            assert!(draft.baseline.is_none());
            assert!(!draft.change.draft.facts.contains_key("bedrooms"));
            assert_eq!(
                draft
                    .change
                    .draft
                    .facts
                    .get("bathrooms")
                    .and_then(Fact::scalar),
                Some("2")
            );
            assert!(!draft
                .change
                .draft
                .warnings
                .iter()
                .any(|warning| warning.contains("AI suggestion: bedrooms=")));
            assert!(!draft.source.unwrap().facts.contains_key("bedrooms"));
            assert_ne!(draft.change.revision, old_revision);
            assert!(draft.change.can_publish);
            assert_eq!(h.store.client_state().unwrap().listings.len(), 1);
        }
        assert!(h
            .store
            .publish_changes(vec![Approval {
                id: "old-url-id".into(),
                revision: old_revision
            }])
            .is_err());
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn stale_ai_in_manual_drafts_preserves_edits_and_offers_a_field_review_route() {
        for edited_value in [Some("3"), Some("4"), None] {
            let mut h = Harness::new();
            h.ready();
            let mut source = listing("old-url-id");
            source
                .facts
                .insert("bedrooms".into(), Fact::One("3".into()));
            let provenance =
                "Local AI suggestion: bedrooms=3; source: Three bedrooms beside the garden.";
            source.warnings.push(provenance.into());
            h.store
                .ingest_scan(crate::scrape::Scan {
                    listings: vec![source.clone()],
                    ..Default::default()
                })
                .unwrap();
            let mut edited = h.store.draft(&source.id).unwrap().unwrap().change.draft;
            edited.title = "Manual title".into();
            if let Some(value) = edited_value {
                edited
                    .facts
                    .insert("bedrooms".into(), Fact::One(value.into()));
            } else {
                edited.facts.remove("bedrooms");
            }
            h.store.edit_listing(edited).unwrap();
            source.id = "new-reference-id".into();
            source.facts.remove("bedrooms");
            source.warnings.clear();
            for _ in 0..2 {
                h.store
                    .ingest_scan(crate::scrape::Scan {
                        listings: vec![source.clone()],
                        source_aliases: BTreeMap::from([(
                            source.id.clone(),
                            vec!["old-url-id".into()],
                        )]),
                        ..Default::default()
                    })
                    .unwrap();
                let change = h.store.draft("old-url-id").unwrap().unwrap().change;
                assert_eq!(change.draft.title, "Manual title");
                assert_eq!(
                    change.draft.facts.get("bedrooms").and_then(Fact::scalar),
                    edited_value
                );
                assert_eq!(change.can_publish, edited_value != Some("3"));
                if edited_value == Some("3") {
                    assert!(change.draft.warnings.contains(&provenance.into()));
                    assert!(change
                        .issues
                        .iter()
                        .any(|issue| issue.contains("Unresolved bedrooms:")
                            && issue.contains("Replace or remove")));
                    assert!(h
                        .store
                        .publish_changes(vec![Approval {
                            id: change.id,
                            revision: change.revision
                        }])
                        .is_err());
                } else {
                    assert!(!change.draft.warnings.contains(&provenance.into()));
                    assert!(change
                        .draft
                        .warnings
                        .contains(&format!("Historical {provenance}")));
                }
            }
            let mut edited = h.store.draft("old-url-id").unwrap().unwrap().change.draft;
            edited.description.push_str("\nUnrelated edit");
            let change = h.store.edit_listing(edited).unwrap().changes.remove(0);
            assert_eq!(change.can_publish, edited_value != Some("3"));
            let mut corrected = change.draft;
            corrected
                .facts
                .insert("bedrooms".into(), Fact::One("5".into()));
            let change = h.store.edit_listing(corrected).unwrap().changes.remove(0);
            assert!(change.can_publish, "{:?}", change.issues);
            assert!(change
                .draft
                .warnings
                .contains(&format!("Historical {provenance}")));
            assert!(!change.draft.warnings.contains(&provenance.into()));
            assert!(h.data.lock().unwrap().sent.is_empty());
        }
    }
    #[test]
    fn matched_public_ai_facts_keep_the_signed_value_and_stale_provenance_until_reviewed() {
        let mut h = Harness::new();
        h.ready();
        h.seed("stable-d");
        let mut source = listing("stable-d");
        source.id = "old-url-id".into();
        source
            .facts
            .insert("bedrooms".into(), Fact::One("3".into()));
        let provenance =
            "Local AI suggestion: bedrooms=3; source: Three bedrooms beside the garden.";
        source.warnings.push(provenance.into());
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source.clone()],
                ..Default::default()
            })
            .unwrap();
        h.approve("stable-d");
        let baseline = h.store.baseline("stable-d").unwrap().unwrap();
        h.data.lock().unwrap().sent.clear();
        let outbox = h.store.rows::<Pending>("outbox").unwrap().len();
        source.id = "new-reference-id".into();
        source.facts.remove("bedrooms");
        source.warnings.clear();
        for iteration in 0..3 {
            h.store
                .ingest_scan(crate::scrape::Scan {
                    listings: vec![source.clone()],
                    source_aliases: BTreeMap::from([(
                        source.id.clone(),
                        vec!["old-url-id".into()],
                    )]),
                    ..Default::default()
                })
                .unwrap();
            let draft = h.store.draft("stable-d").unwrap().unwrap();
            assert_eq!(
                draft.baseline.as_ref().map(|event| event.id),
                Some(baseline.id)
            );
            assert_eq!(
                draft
                    .change
                    .draft
                    .facts
                    .get("bedrooms")
                    .and_then(Fact::scalar),
                Some("3")
            );
            assert!(!draft.source.unwrap().facts.contains_key("bedrooms"));
            assert!(draft.change.draft.warnings.contains(&provenance.into()));
            assert!(draft.change.fields.is_empty());
            assert!(!draft.change.can_publish);
            assert!(h
                .store
                .publish_changes(vec![Approval {
                    id: draft.change.id,
                    revision: draft.change.revision
                }])
                .is_err());
            let state = h.store.edit_listing(draft.change.draft).unwrap();
            assert_eq!(
                state.changes.len(),
                1,
                "A zero-diff editor save must not discard the AI hold"
            );
            assert!(!state.changes[0].can_publish);
            assert_eq!(state.listings.len(), 1);
            if iteration == 1 {
                // Discarding and reimporting also recovers provenance from the accepted mapping.
                h.store.discard_changes(vec!["stable-d".into()]).unwrap();
            }
        }
        assert_eq!(
            h.store.baseline("stable-d").unwrap().unwrap().as_json(),
            baseline.as_json()
        );
        let mut corrected = h.store.draft("stable-d").unwrap().unwrap().change.draft;
        corrected
            .facts
            .insert("bedrooms".into(), Fact::One("4".into()));
        let state = h.store.edit_listing(corrected).unwrap();
        assert!(
            state.changes[0].can_publish,
            "{:?}",
            state.changes[0].issues
        );
        assert!(state.changes[0]
            .draft
            .warnings
            .contains(&format!("Historical {provenance}")));
        assert_eq!(h.store.rows::<Pending>("outbox").unwrap().len(), outbox);
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn fresh_source_support_clears_a_stale_ai_hold_without_losing_public_fields() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("stable-d");
        source
            .facts
            .insert("bedrooms".into(), Fact::One("3".into()));
        source.warnings.push(
            "Local AI suggestion: bedrooms=3; source: Three bedrooms beside the garden.".into(),
        );
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source.clone()],
                ..Default::default()
            })
            .unwrap();
        h.approve("stable-d");
        h.data.lock().unwrap().sent.clear();
        let mut missing = source.clone();
        missing.facts.remove("bedrooms");
        missing.warnings.clear();
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![missing],
                ..Default::default()
            })
            .unwrap();
        assert!(
            !h.store
                .draft("stable-d")
                .unwrap()
                .unwrap()
                .change
                .can_publish
        );
        source.warnings.clear(); // The current deterministic extraction now supports this field.
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        let state = h.store.client_state().unwrap();
        assert!(state.changes.is_empty());
        assert_eq!(
            state.listings[0]
                .facts
                .get("bedrooms")
                .and_then(Fact::scalar),
            Some("3")
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn missing_ai_recurrence_preserves_public_price_and_unrelated_edits_do_not_clear_its_hold() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("rental");
        source
            .facts
            .insert("transaction".into(), Fact::One("rent".into()));
        source.price.as_mut().unwrap().frequency = Some("month".into());
        let provenance = "Local AI suggestion: price_frequency=month; source: Monthly rent.";
        source.warnings.push(provenance.into());
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source.clone()],
                ..Default::default()
            })
            .unwrap();
        h.approve("rental");
        let baseline = h.store.baseline("rental").unwrap().unwrap();
        h.data.lock().unwrap().sent.clear();
        source.price.as_mut().unwrap().frequency = None;
        source.warnings.clear();
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        let change = h.store.draft("rental").unwrap().unwrap().change;
        assert!(change.fields.is_empty());
        assert!(!change.can_publish);
        assert_eq!(
            change.draft.price.as_ref().unwrap().frequency.as_deref(),
            Some("month")
        );
        assert!(change.draft.warnings.contains(&provenance.into()));
        let mut edited = change.draft;
        edited.price.as_mut().unwrap().amount = "250100.25".into();
        let change = h.store.edit_listing(edited).unwrap().changes.remove(0);
        assert!(
            !change.can_publish,
            "Changing only the amount does not review the missing recurrence evidence"
        );
        let mut edited = change.draft;
        edited.price.as_mut().unwrap().frequency = Some("week".into());
        let change = h.store.edit_listing(edited).unwrap().changes.remove(0);
        assert!(change.can_publish, "{:?}", change.issues);
        assert!(change
            .draft
            .warnings
            .contains(&format!("Historical {provenance}")));
        let mut edited = change.draft;
        edited
            .facts
            .insert("transaction".into(), Fact::One("sale".into()));
        edited.price.as_mut().unwrap().frequency = None;
        let change = h.store.edit_listing(edited).unwrap().changes.remove(0);
        assert!(change.can_publish, "{:?}", change.issues);
        assert!(
            change.draft.price.as_ref().unwrap().frequency.is_none(),
            "Explicit user removals must not be restored as missing source values"
        );
        assert_eq!(
            h.store.baseline("rental").unwrap().unwrap().as_json(),
            baseline.as_json()
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn exact_source_aliases_keep_old_private_draft_ids_and_manual_edits_without_duplicates() {
        for manual in [false, true] {
            let mut h = Harness::new();
            h.ready();
            let mut original = listing("old-url-hash");
            original.reference = None;
            original.facts.remove("reference");
            original
                .facts
                .insert("bedrooms".into(), Fact::One("2".into()));
            original.summary = Some("Keep missing source summary".into());
            original.source_url = Some("https://agency.be/property".into());
            h.store
                .ingest_scan(crate::scrape::Scan {
                    listings: vec![original.clone()],
                    ..Default::default()
                })
                .unwrap();
            if manual {
                original.title = "User title, not the extracted title".into();
                original.description.clear();
                original
                    .facts
                    .insert("bedrooms".into(), Fact::One("4".into()));
                original.facts.remove("country");
                h.store.edit_listing(original.clone()).unwrap();
            }
            let mut source = listing("new-reference-hash");
            source.title = "New source title".into();
            source
                .facts
                .insert("bedrooms".into(), Fact::One("6".into()));
            source.summary = None;
            source.source_url = original.source_url.clone();
            source
                .warnings
                .push("Unresolved source evidence: confirm property facts".into());
            for _ in 0..2 {
                h.store
                    .ingest_scan(crate::scrape::Scan {
                        listings: vec![source.clone()],
                        source_aliases: BTreeMap::from([(
                            source.id.clone(),
                            vec![original.id.clone()],
                        )]),
                        ..Default::default()
                    })
                    .unwrap();
                let state = h.store.client_state().unwrap();
                assert_eq!(state.listings.len(), 1);
                assert_eq!(state.changes.len(), 1);
                assert_eq!(state.changes[0].id, original.id);
                assert_eq!(state.changes[0].draft.summary, original.summary);
                assert_eq!(state.changes[0].draft.reference, source.reference);
                assert_eq!(
                    state.changes[0]
                        .draft
                        .facts
                        .get("bedrooms")
                        .and_then(Fact::scalar),
                    Some(if manual { "4" } else { "6" })
                );
                if manual {
                    assert!(state.changes[0].draft.description.is_empty());
                    assert!(!state.changes[0].draft.facts.contains_key("country"));
                }
                assert_eq!(
                    state.changes[0].draft.title,
                    if manual {
                        &original.title
                    } else {
                        &source.title
                    }
                    .as_str()
                );
                assert_eq!(state.changes[0].can_publish, !manual);
                assert!(h.store.draft(&source.id).unwrap().is_none());
                assert_eq!(
                    h.store
                        .draft(&original.id)
                        .unwrap()
                        .unwrap()
                        .source
                        .unwrap()
                        .id,
                    source.id
                );
            }
            assert!(h.data.lock().unwrap().sent.is_empty());
        }
    }
    #[test]
    fn accepted_alias_mapping_keeps_the_signed_d_and_refreshes_holds_on_unchanged_fields() {
        let mut h = Harness::new();
        h.ready();
        let mut old = listing("url-derived-id");
        old.reference = None;
        old.facts.remove("reference");
        old.summary = Some("Existing summary".into());
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![old.clone()],
                ..Default::default()
            })
            .unwrap();
        h.approve(&old.id);
        let mut source = old.clone();
        source.id = "reference-derived-id".into();
        source.title = "Updated website title".into();
        source.reference = Some("PUBLIC-REF".into());
        source
            .facts
            .insert("reference".into(), Fact::One("PUBLIC-REF".into()));
        source.summary = None;
        let ingest = |store: &Store, source: Listing, aliases: bool| {
            store
                .ingest_scan(crate::scrape::Scan {
                    source_aliases: if aliases {
                        BTreeMap::from([(source.id.clone(), vec![old.id.clone()])])
                    } else {
                        BTreeMap::new()
                    },
                    listings: vec![source],
                    ..Default::default()
                })
                .unwrap();
        };
        ingest(&h.store, source.clone(), true);
        let state = h.store.client_state().unwrap();
        assert_eq!(state.listings.len(), 1);
        assert_eq!(state.changes[0].id, old.id);
        assert_eq!(state.changes[0].draft.summary, old.summary);
        h.approve(&old.id);
        assert!(h.store.client_state().unwrap().changes.is_empty());
        source
            .warnings
            .push("Conflicting source values: country".into());
        ingest(&h.store, source.clone(), false);
        let state = h.store.client_state().unwrap();
        assert_eq!(state.listings.len(), 1);
        assert_eq!(state.changes[0].id, old.id);
        assert!(state.changes[0].fields.is_empty());
        assert!(!state.changes[0].can_publish);
        assert!(state.changes[0]
            .issues
            .iter()
            .any(|issue| issue.contains("Conflicting source")));
        source.warnings.clear();
        ingest(&h.store, source.clone(), false);
        assert!(h.store.client_state().unwrap().changes.is_empty());
        let mut edited = nostr::parse(&h.store.baseline(&old.id).unwrap().unwrap()).unwrap();
        edited.title = "Later user edit".into();
        h.store.edit_listing(edited).unwrap();
        h.approve(&old.id);
        source.id = "another-reference-id".into();
        source.reference = Some("CORRECTED-REF".into());
        source
            .facts
            .insert("reference".into(), Fact::One("CORRECTED-REF".into()));
        ingest(&h.store, source, true);
        let state = h.store.client_state().unwrap();
        assert_eq!(state.listings.len(), 1);
        assert_eq!(state.changes[0].id, old.id);
        assert_eq!(state.changes[0].draft.title, "Later user edit");
    }
    #[test]
    fn aliases_never_choose_between_multiple_candidates_or_assign_two_sources_to_one_d() {
        for multiple_candidates in [false, true] {
            let mut h = Harness::new();
            h.ready();
            h.store.edit_listing(listing("old-a")).unwrap();
            if multiple_candidates {
                h.store.edit_listing(listing("old-b")).unwrap();
            }
            let first = listing("new-a");
            let second = listing("new-b");
            h.store
                .ingest_scan(crate::scrape::Scan {
                    source_aliases: BTreeMap::from([
                        (
                            first.id.clone(),
                            if multiple_candidates {
                                vec!["old-a".into(), "old-b".into()]
                            } else {
                                vec!["old-a".into()]
                            },
                        ),
                        (second.id.clone(), vec!["old-a".into()]),
                    ]),
                    listings: vec![first, second],
                    ..Default::default()
                })
                .unwrap();
            let state = h.store.client_state().unwrap();
            assert!(state.changes.iter().all(|change| !change.can_publish));
            assert_eq!(
                h.store.draft("old-a").unwrap().unwrap().change.draft.title,
                listing("old-a").title
            );
            assert!(state.changes.iter().all(|change| change
                .issues
                .iter()
                .any(|issue| issue.contains("ambiguous"))));
        }
    }
    #[test]
    fn rendition_previews_use_exact_exposed_urls_persist_per_account_and_keep_original_gallery() {
        let mut h = Harness::new();
        h.ready();
        let keys = h.store.unlocked().unwrap().clone();
        let mut source = listing("cover");
        source.images = vec![
            "https://photos.agency.be/original.jpg?signature=ORIGINAL".into(),
            "https://photos.agency.be/gallery.jpg".into(),
        ];
        let original = source.images[0].clone();
        let rendition = "https://cdn.agency.be/exact-small.jpg?signature=RENDITION";
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source.clone()],
                preview_sources: BTreeMap::from([
                    (original.clone(), rendition.into()),
                    (
                        source.images[1].clone(),
                        "https://cdn.agency.be/not-a-cover.jpg".into(),
                    ),
                    (
                        "https://agency.be/unrelated.jpg".into(),
                        "https://cdn.agency.be/unrelated.jpg".into(),
                    ),
                ]),
                ..Default::default()
            })
            .unwrap();
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let state = h
            .store
            .load_previews_using(vec![source.id.clone()], |url| {
                assert_eq!(url.as_str(), rendition);
                Ok(ScanFetch(BTreeMap::from([(
                    "/exact-small.jpg",
                    jpeg.get_ref().clone(),
                )])))
            })
            .unwrap();
        assert_eq!(state.listings[0].images, source.images);
        assert!(state.previews.contains_key(&source.id));
        assert!(state.preview_errors.is_empty());
        assert!(h.store.cache.cached_preview(&original).is_some());
        assert!(h.store.cache.cached_preview(rendition).is_none());
        assert!(!h
            .dir
            .path()
            .join("images")
            .join(format!(
                "source-{}.json",
                crate::media::hash(original.as_bytes())
            ))
            .exists());
        assert_eq!(
            h.store.preview_source(&source.images[1]).unwrap(),
            source.images[1]
        );
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        assert_eq!(reopened.preview_source(&original).unwrap(), rendition);
        assert_eq!(reopened.client_state().unwrap().previews, state.previews);
        reopened.logout().unwrap();
        reopened.create_identity().unwrap();
        assert_eq!(reopened.preview_source(&original).unwrap(), original);
        assert!(reopened
            .edit_listing(source.clone())
            .unwrap()
            .previews
            .is_empty());
        reopened.activate(keys, false).unwrap();
        let stale = reopened
            .prepare_preview_request(vec![source.id.clone()])
            .unwrap();
        // Unsafe rendition replacements are refused rather than used as image proxies.
        reopened
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                preview_sources: BTreeMap::from([(
                    original.clone(),
                    "https://127.0.0.1/unsafe.jpg".into(),
                )]),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(reopened.preview_source(&original).unwrap(), original);
        assert!(reopened
            .finish_preview_request(stale)
            .unwrap()
            .previews
            .is_empty());
    }
    #[test]
    fn preview_failures_are_actionable_sanitized_retryable_and_clear_on_source_replacement() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("cover");
        source.images = vec!["https://agency.be/cover.jpg".into()];
        source.source_url = Some("https://agency.be/property".into());
        h.store.edit_listing(source.clone()).unwrap();
        for (error, expected) in [
            (
                "robots.txt nsec1SECRET https://user:password@agency.be/?token=PRIVATE",
                "robots.txt",
            ),
            ("Image decode failed PRIVATE", "decoded"),
            ("DNS failed PRIVATE", "downloaded safely"),
        ] {
            let state = h
                .store
                .load_previews_using(vec![source.id.clone()], |_| -> Result<ScanFetch> {
                    Err(fail(error))
                })
                .unwrap();
            assert!(state.previews.is_empty());
            assert!(state.preview_errors[&source.id].contains(expected));
            assert!(!serde_json::to_string(&state.preview_errors)
                .unwrap()
                .contains("PRIVATE"));
            assert!(!serde_json::to_string(&state.preview_errors)
                .unwrap()
                .contains("nsec"));
            assert_eq!(
                h.store.client_state().unwrap().preview_errors,
                state.preview_errors
            );
        }
        source.source_url = Some("https://agency.be/replaced-property".into());
        assert!(h
            .store
            .edit_listing(source.clone())
            .unwrap()
            .preview_errors
            .is_empty());
        h.store
            .load_previews_using(vec![source.id.clone()], |_| -> Result<ScanFetch> {
                Err(fail("robots.txt"))
            })
            .unwrap();
        source.images[0] = "https://agency.be/replacement.jpg".into();
        assert!(h
            .store
            .edit_listing(source.clone())
            .unwrap()
            .preview_errors
            .is_empty());
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let request = h
            .store
            .prepare_preview_request(vec![source.id.clone()])
            .unwrap()
            .download(|_| {
                Ok(ScanFetch(BTreeMap::from([(
                    "/replacement.jpg",
                    jpeg.get_ref().clone(),
                )])))
            });
        // Force a local cache failure after a successful network/decode attempt.
        std::fs::create_dir(h.dir.path().join("images").join(format!(
            "thumb-{}.jpg",
            crate::media::hash(source.images[0].as_bytes())
        )))
        .unwrap();
        let state = h.store.finish_preview_request(request).unwrap();
        assert!(state.preview_errors[&source.id].contains("cached"));
        assert!(state.previews.is_empty());
        assert!(h.store.logout().unwrap().preview_errors.is_empty());
    }
    #[test]
    fn late_preview_results_cannot_restore_replaced_renditions_or_source_alias_errors() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("old-source");
        source.images = vec!["https://agency.be/original.jpg".into()];
        let original = source.images[0].clone();
        let small = "https://cdn.agency.be/small.jpg";
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source.clone()],
                preview_sources: BTreeMap::from([(original.clone(), small.into())]),
                ..Default::default()
            })
            .unwrap();
        let late_failure = h
            .store
            .prepare_preview_request(vec![source.id.clone()])
            .unwrap()
            .download(|_| -> Result<ScanFetch> { Err(fail("robots.txt")) });
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let late_success = h
            .store
            .prepare_preview_request(vec![source.id.clone()])
            .unwrap()
            .download(|_| {
                Ok(ScanFetch(BTreeMap::from([(
                    "/small.jpg",
                    jpeg.get_ref().clone(),
                )])))
            });
        let edited = h.store.client_state().unwrap().changes[0].draft.clone();
        h.store.edit_listing(edited).unwrap();
        let old_id = source.id.clone();
        source.id = "new-source-reference".into();
        h.store
            .ingest_scan(crate::scrape::Scan {
                source_aliases: BTreeMap::from([(source.id.clone(), vec![old_id.clone()])]),
                listings: vec![source],
                preview_sources: BTreeMap::from([(
                    original.clone(),
                    "https://cdn.agency.be/new-small.jpg".into(),
                )]),
                ..Default::default()
            })
            .unwrap();
        assert!(h
            .store
            .finish_preview_request(late_failure)
            .unwrap()
            .preview_errors
            .is_empty());
        assert!(h
            .store
            .finish_preview_request(late_success)
            .unwrap()
            .previews
            .is_empty());
        assert!(h.store.cache.cached_preview(&original).is_none());
        let failed = h
            .store
            .load_previews_using(vec![old_id.clone()], |_| -> Result<ScanFetch> {
                Err(fail("robots.txt"))
            })
            .unwrap();
        assert!(failed.preview_errors.contains_key(&old_id));
        let recovered = h
            .store
            .load_previews_using(vec![old_id.clone()], |url| {
                assert_eq!(url.path(), "/new-small.jpg");
                Ok(ScanFetch(BTreeMap::from([(
                    "/new-small.jpg",
                    jpeg.get_ref().clone(),
                )])))
            })
            .unwrap();
        assert!(recovered.previews.contains_key(&old_id));
        assert!(recovered.preview_errors.is_empty());
    }
    #[test]
    fn shared_scan_extracts_and_assists_before_ingestion_with_all_callbacks_unlocked() {
        let mut h = Harness::new();
        h.ready();
        let store = Mutex::new(h.store);
        let mut phases = Vec::new();
        let state = Store::scan_website_shared_using(
            &store,
            "https://agency.be/",
            &mut |progress| {
                assert!(
                    store.try_lock().is_ok(),
                    "Progress callbacks must never hold Store"
                );
                phases.push(progress.phase);
            },
            |scan, progress, callback| {
                assert!(store
                    .try_lock()
                    .unwrap()
                    .client_state()
                    .unwrap()
                    .scan
                    .is_none());
                assert!(!scan.listings.is_empty());
                scan.listings[0].summary = Some("Locally interpreted before ingestion".into());
                progress.interpretation_total = 1;
                progress.interpreted = 1;
                progress.emit(
                    ScanPhase::Interpreting,
                    None,
                    "Reviewing extracted source evidence",
                    callback,
                );
                Ok(())
            },
            |_| {
                assert!(store.try_lock().is_ok(), "Extraction must not hold Store");
                Ok(progress_fetch())
            },
            |_| -> Result<ScanFetch> {
                assert!(
                    store.try_lock().is_ok(),
                    "Thumbnail work must not hold Store"
                );
                let db = Connection::open(h.dir.path().join("client.sqlite3")).unwrap();
                db.execute(
                    "INSERT OR REPLACE INTO config VALUES('transaction-probe','ok')",
                    [],
                )
                .unwrap();
                Err(fail("robots.txt private network failure"))
            },
        )
        .unwrap();
        assert_eq!(
            state.changes[0].draft.summary.as_deref(),
            Some("Locally interpreted before ingestion")
        );
        assert!(state
            .preview_errors
            .values()
            .all(|error| error.contains("robots.txt")));
        assert!(!state.preview_errors.is_empty());
        assert!(
            phases
                .iter()
                .position(|phase| *phase == ScanPhase::Interpreting)
                .unwrap()
                < phases
                    .iter()
                    .position(|phase| *phase == ScanPhase::Matching)
                    .unwrap()
        );
        assert_eq!(phases.last(), Some(&ScanPhase::Complete));
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn shared_scan_refuses_obsolete_identity_settings_drafts_sources_and_newer_sessions() {
        for mutation in 0..6 {
            let mut h = Harness::new();
            h.ready();
            h.store.edit_listing(listing("existing-draft")).unwrap();
            let store = Mutex::new(h.store);
            let mut phases = Vec::new();
            let result = Store::scan_website_shared_using(
                &store,
                "https://agency.be/",
                &mut |progress| phases.push(progress.phase),
                |_, _, _| {
                    let mut foreground = store.try_lock().unwrap();
                    match mutation {
                        0 => {
                            foreground.logout()?;
                            foreground.create_identity()?;
                        }
                        1 => {
                            let mut settings = foreground.settings.clone();
                            settings.language = "fr".into();
                            foreground.save_settings(settings)?;
                        }
                        2 => {
                            let mut draft =
                                foreground.draft("existing-draft")?.unwrap().change.draft;
                            draft.title = "Foreground manual edit".into();
                            foreground.edit_listing(draft)?;
                        }
                        3 => {
                            let mut draft = foreground.draft("existing-draft")?.unwrap();
                            draft.source = Some(listing("changed-source-id"));
                            foreground.save_draft(&draft)?;
                        }
                        4 => {
                            foreground.begin_scan()?;
                        }
                        _ => {
                            foreground.discard_changes(vec!["existing-draft".into()])?;
                        }
                    }
                    Ok(())
                },
                |_| Ok(progress_fetch()),
                |_| -> Result<ScanFetch> { panic!("Stale scans must not download thumbnails") },
            );
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("changed while scanning"));
            assert!(store.lock().unwrap().client_state().unwrap().scan.is_none());
            assert_eq!(phases.last(), Some(&ScanPhase::Failed));
            assert!(h
                .data
                .lock()
                .unwrap()
                .queries
                .iter()
                .all(|filter| filter["kinds"] != json!([30402])));
            assert!(h.data.lock().unwrap().sent.is_empty());
        }
    }
    #[test]
    fn shared_scan_assist_failure_is_a_sanitized_note_not_a_public_write() {
        let mut h = Harness::new();
        h.ready();
        cached_progress_cover(&h);
        let store = Mutex::new(h.store);
        let state = Store::scan_website_shared_using(
            &store,
            "https://agency.be/",
            &mut |_| {},
            |_, _, _| Err(fail("nsec1SECRET /private/local/model/path")),
            |_| Ok(progress_fetch()),
            |_| -> Result<ScanFetch> { panic!("Cached cover must not download") },
        )
        .unwrap();
        assert!(state.changes.iter().all(|change| change.can_publish));
        assert!(state.changes[0]
            .draft
            .warnings
            .iter()
            .any(|issue| issue.contains("local interpretation")));
        assert!(!serde_json::to_string(&state.scan)
            .unwrap()
            .contains("nsec1SECRET"));
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn preview_requests_are_bounded_identity_scoped_and_only_fetch_current_covers() {
        let mut h = Harness::new();
        assert!(h.store.load_previews(vec![]).is_err());
        h.ready();
        let listings = (0..26)
            .map(|index| {
                let mut listing = listing(&format!("cover-{index:02}"));
                listing.images = vec![
                    format!("https://agency.be/cover-{index:02}.jpg"),
                    "https://agency.be/gallery.jpg".into(),
                ];
                listing
            })
            .collect();
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings,
                ..Default::default()
            })
            .unwrap();
        for ids in [
            (0..25).map(|i| format!("cover-{i:02}")).collect(),
            vec!["cover-25".into(), "cover-25".into()],
            vec!["cover-25".into(), "https://agency.be/arbitrary.jpg".into()],
        ] {
            assert!(h
                .store
                .load_previews_using(ids, |_| -> Result<ScanFetch> {
                    panic!("Invalid batches must not fetch anything")
                })
                .is_err());
        }
        let before = h.store.client_state().unwrap();
        assert!(before.previews.is_empty());
        let mut requests = Vec::new();
        let state = h
            .store
            .load_previews_using(vec!["cover-25".into()], |url| -> Result<ScanFetch> {
                requests.push(url.to_string());
                Err(fail("Temporary cover failure"))
            })
            .unwrap();
        assert_eq!(requests, ["https://agency.be/cover-25.jpg"]);
        assert!(state.previews.is_empty());
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let state = h
            .store
            .load_previews_using(vec!["cover-25".into()], |url| {
                requests.push(url.to_string());
                Ok(ScanFetch(BTreeMap::from([(
                    "/cover-25.jpg",
                    jpeg.get_ref().clone(),
                )])))
            })
            .unwrap();
        assert_eq!(requests, ["https://agency.be/cover-25.jpg"; 2]);
        assert_eq!(state.previews.len(), 1);
        assert!(state.previews.contains_key("cover-25"));
        assert_eq!(state.listings, before.listings);
        let cached = h
            .store
            .load_previews_using(vec!["cover-25".into()], |_| -> Result<ScanFetch> {
                panic!("A valid cached cover must not fetch")
            })
            .unwrap();
        assert_eq!(cached.previews, state.previews);
    }
    #[test]
    fn preview_download_releases_store_mutex_for_foreground_saves() {
        use std::{sync::mpsc, time::Duration};
        struct StalledFetch {
            started: mpsc::Sender<()>,
            resume: mpsc::Receiver<()>,
            bytes: Vec<u8>,
        }
        impl crate::net::Fetch for StalledFetch {
            fn get(&mut self, url: &url::Url, _: usize) -> Result<crate::net::Reply> {
                self.started.send(()).unwrap();
                self.resume.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(crate::net::Reply {
                    url: url.clone(),
                    body: self.bytes.clone(),
                })
            }
        }
        let mut h = Harness::new();
        h.ready();
        let mut original = listing("one");
        original.images = vec!["https://agency.be/cover.jpg".into()];
        h.store.edit_listing(original.clone()).unwrap();
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let store = Arc::new(Mutex::new(h.store));
        let background = Arc::clone(&store);
        let (started_tx, started_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut resume = Some(resume_rx);
            Store::load_previews_shared(&background, vec!["one".into()], |_| {
                Ok(StalledFetch {
                    started: started_tx.clone(),
                    resume: resume.take().unwrap(),
                    bytes: jpeg.get_ref().clone(),
                })
            })
            .unwrap()
        });
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        {
            let mut foreground = store
                .try_lock()
                .expect("A stalled cosmetic download must not hold the Store mutex");
            original.title = "Saved while preview download was stalled".into();
            foreground.edit_listing(original.clone()).unwrap();
        }
        resume_tx.send(()).unwrap();
        let state = worker.join().unwrap();
        assert_eq!(state.listings[0].title, original.title);
        assert_eq!(state.listings[0].images, original.images);
        assert!(state.previews.contains_key("one"));
    }
    #[test]
    fn preview_commit_abandons_changed_covers_and_other_identities() {
        let mut h = Harness::new();
        h.ready();
        let mut original = listing("one");
        original.images = vec!["https://agency.be/old.jpg".into()];
        h.store.edit_listing(original.clone()).unwrap();
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let download = || {
            Ok(ScanFetch(BTreeMap::from([(
                "/old.jpg",
                jpeg.get_ref().clone(),
            )])))
        };
        let changed_cover = h
            .store
            .prepare_preview_request(vec!["one".into()])
            .unwrap()
            .download(|_| download());
        let changed_identity = h
            .store
            .prepare_preview_request(vec!["one".into()])
            .unwrap()
            .download(|_| download());
        let mut edit = original.clone();
        edit.images[0] = "https://agency.be/new.jpg".into();
        h.store.edit_listing(edit.clone()).unwrap();
        let state = h.store.finish_preview_request(changed_cover).unwrap();
        assert_eq!(state.listings[0].images, edit.images);
        assert!(state.previews.is_empty());
        assert!(h.store.cache.cached_preview(&original.images[0]).is_none());
        h.store.logout().unwrap();
        let identity = h.store.create_identity().unwrap().identity.public_key;
        // Even a new identity's listing with the same ID and URL must not receive old work.
        h.store.edit_listing(original.clone()).unwrap();
        let state = h.store.finish_preview_request(changed_identity).unwrap();
        assert_eq!(state.identity.public_key, identity);
        assert!(state.previews.is_empty());
        assert!(h.store.cache.cached_preview(&original.images[0]).is_none());
    }
    #[test]
    fn preview_commit_protects_jobs_approved_after_the_snapshot() {
        use std::time::{Duration, UNIX_EPOCH};
        let mut h = Harness::new();
        h.ready();
        let mut original = listing("one");
        original.images = vec!["https://agency.be/cover.jpg".into()];
        h.store.edit_listing(original).unwrap();
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let request = h
            .store
            .prepare_preview_request(vec!["one".into()])
            .unwrap()
            .download(|_| {
                Ok(ScanFetch(BTreeMap::from([(
                    "/cover.jpg",
                    jpeg.get_ref().clone(),
                )])))
            });
        let job = h.store.cache.test_image(vec![1, 2, 3]);
        let path = h
            .dir
            .path()
            .join("images")
            .join(format!("{}.jpg", job.digest));
        // Windows requires write access to change the modification time.
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1))
            .unwrap();
        let id = h.store.client_state().unwrap().deliveries[0].id.clone();
        let mut pending = h.store.rows::<Pending>("outbox").unwrap().remove(0);
        pending.status = "failed".into();
        pending.images = vec![job.clone()];
        h.store.update_job(&id, &pending).unwrap();
        // A sparse file forces eviction without allocating or writing 1 GiB of test data.
        let filler = std::fs::File::create(h.dir.path().join("images").join("filler")).unwrap();
        filler.set_len(1024 * 1024 * 1024).unwrap();
        let state = h.store.finish_preview_request(request).unwrap();
        assert!(state.previews.contains_key("one"));
        assert_eq!(h.store.cache.read(&job).unwrap(), [1, 2, 3]);
    }
    #[test]
    fn preview_state_tracks_cover_edits_removal_and_discard_without_network() {
        let mut h = Harness::new();
        h.ready();
        let old = cached_cover(&h, "https://agency.be/old.jpg", 0);
        let new = cached_cover(&h, "https://agency.be/new.jpg", 255);
        assert_ne!(old, new);
        let mut original = listing("one");
        original.images = vec![
            "https://agency.be/old.jpg".into(),
            "https://agency.be/gallery.jpg".into(),
        ];
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![original.clone()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(h.store.client_state().unwrap().previews["one"], old);
        let mut edit = original.clone();
        edit.images[0] = "https://agency.be/uncached.jpg".into();
        let state = h.store.edit_listing(edit.clone()).unwrap();
        assert!(state.previews.is_empty());
        assert_eq!(state.listings[0].images, edit.images);
        edit.images[0] = "https://agency.be/new.jpg".into();
        let state = h.store.edit_listing(edit.clone()).unwrap();
        assert_eq!(state.previews["one"], new);
        assert_eq!(state.changes[0].draft.images, edit.images);
        edit.images.clear();
        assert!(h.store.edit_listing(edit).unwrap().previews.is_empty());
        let state = h.store.discard_changes(vec!["one".into()]).unwrap();
        assert_eq!(state.previews["one"], old);
        assert_eq!(state.listings[0].images, original.images);
    }
    #[test]
    fn preview_cache_hydrates_all_listings_after_restart_and_never_leaks_identities() {
        let mut h = Harness::new();
        h.ready();
        let keys = h.store.unlocked().unwrap().clone();
        let listings = (0..26)
            .map(|index| {
                let mut listing = listing(&format!("cover-{index:02}"));
                listing.images = vec![
                    format!("https://images.test/cover-{index:02}.jpg"),
                    "https://images.test/gallery.jpg".into(),
                ];
                cached_cover(&h, &listing.images[0], index);
                listing
            })
            .collect();
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings,
                ..Default::default()
            })
            .unwrap();
        let before = h.store.client_state().unwrap();
        assert_eq!(before.previews.len(), 26);
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        let state = reopened.client_state().unwrap();
        assert!(state.identity.locked);
        assert_eq!(state.previews, before.previews);
        assert_eq!(state.listings, before.listings);
        assert!(reopened.logout().unwrap().previews.is_empty());
        assert!(reopened.create_identity().unwrap().previews.is_empty());
        let mut same_id = listing("cover-25");
        same_id.images = vec!["https://images.test/different.jpg".into()];
        assert!(reopened.edit_listing(same_id).unwrap().previews.is_empty());
        assert!(reopened.load_previews(vec!["cover-00".into()]).is_err());
        let restored = reopened.activate(keys, false).unwrap();
        assert_eq!(restored.previews, before.previews);
    }
    #[test]
    fn scan_progress_spans_real_store_work_and_finishes_after_state_is_saved() {
        use std::{cell::RefCell, rc::Rc};
        let mut h = Harness::new();
        h.ready();
        cached_progress_cover(&h);
        h.data.lock().unwrap().queries.clear();
        let updates = Rc::new(RefCell::new(Vec::<ScanProgress>::new()));
        let data = h.data.clone();
        let db_path = h.dir.path().join("client.sqlite3");
        let state = h
            .store
            .scan_website_using(
                "https://agency.be/?secret=nsec1SOURCE",
                &mut |p| {
                    if p.phase == ScanPhase::Matching
                        && !updates
                            .borrow()
                            .iter()
                            .any(|p| p.phase == ScanPhase::Matching)
                    {
                        assert!(
                            data.lock().unwrap().queries.is_empty(),
                            "Matching must be visible before the blocking own-feed read"
                        );
                    }
                    if p.phase == ScanPhase::Complete {
                        let db = Connection::open(&db_path).unwrap();
                        let report: String = db
                            .query_row("SELECT report FROM scans", [], |r| r.get(0))
                            .unwrap();
                        assert!(
                            serde_json::from_str::<ScanReport>(&report)
                                .unwrap()
                                .complete
                        );
                    }
                    updates.borrow_mut().push(p);
                },
                |_| {
                    assert_eq!(
                        updates.borrow().len(),
                        1,
                        "Initial progress must precede network construction"
                    );
                    Ok(progress_fetch())
                },
            )
            .unwrap();
        let updates = updates.borrow();
        let mut phases: Vec<_> = updates.iter().map(|p| p.phase).collect();
        phases.dedup();
        assert_eq!(
            phases,
            [
                ScanPhase::Robots,
                ScanPhase::Sitemap,
                ScanPhase::Page,
                ScanPhase::Matching,
                ScanPhase::Thumbnails,
                ScanPhase::Complete
            ]
        );
        let last = updates.last().unwrap();
        assert_eq!(
            (
                last.sitemaps_read,
                last.pages_discovered,
                last.pages_scanned,
                last.listing_pages,
                last.unique_listings,
                last.errors,
                last.thumbnails_processed,
                last.thumbnails_total
            ),
            (1, 1, 1, 1, 1, 0, 1, 1)
        );
        assert_eq!(last.complete, Some(true));
        assert!(updates.iter().any(|p| p.phase == ScanPhase::Thumbnails
            && p.current_url.is_some()
            && p.thumbnails_processed == 0
            && p.thumbnails_total == 1));
        assert!(updates
            .iter()
            .filter(|p| matches!(
                p.phase,
                ScanPhase::Matching | ScanPhase::Thumbnails | ScanPhase::Complete
            ))
            .all(|p| p.sitemaps_read == 1 && p.pages_scanned == 1 && p.unique_listings == 1));
        assert_eq!(state.previews.len(), 1);
        assert_eq!(state.changes.len(), 1);
        assert_eq!(h.store.client_state().unwrap().previews, state.previews);
        assert!(!state.changes[0].draft.facts.contains_key("has_building"));
        assert!(h.data.lock().unwrap().sent.is_empty());
        assert!(!h.data.lock().unwrap().queries.is_empty());
        let json = serde_json::to_string(&*updates).unwrap();
        for secret in [
            "user",
            "password",
            "secret",
            "nsec",
            "PRIVATE-TITLE",
            "private listing text",
            "Contact",
            "Agency",
            &h.store.unlocked().unwrap().secret_key().to_secret_hex(),
        ] {
            assert!(!json.contains(secret));
        }
    }
    #[test]
    fn scan_progress_counts_failed_cover_attempts_with_the_existing_24_listing_cap() {
        let mut h = Harness::new();
        h.ready();
        for index in 0..26 {
            let event = EventBuilder::new(Kind::Custom(30402), "Private legacy body")
                .tags([
                    Tag::parse(["d", &format!("cover-{index:02}")]).unwrap(),
                    Tag::parse(["title", "Existing listing"]).unwrap(),
                    Tag::parse(["image", "https://images.test/cover.jpg?secret=nsec1PRIVATE"])
                        .unwrap(),
                ])
                .sign_with_keys(h.store.unlocked().unwrap())
                .unwrap();
            h.store.save_event(&event).unwrap();
        }
        h.data.lock().unwrap().read_failure = true;
        let mut updates = Vec::new();
        let state = h
            .store
            .scan_website_using("https://agency.be/", &mut |p| updates.push(p), |_| {
                Ok(progress_fetch())
            })
            .unwrap();
        let last = updates.last().unwrap();
        assert_eq!(last.phase, ScanPhase::Complete);
        assert_eq!(
            (
                last.thumbnails_processed,
                last.thumbnails_total,
                last.errors
            ),
            (24, 24, 25)
        );
        assert_eq!(
            last.complete,
            Some(true),
            "Relay and thumbnail failures must not rewrite source completeness"
        );
        assert!(state.scan.unwrap().complete);
        assert!(state.previews.is_empty());
        assert!(state.changes[0]
            .issues
            .iter()
            .any(|s| s.contains("inventory unavailable")));
        for processed in 0..24 {
            assert!(updates.iter().any(|p| p.phase == ScanPhase::Thumbnails
                && p.current_url.is_some()
                && p.thumbnails_processed == processed));
            assert!(updates.iter().any(|p| p.phase == ScanPhase::Thumbnails
                && p.thumbnails_processed == processed + 1
                && p.errors == processed + 2));
        }
        assert!(h.data.lock().unwrap().sent.is_empty());
        assert!(!serde_json::to_string(&updates).unwrap().contains("nsec"));
    }
    #[test]
    fn partial_source_scan_finishes_without_claiming_a_complete_inventory() {
        let mut h = Harness::new();
        h.ready();
        cached_progress_cover(&h);
        let mut fetch = progress_fetch();
        fetch
            .0
            .get_mut("/")
            .unwrap()
            .extend_from_slice(b"<a rel='next' href='/missing?secret=nsec1MISSING'>Next</a>");
        let mut updates = Vec::new();
        let state = h
            .store
            .scan_website_using("https://agency.be/", &mut |p| updates.push(p), |_| {
                Ok(fetch)
            })
            .unwrap();
        let last = updates.last().unwrap();
        assert_eq!(last.phase, ScanPhase::Complete);
        assert_eq!(last.complete, Some(false));
        assert_eq!(
            (
                last.pages_discovered,
                last.pages_scanned,
                last.listing_pages,
                last.unique_listings,
                last.errors
            ),
            (2, 2, 1, 1, 1)
        );
        assert_eq!((last.thumbnails_processed, last.thumbnails_total), (1, 1));
        assert!(!state.scan.unwrap().complete);
        assert_eq!(state.listings.len(), 1);
        assert_eq!(
            updates
                .iter()
                .filter(|p| p.phase == ScanPhase::Complete)
                .count(),
            1
        );
        assert!(!serde_json::to_string(&updates).unwrap().contains("nsec"));
    }
    #[test]
    fn hard_scan_failure_emits_one_terminal_snapshot_and_rolls_back_inventory_and_drafts() {
        let mut h = Harness::new();
        h.ready();
        let mut previous = listing("previous");
        previous.images = vec!["https://agency.be/previous.jpg".into()];
        let previous_preview = cached_cover(&h, &previous.images[0], 0);
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![previous],
                report: ScanReport {
                    complete: true,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        let saved = || -> (String, String, String) {
            let db = Connection::open(h.dir.path().join("client.sqlite3")).unwrap();
            db.query_row(
                "SELECT report,inventory,complete_inventory FROM scans",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
        };
        let before = saved();
        h.store.db.execute_batch("CREATE TEMP TRIGGER refuse_scan BEFORE INSERT ON scans BEGIN SELECT RAISE(ABORT,'nsec1DATABASE private data'); END;").unwrap();
        let mut updates = Vec::new();
        assert!(h
            .store
            .scan_website_using("https://agency.be/", &mut |p| updates.push(p), |_| Ok(
                progress_fetch()
            ))
            .is_err());
        let last = updates.last().unwrap();
        assert_eq!(last.phase, ScanPhase::Failed);
        assert_eq!(last.complete, Some(false));
        assert_eq!(
            (
                last.sitemaps_read,
                last.pages_discovered,
                last.pages_scanned,
                last.listing_pages,
                last.unique_listings,
                last.errors
            ),
            (1, 1, 1, 1, 1, 1)
        );
        assert_eq!(
            updates
                .iter()
                .filter(|p| p.phase == ScanPhase::Failed)
                .count(),
            1
        );
        assert!(updates.iter().all(|p| p.phase != ScanPhase::Complete));
        assert_eq!(saved(), before);
        let state = h.store.client_state().unwrap();
        assert_eq!(state.listings.len(), 1);
        assert_eq!(state.listings[0].id, "previous");
        assert_eq!(state.changes.len(), 1);
        assert_eq!(state.previews["previous"], previous_preview);
        assert!(!serde_json::to_string(&updates).unwrap().contains("nsec"));
        assert!(h.data.lock().unwrap().sent.is_empty());
        h.store
            .db
            .execute_batch("DROP TRIGGER refuse_scan")
            .unwrap();
        cached_progress_cover(&h);
        updates.clear();
        assert!(h
            .store
            .scan_website_using("https://agency.be/", &mut |p| updates.push(p), |_| Ok(
                progress_fetch()
            ))
            .is_ok());
        assert_eq!(updates.last().unwrap().phase, ScanPhase::Complete);
        assert_eq!(updates.last().unwrap().errors, 0);
    }
    #[test]
    fn public_scan_callback_reports_no_identity_and_invalid_url_failures_generically() {
        let mut h = Harness::new();
        for identity in [false, true] {
            if identity {
                h.store.create_identity().unwrap();
            }
            let mut updates = Vec::new();
            assert!(h
                .store
                .scan_website_with_progress(
                    "https://user:password@agency.be/?secret=nsec1URL#private",
                    |p| updates.push(p)
                )
                .is_err());
            assert_eq!(updates.len(), 2);
            assert_eq!(updates[0].phase, ScanPhase::Robots);
            assert_eq!(updates[0].complete, None);
            assert_eq!(updates[1].phase, ScanPhase::Failed);
            assert_eq!(updates[1].complete, Some(false));
            assert_eq!(updates[1].errors, 1);
            assert!(updates.iter().all(|p| p.current_url.is_none()));
            let json = serde_json::to_string(&updates).unwrap();
            for secret in ["user", "password", "secret", "nsec", "agency.be"] {
                assert!(!json.contains(secret));
            }
        }
    }
    #[test]
    fn correcting_an_unresolved_price_recomputes_publishability_without_sticky_warnings() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("price-review");
        source.price = None;
        source.warnings.push("Unresolved asking price: an area rate is not the total; confirm the offered scope and total".into());
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        let change = h.store.client_state().unwrap().changes.remove(0);
        assert!(change.can_publish);
        let mut edit = change.draft;
        edit.title = "An unrelated correction".into();
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(change.can_publish);
        assert!(change
            .draft
            .warnings
            .iter()
            .any(|s| s.contains("Unresolved asking")));
        let mut edit = change.draft;
        edit.price = Some(Price {
            amount: "bad".into(),
            currency: "EUR".into(),
            frequency: None,
        });
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(!change.can_publish);
        assert!(change
            .issues
            .iter()
            .any(|s| s.contains("Unresolved asking")));
        let mut edit = change.draft;
        edit.price.as_mut().unwrap().amount = "123456.78".into();
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(change.can_publish, "{:?}", change.issues);
        assert!(!change
            .draft
            .warnings
            .iter()
            .any(|s| s.contains("Unresolved asking")));
        assert!(h.data.lock().unwrap().sent.is_empty());
        h.approve("price-review");
        assert_eq!(h.data.lock().unwrap().sent.len(), 1);
    }
    #[test]
    fn missing_source_details_are_notes_but_assertions_and_source_safety_stay_held() {
        let mut h = Harness::new();
        h.ready();
        for (warning, held) in [
            ("Unresolved bedrooms: source gives no count", false),
            ("Unresolved living_area: source area unit is not square metres", false),
            ("Unresolved transaction: confirm the explicit source value", false),
            ("Unresolved asking price: a price range is not one asking total", false),
            ("Price currency needs review; not inferred from country", false),
            ("Unresolved local interpretation: local AI could not finish; review the extracted source before publishing", false),
            ("Unresolved source evidence: confirm property facts", false),
            ("Inferred transaction sale from title/URL; confirm transaction explicitly", false),
            ("Unresolved reference: cannot establish source identity", true),
            ("Unresolved availability: confirm the explicit source status", true),
            ("Unresolved source_availability: source status needs review", true),
            ("Unresolved same-document JSON-LD reference; no external lookup attempted", true),
            ("Conflicting source values: bedrooms", false),
            ("Conflicting public listing references require review", true),
            ("Conflicting exact source identity matches; ambiguous one-to-one assignment requires manual review", true),
            ("Unsafe/unsupported gallery URL omitted: javascript:bad", true),
            ("Malformed JSON-LD needs review", true),
            ("Own relay inventory unavailable; matching needs review: offline", true),
            ("Source is not currently offered: sold", true),
        ] {
            let mut source = listing("source-notes");
            source.facts.clear();
            source.price = None;
            source.warnings = vec![warning.into()];
            let draft = h.store.build_draft(source.clone(), None, Some(source.clone()), vec![], false).unwrap();
            assert_eq!(draft.change.can_publish, !held, "{warning}: {:?}", draft.change.issues);
            assert_eq!(draft.change.draft.warnings, source.warnings);
            assert!(draft.change.draft.facts.is_empty());
        }
        let mut asserted = listing("asserted");
        asserted
            .facts
            .insert("bedrooms".into(), Fact::One("3".into()));
        asserted.warnings.push("Unresolved bedrooms: retained local AI suggestion is not supported by the current scan".into());
        assert!(
            !h.store
                .build_draft(asserted, None, None, vec![], true)
                .unwrap()
                .change
                .can_publish
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn client_state_persists_refreshed_eligibility_and_preserves_exact_draft_context() {
        let mut h = Harness::new();
        h.ready();
        let mut minimal = listing("persisted-minimal");
        minimal.reference = None;
        minimal.facts.clear();
        minimal.price = None;
        let baseline = nostr::sign(&minimal, None, h.store.unlocked().unwrap()).unwrap();
        h.store.save_event(&baseline).unwrap();
        h.data.lock().unwrap().events.push(baseline.clone());
        let mut edit = nostr::parse(&baseline).unwrap();
        edit.title = "Private title".into();
        edit.warnings = vec!["Unresolved bedrooms: source gives no count".into()];
        let translations = vec![vec![
            "vastgoed-i18n".into(),
            "fr".into(),
            "Maison".into(),
            "".into(),
            "Description complete".into(),
        ]];
        let mut saved = h
            .store
            .build_draft(
                edit,
                Some(baseline.clone()),
                Some(minimal.clone()),
                translations.clone(),
                true,
            )
            .unwrap();
        let revision = saved.change.revision.clone();
        saved.change.can_publish = false;
        saved.change.issues = vec![
            "Review required: category".into(),
            "Review required: has_building".into(),
            "Review required: price or explicit on-request terms".into(),
            "Unresolved bedrooms: source gives no count".into(),
        ];
        h.store.save_draft(&saved).unwrap();

        let state = h.store.client_state().unwrap();
        assert!(state.changes[0].can_publish);
        assert!(state.changes[0].issues.is_empty());
        let refreshed = h.store.draft(&minimal.id).unwrap().unwrap();
        assert!(refreshed.change.can_publish);
        assert_eq!(refreshed.change.revision, revision);
        assert_eq!(refreshed.change.draft, saved.change.draft);
        assert_eq!(refreshed.baseline.unwrap().as_json(), baseline.as_json());
        assert_eq!(refreshed.source, Some(minimal.clone()));
        assert_eq!(refreshed.translations, translations);
        assert!(refreshed.manual);
        assert_eq!(
            h.store.client_state().unwrap().changes[0].revision,
            revision
        );
        h.store
            .publish_changes(vec![Approval {
                id: minimal.id.clone(),
                revision,
            }])
            .unwrap();
        let signed = h.data.lock().unwrap().sent.last().unwrap().clone();
        let published = nostr::parse(&signed).unwrap();
        assert!(published.facts.is_empty());
        assert!(published.price.is_none());
        assert_eq!(published.title, "Private title");
        assert!(nostr::tags(&signed).contains(&translations[0]));
    }
    #[test]
    fn eligibility_refresh_preserves_pending_deliveries_and_publish_time_holds() {
        let mut h = Harness::new();
        h.ready();
        h.store.edit_listing(listing("pending-refresh")).unwrap();
        h.data.lock().unwrap().uncertain = true;
        h.approve("pending-refresh");
        let mut saved = h.store.draft("pending-refresh").unwrap().unwrap();
        saved.change.can_publish = false;
        saved.change.issues.push("Review required: country".into());
        h.store.save_draft(&saved).unwrap();
        let pending = || {
            h.store
                .db
                .prepare("SELECT id,raw,value FROM outbox ORDER BY rowid")
                .unwrap()
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .unwrap()
                .collect::<std::result::Result<Vec<_>, _>>()
                .unwrap()
        };
        let before = pending();
        let state = h.store.client_state().unwrap();
        assert!(state.changes[0].can_publish);
        assert_eq!(
            state.changes[0].publication_blocker.as_deref(),
            Some("pending-delivery")
        );
        assert_eq!(
            h.store
                .draft("pending-refresh")
                .unwrap()
                .unwrap()
                .change
                .revision,
            saved.change.revision
        );
        assert_eq!(pending(), before);

        for issue in [
            "Remote revision changed or disappeared; reload and reconcile this draft before approving",
            "Gallery image was not uploaded: unsupported image. Remove or replace unsupported images, then review again",
        ] {
            let mut draft = h.store.build_draft(listing("runtime-hold"), None, None, vec![], true).unwrap();
            draft.change.can_publish = false;
            draft.change.issues.push(issue.into());
            h.store.save_draft(&draft).unwrap();
            for _ in 0..2 {
                let state = h.store.client_state().unwrap();
                let held = state.changes.iter().find(|c| c.id == "runtime-hold").unwrap();
                assert!(!held.can_publish);
                assert!(held.issues.contains(&issue.into()));
                assert_eq!(held.revision, draft.change.revision);
            }
        }
        assert_eq!(pending(), before);
    }
    #[test]
    fn building_inference_is_source_scoped_and_never_restores_removed_baseline_facts() {
        let mut h = Harness::new();
        h.ready();
        let mut listing = listing("building-inference");
        listing.facts.remove("has_building");
        listing
            .facts
            .insert("living_area".into(), Fact::One("100".into()));
        let source = listing.clone();
        let draft = h
            .store
            .build_draft(listing.clone(), None, None, vec![], true)
            .unwrap();
        assert!(!draft.change.draft.facts.contains_key("has_building"));
        let inferred = h
            .store
            .build_draft(listing.clone(), None, Some(source.clone()), vec![], false)
            .unwrap();
        assert_eq!(
            inferred
                .change
                .draft
                .facts
                .get("has_building")
                .and_then(Fact::scalar),
            Some("true")
        );
        assert_ne!(inferred.change.revision, draft.change.revision);
        h.store.save_draft(&inferred).unwrap();
        assert_eq!(
            h.store.client_state().unwrap().changes[0].revision,
            inferred.change.revision
        );

        let unbuilt = nostr::sign(&source, None, h.store.unlocked().unwrap()).unwrap();
        h.store.save_event(&unbuilt).unwrap();
        let unedited = h
            .store
            .build_draft(
                nostr::parse(&unbuilt).unwrap(),
                Some(unbuilt.clone()),
                None,
                vec![],
                true,
            )
            .unwrap();
        assert!(unedited.change.fields.is_empty());
        assert!(!unedited.change.draft.facts.contains_key("has_building"));

        listing
            .facts
            .insert("has_building".into(), Fact::One("true".into()));
        let baseline = nostr::sign(&listing, Some(&unbuilt), h.store.unlocked().unwrap()).unwrap();
        h.store.save_event(&baseline).unwrap();
        let mut removed = nostr::parse(&baseline).unwrap();
        removed.facts.remove("has_building");
        let draft = h
            .store
            .build_draft(removed, Some(baseline), Some(source), vec![], true)
            .unwrap();
        assert!(!draft.change.draft.facts.contains_key("has_building"));
        assert!(draft.change.can_publish);
    }
    #[test]
    fn inferred_building_source_never_overwrites_an_explicit_answer_on_rescan() {
        let mut source = listing("building-area");
        source.facts.remove("has_building");
        source
            .facts
            .insert("living_area".into(), Fact::One("100".into()));
        source.infer_building_presence(false, "");
        for answer in [
            Fact::One("false".into()),
            Fact::Many(vec!["true".into(), "false".into()]),
        ] {
            let mut live = listing("building-area");
            live.facts.insert("has_building".into(), answer.clone());
            let merged = merge_source(live, &Listing::default(), &source, false);
            assert_eq!(merged.facts["has_building"], answer);
            assert!(!merged
                .warnings
                .iter()
                .any(|warning| warning == BUILDING_AREA_INFERENCE));
        }
        let mut h = Harness::new();
        h.ready();
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        let state = h.store.client_state().unwrap();
        assert_eq!(
            state.changes[0].draft.facts["has_building"].scalar(),
            Some("true")
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn manual_draft_rescan_preserves_a_source_building_answer_over_new_inference() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("explicit-building");
        source
            .facts
            .insert("has_building".into(), Fact::One("false".into()));
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source.clone()],
                ..Default::default()
            })
            .unwrap();
        let mut edit = h.store.client_state().unwrap().changes.remove(0).draft;
        edit.title = "Private title".into();
        h.store.edit_listing(edit).unwrap();
        source.facts.remove("has_building");
        source
            .facts
            .insert("living_area".into(), Fact::One("100".into()));
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        let draft = h.store.client_state().unwrap().changes.remove(0).draft;
        assert_eq!(draft.title, "Private title");
        assert_eq!(draft.facts["has_building"].scalar(), Some("false"));
        assert!(!draft
            .warnings
            .iter()
            .any(|warning| warning == BUILDING_AREA_INFERENCE));
    }
    #[test]
    fn explicit_positive_building_answer_does_not_acquire_inference_provenance() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("explicit-positive");
        for area in [None, Some("100"), None] {
            if let Some(area) = area {
                source.facts.remove("has_building");
                source
                    .facts
                    .insert("living_area".into(), Fact::One(area.into()));
            } else {
                source.facts.remove("living_area");
            }
            h.store
                .ingest_scan(crate::scrape::Scan {
                    listings: vec![source.clone()],
                    ..Default::default()
                })
                .unwrap();
            let change = h.store.client_state().unwrap().changes.remove(0);
            assert_eq!(change.draft.facts["has_building"].scalar(), Some("true"));
            assert!(!change
                .draft
                .warnings
                .iter()
                .any(|warning| warning == BUILDING_AREA_INFERENCE));
        }
    }
    #[test]
    fn private_inferred_building_is_revalidated_when_source_support_disappears() {
        for manual in [false, true] {
            for off_plan in [false, true] {
                let mut h = Harness::new();
                h.ready();
                let mut source = listing("derived-building");
                source.facts.remove("has_building");
                source
                    .facts
                    .insert("living_area".into(), Fact::One("100".into()));
                h.store
                    .ingest_scan(crate::scrape::Scan {
                        listings: vec![source.clone()],
                        ..Default::default()
                    })
                    .unwrap();
                let mut edit = h.store.client_state().unwrap().changes.remove(0).draft;
                assert_eq!(edit.facts["has_building"].scalar(), Some("true"));
                if manual {
                    edit.title = "Private title".into();
                    h.store.edit_listing(edit).unwrap();
                }
                if off_plan {
                    source.description = "Off-plan apartment".into();
                } else {
                    source.facts.remove("living_area");
                }
                h.store
                    .ingest_scan(crate::scrape::Scan {
                        listings: vec![source],
                        ..Default::default()
                    })
                    .unwrap();
                for _ in 0..2 {
                    let change = h.store.client_state().unwrap().changes.remove(0);
                    assert!(
                        !change.draft.facts.contains_key("has_building"),
                        "manual={manual}, off_plan={off_plan}"
                    );
                    assert!(!change
                        .draft
                        .warnings
                        .iter()
                        .any(|warning| warning == BUILDING_AREA_INFERENCE));
                    assert!(change.can_publish, "{:?}", change.issues);
                    if manual {
                        assert_eq!(change.draft.title, "Private title");
                    }
                }
                assert!(h.data.lock().unwrap().sent.is_empty());
            }
        }
    }
    #[test]
    fn field_correction_does_not_clear_duplicate_unsafe_ambiguous_or_malformed_source_holds() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("held");
        source.price = None;
        source.warnings = [
            "Unresolved asking price",
            "Equivalent/duplicate source pages for the same reference and language require review",
            "Unsafe/unsupported gallery URL omitted: javascript:bad",
            "Multiple listing objects on one page; ambiguous source requires review",
            "Malformed JSON-LD needs review",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        let mut edit = h.store.client_state().unwrap().changes.remove(0).draft;
        edit.price = listing("held").price;
        edit.warnings.clear();
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(!change.can_publish);
        assert_eq!(change.issues.len(), 4);
        assert_eq!(change.draft.warnings.len(), 4);
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn matching_warning_requires_a_successful_fresh_unambiguous_inventory_read() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("needs-inventory");
        source
            .warnings
            .push("Own relay inventory unavailable; matching needs review: offline".into());
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        h.data.lock().unwrap().read_failure = true;
        let mut edit = h.store.client_state().unwrap().changes.remove(0).draft;
        edit.title = "Edited while offline".into();
        edit.warnings.clear();
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(!change.can_publish);
        assert!(change
            .issues
            .iter()
            .any(|s| s.contains("inventory unavailable")));
        h.data.lock().unwrap().read_failure = false;
        let matching = nostr::sign(
            &listing("needs-inventory"),
            None,
            h.store.unlocked().unwrap(),
        )
        .unwrap();
        // A different stable id with the same public reference cannot be cleared as a text edit.
        let mut other = nostr::parse(&matching).unwrap();
        other.id = "another-stable-id".into();
        let other = nostr::sign(&other, None, h.store.unlocked().unwrap()).unwrap();
        h.data.lock().unwrap().events.push(other);
        let change = h
            .store
            .edit_listing(change.draft)
            .unwrap()
            .changes
            .remove(0);
        assert!(!change.can_publish);
        let mut edit = change.draft;
        edit.reference = Some("explicitly-distinct-reference".into());
        let queries = h.data.lock().unwrap().queries.len();
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(change.can_publish, "{:?}", change.issues);
        assert!(h.data.lock().unwrap().queries.len() > queries);
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn incomplete_required_fields_can_be_saved_privately_and_survive_state_reload() {
        let mut h = Harness::new();
        h.ready();
        let edit = Listing {
            id: "empty-private-draft".into(),
            ..Default::default()
        };
        let state = h.store.edit_listing(edit.clone()).unwrap();
        assert_eq!(state.changes.len(), 1);
        assert_eq!(state.changes[0].draft, edit);
        assert!(!state.changes[0].can_publish);
        assert!(!state.changes[0]
            .issues
            .iter()
            .any(|s| s.contains("category")));
        assert!(state.changes[0].issues.iter().any(|s| s.contains("Title")));
        assert_eq!(h.store.client_state().unwrap().changes[0].draft, edit);
        let change = state.changes.into_iter().next().unwrap();
        assert!(h
            .store
            .publish_changes(vec![Approval {
                id: change.id,
                revision: change.revision
            }])
            .is_err());
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn current_and_legacy_edits_allow_missing_metadata_and_validate_changed_inputs() {
        let mut h = Harness::new();
        h.ready();
        for current in [false, true] {
            let mut raw = vec![
                Tag::parse(["d", if current { "current" } else { "legacy" }]).unwrap(),
                Tag::parse(["title", "Old"]).unwrap(),
                Tag::parse(["vastgoed", "availability", "future-value", "extra"]).unwrap(),
                Tag::parse(["status", "future-status", "extra"]).unwrap(),
            ];
            if current {
                raw.push(Tag::parse(["vastgoed-schema", SCHEMA]).unwrap());
            }
            let event = EventBuilder::new(Kind::Custom(30402), "Body")
                .tags(raw)
                .sign_with_keys(h.store.unlocked().unwrap())
                .unwrap();
            h.store.save_event(&event).unwrap();
            let mut edit = nostr::parse(&event).unwrap();
            edit.title = "New title".into();
            let id = edit.id.clone();
            h.store.edit_listing(edit).unwrap();
            let change = h.store.draft(&id).unwrap().unwrap().change;
            assert!(change.can_publish, "{:?}", change.issues);
            let mut edit = change.draft;
            edit.facts
                .insert("bedrooms".into(), Fact::One("not-a-number".into()));
            h.store.edit_listing(edit).unwrap();
            let change = h.store.draft(&id).unwrap().unwrap().change;
            assert!(!change.can_publish);
            assert!(change.issues.iter().all(|s| s.contains("bedrooms")));
            let mut edit = change.draft;
            edit.facts.insert("bedrooms".into(), Fact::One("3".into()));
            h.store.edit_listing(edit).unwrap();
            assert!(h.store.draft(&id).unwrap().unwrap().change.can_publish);
        }
        let mut new = listing("new");
        new.facts.remove("has_building");
        h.store.edit_listing(new).unwrap();
        assert!(h.store.draft("new").unwrap().unwrap().change.can_publish);
        let optional = listing("optional-absent");
        h.store.edit_listing(optional).unwrap();
        let change = h.store.draft("optional-absent").unwrap().unwrap().change;
        assert!(change.can_publish, "{:?}", change.issues);
        assert!(change.draft.summary.is_none() && change.draft.status.is_none());
        assert!(!change.draft.facts.contains_key("availability"));
    }
    #[test]
    fn explicit_reference_fact_removal_cannot_reinsert_the_stale_dto_alias_when_newly_signing() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("stable-d");
        source
            .facts
            .insert("reference".into(), Fact::One("PUBLIC-REF".into()));
        source.reference = Some("PUBLIC-REF".into());
        h.store.edit_listing(source).unwrap();
        let mut edit = h.store.client_state().unwrap().changes.remove(0).draft;
        edit.facts.remove("reference");
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert_eq!(change.draft.reference, None);
        assert_eq!(change.draft.id, "stable-d");
        h.approve("stable-d");
        let data = h.data.lock().unwrap();
        let signed = data.sent.last().unwrap();
        assert_eq!(nostr::parse(signed).unwrap().id, "stable-d");
        assert!(!nostr::tags(signed)
            .iter()
            .any(|tag| tag[0] == "vastgoed" && tag[1] == "reference"));
    }
    #[test]
    fn old_persisted_drafts_hydrate_missing_summary_status_but_explicit_null_clears() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("persisted");
        source.summary = Some("Original summary".into());
        source.status = Some("active".into());
        let baseline = nostr::sign(&source, None, h.store.unlocked().unwrap()).unwrap();
        h.store.save_event(&baseline).unwrap();
        h.data.lock().unwrap().events.push(baseline.clone());
        let mut edit = nostr::parse(&baseline).unwrap();
        edit.title = "Private title".into();
        h.store.edit_listing(edit).unwrap();
        let draft = h.store.draft("persisted").unwrap().unwrap();
        let mut stored = serde_json::to_value(draft).unwrap();
        stored["change"]["draft"]
            .as_object_mut()
            .unwrap()
            .remove("summary");
        stored["change"]["draft"]
            .as_object_mut()
            .unwrap()
            .remove("status");
        h.store
            .db
            .execute(
                "UPDATE drafts SET value=?1 WHERE id='persisted'",
                [stored.to_string()],
            )
            .unwrap();
        let hydrated = h.store.client_state().unwrap().changes.remove(0).draft;
        assert_eq!(hydrated.summary.as_deref(), Some("Original summary"));
        assert_eq!(hydrated.status.as_deref(), Some("active"));
        h.store.edit_listing(hydrated.clone()).unwrap();
        let draft = h.store.draft("persisted").unwrap().unwrap();
        assert!(draft.change.fields.iter().all(|f| f.field == "title"));
        let mut edit = hydrated;
        edit.summary = None;
        edit.status = None;
        h.store.edit_listing(edit).unwrap();
        let stored = h.store.draft("persisted").unwrap().unwrap();
        assert!(stored.change.draft.summary.is_none() && stored.change.draft.status.is_none());
        h.approve("persisted");
        let signed = h.data.lock().unwrap().sent.last().unwrap().clone();
        assert!(!nostr::tags(&signed)
            .iter()
            .any(|t| ["summary", "status"].contains(&t[0].as_str())));
    }
    #[test]
    fn missing_source_values_never_delete_existing_public_fields() {
        let mut live = listing("stable");
        live.summary = Some("Keep summary".into());
        live.status = Some("reserved".into());
        live.location = "Keep location".into();
        live.images.push("https://agency.be/1.jpg".into());
        live.warnings
            .push("Conflicting scalar fact category; raw declarations retained".into());
        let previous = live.clone();
        let source = Listing::default();
        let merged = merge_source(live, &previous, &source, false);
        assert!(nostr::fields(Some(&previous), &merged).is_empty());
        assert_eq!(merged.warnings, previous.warnings);
    }
    #[test]
    fn fact_warnings_are_revalidated_only_for_the_changed_field_and_optional_removal_is_valid() {
        let mut h = Harness::new();
        h.ready();
        let mut source = listing("field-review");
        source.warnings = vec![
            "Unresolved bedrooms: unknown source text".into(),
            "Conflicting source values: bathrooms".into(),
        ];
        source
            .facts
            .insert("bathrooms".into(), Fact::Many(vec!["1".into(), "2".into()]));
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![source],
                ..Default::default()
            })
            .unwrap();
        let mut edit = h.store.client_state().unwrap().changes.remove(0).draft;
        edit.price.as_mut().unwrap().amount = "123000".into();
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert_eq!(change.draft.warnings.len(), 2);
        let mut edit = change.draft;
        edit.facts
            .insert("bedrooms".into(), Fact::One("3.5".into()));
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert_eq!(change.draft.warnings.len(), 2);
        let mut edit = change.draft;
        edit.facts.insert("bedrooms".into(), Fact::One("3".into()));
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert_eq!(
            change.draft.warnings,
            vec!["Conflicting source values: bathrooms"]
        );
        assert!(!change.can_publish);
        let mut edit = change.draft;
        edit.facts.remove("bathrooms");
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(change.can_publish, "{:?}", change.issues);
        assert!(!change.draft.facts.contains_key("bathrooms"));
    }
    #[test]
    fn resolving_known_raw_price_and_reference_conflicts_does_not_require_a_legacy_upgrade() {
        let mut h = Harness::new();
        h.ready();
        let event = EventBuilder::new(Kind::Custom(30402), "Legacy body")
            .tags([
                Tag::parse(["d", "legacy-conflicts"]).unwrap(),
                Tag::parse(["title", "Old"]).unwrap(),
                Tag::parse(["price", "12", "EUR", "", "extra"]).unwrap(),
                Tag::parse(["price", "13", "EUR"]).unwrap(),
                Tag::parse(["vastgoed", "reference", "REF-A"]).unwrap(),
                Tag::parse(["vastgoed", "reference", "REF-B", "extra"]).unwrap(),
                Tag::parse(["future", "keep", "extra"]).unwrap(),
            ])
            .sign_with_keys(h.store.unlocked().unwrap())
            .unwrap();
        h.store.save_event(&event).unwrap();
        h.data.lock().unwrap().events.push(event.clone());
        let mut edit = nostr::parse(&event).unwrap();
        edit.price.as_mut().unwrap().amount = "14".into();
        edit.price.as_mut().unwrap().frequency = None;
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(!change.issues.iter().any(|s| s.contains("repeated price")));
        assert!(change
            .issues
            .iter()
            .any(|s| s.contains("Conflicting scalar fact reference")));
        let mut edit = change.draft;
        edit.facts
            .insert("reference".into(), Fact::One("REF-A".into()));
        let queries = h.data.lock().unwrap().queries.len();
        h.store.edit_listing(edit).unwrap();
        let change = h.store.draft("legacy-conflicts").unwrap().unwrap().change;
        assert!(change.can_publish, "{:?}", change.issues);
        assert!(h.data.lock().unwrap().queries.len() > queries);
        h.approve("legacy-conflicts");
        let signed = h.data.lock().unwrap().sent.last().unwrap().clone();
        assert!(!nostr::tags(&signed)
            .iter()
            .any(|t| t[0] == "vastgoed-schema"));
        assert!(nostr::tags(&signed).contains(&vec![
            "future".into(),
            "keep".into(),
            "extra".into()
        ]));
        assert_eq!(
            nostr::parse(&signed).unwrap().reference.as_deref(),
            Some("REF-A")
        );
    }
    #[test]
    fn profile_picture_picker_cancel_and_replacement_are_local_only_and_mutex_free() {
        let mut h = Harness::new();
        h.ready();
        let path = h.dir.path().join("private-location.png");
        image::DynamicImage::new_rgba8(4, 3)
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        let shared = Mutex::new(h.store);
        let before = serde_json::to_value(shared.lock().unwrap().client_state().unwrap()).unwrap();
        assert!(Store::select_profile_picture_shared(&shared, || {
            assert!(
                shared.try_lock().is_ok(),
                "Native picker must not hold Store mutex"
            );
            Ok(None)
        })
        .unwrap()
        .is_none());
        let first = Store::select_profile_picture_shared(&shared, || Ok(Some(path.clone())))
            .unwrap()
            .unwrap();
        let dto = serde_json::to_value(&first).unwrap();
        assert_eq!(
            dto.as_object().unwrap().keys().cloned().collect::<Vec<_>>(),
            ["id", "name", "preview"]
        );
        assert_eq!(first.name, "private-location.png");
        assert!(uuid::Uuid::try_parse(&first.id).is_ok());
        assert!(first.preview.starts_with("data:image/jpeg;base64,"));
        assert!(!dto
            .to_string()
            .contains(&h.dir.path().to_string_lossy().to_string()));
        assert!(Store::select_profile_picture_shared(&shared, || Ok(None))
            .unwrap()
            .is_none());
        assert!(Store::select_profile_picture_shared(&shared, || Ok(Some(
            h.dir.path().join("missing-private-file")
        )))
        .is_err());
        {
            let store = shared.lock().unwrap();
            let id: String = store
                .db
                .query_row("SELECT id FROM profile_pictures", [], |r| r.get(0))
                .unwrap();
            assert_eq!(
                id, first.id,
                "Cancel and invalid selection preserve the previous attachment"
            );
            let job = store
                .rows::<ImageJob>("profile_pictures")
                .unwrap()
                .remove(0);
            assert!(store.protected().unwrap().contains(&job.digest));
            assert_eq!(
                serde_json::to_value(store.client_state().unwrap()).unwrap(),
                before
            );
        }
        let second = Store::select_profile_picture_shared(&shared, || Ok(Some(path)))
            .unwrap()
            .unwrap();
        assert_ne!(first.id, second.id);
        let mut store = shared.into_inner().unwrap();
        assert!(store
            .save_profile_with_picture(profile(), false, Some(first.id))
            .is_err());
        assert!(store
            .save_profile_with_picture(profile(), false, Some("../../private-location.png".into()))
            .is_err());
        assert!(h.data.lock().unwrap().trace.is_empty());
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn profile_picture_picker_abandons_identity_root_changes_and_locked_accounts() {
        for change in ["logout", "identity", "root"] {
            let mut h = Harness::new();
            h.ready();
            let path = h.dir.path().join("picture.png");
            image::DynamicImage::new_rgb8(2, 3)
                .save_with_format(&path, image::ImageFormat::Png)
                .unwrap();
            let shared = Mutex::new(h.store);
            let result = Store::select_profile_picture_shared(&shared, || {
                let mut store = shared.try_lock().unwrap();
                if change == "root" {
                    let mut settings = store.settings.clone();
                    settings.blossom_url = "https://pictures.agency.be".into();
                    store.save_settings(settings)?;
                } else {
                    store.logout()?;
                    if change == "identity" {
                        store.create_identity()?;
                    }
                }
                Ok(Some(path))
            });
            assert!(result.is_err());
            let mut store = shared.into_inner().unwrap();
            let count: u64 = store
                .db
                .query_row("SELECT COUNT(*) FROM profile_pictures", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 0);
            store.keys = None;
            let shared = Mutex::new(store);
            assert!(Store::select_profile_picture_shared(&shared, || panic!(
                "Locked accounts must not open the picker"
            ))
            .is_err());
            assert!(h.data.lock().unwrap().trace.is_empty());
        }
    }
    #[test]
    fn profile_picture_tokens_are_account_root_scoped_persisted_and_detect_cache_corruption() {
        let mut h = Harness::new();
        h.ready();
        let original_secret = h
            .store
            .unlocked()
            .unwrap()
            .secret_key()
            .to_bech32()
            .unwrap();
        let path = h.dir.path().join("picture.png");
        image::DynamicImage::new_rgba8(3, 4)
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        let shared = Mutex::new(h.store);
        let attachment = Store::select_profile_picture_shared(&shared, || Ok(Some(path)))
            .unwrap()
            .unwrap();
        h.store = shared.into_inner().unwrap();
        let job = h
            .store
            .rows::<ImageJob>("profile_pictures")
            .unwrap()
            .remove(0);
        h.store.logout().unwrap();
        h.store.create_identity().unwrap();
        assert!(h.store.protected().unwrap().contains(&job.digest));
        assert!(h
            .store
            .save_profile_with_picture(profile(), true, Some(attachment.id.clone()))
            .unwrap_err()
            .to_string()
            .contains("another identity"));
        h.store.login_identity(&original_secret, "").unwrap();
        let original_settings = h.store.settings.clone();
        let mut settings = original_settings.clone();
        settings.blossom_url = "https://pictures.agency.be".into();
        h.store.save_settings(settings).unwrap();
        assert!(h
            .store
            .save_profile_with_picture(profile(), false, Some(attachment.id.clone()))
            .unwrap_err()
            .to_string()
            .contains("Blossom server"));
        h.store.save_settings(original_settings).unwrap();
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        reopened.unlock_identity().unwrap();
        std::fs::write(
            h.dir
                .path()
                .join("images")
                .join(format!("{}.{}", job.digest, job.extension)),
            b"corrupt",
        )
        .unwrap();
        assert!(reopened
            .save_profile_with_picture(profile(), false, Some(attachment.id))
            .unwrap_err()
            .to_string()
            .contains("missing or corrupted"));
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn profile_picture_save_checkpoints_acceptance_and_persists_denial_for_exact_retry() {
        let mut h = Harness::new();
        h.ready();
        let mut settings = h.store.settings.clone();
        settings.blossom_url = "https://pictures.agency.be/".into();
        h.store.save_settings(settings).unwrap();
        let path = h.dir.path().join("original.png");
        image::DynamicImage::new_rgba8(3, 2)
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        let shared = Mutex::new(h.store);
        let attachment = Store::select_profile_picture_shared(&shared, || Ok(Some(path.clone())))
            .unwrap()
            .unwrap();
        h.store = shared.into_inner().unwrap();
        let image = h
            .store
            .rows::<ImageJob>("profile_pictures")
            .unwrap()
            .remove(0);
        let prepared = h.store.cache.read(&image).unwrap();
        std::fs::remove_file(path).unwrap();
        h.data.lock().unwrap().profile_image_denied = true;
        let mut edited = profile();
        edited.picture = Some("data:untrusted frontend preview is not the final URL".into());
        let state = h
            .store
            .save_profile_with_picture(edited, false, Some(attachment.id.clone()))
            .unwrap();
        assert_eq!(state.profile.unwrap().picture, Some(image.url.clone()));
        assert!(state.onboarded);
        let delivery = state
            .deliveries
            .iter()
            .find(|d| d.status == "pending-images")
            .unwrap();
        assert_eq!(delivery.kind, "profile");
        let id = delivery.id.clone();
        let error = delivery.error.as_ref().unwrap();
        for text in [
            "Profile accepted",
            "https://pictures.agency.be/",
            "403",
            "retry this exact delivery",
            "kind-0",
            "no fallback",
        ] {
            assert!(error.contains(text), "{error}");
        }
        assert!(h
            .store
            .rows::<ImageJob>("profile_pictures")
            .unwrap()
            .is_empty());
        let raw: String = h
            .store
            .db
            .query_row("SELECT raw FROM outbox WHERE id=?1", [&id], |r| r.get(0))
            .unwrap();
        let event = Event::from_json(&raw).unwrap();
        assert_eq!(event.kind, Kind::Metadata);
        assert!(
            nostr::tags(&event).is_empty(),
            "No fabricated listing or image tags"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&event.content).unwrap()["picture"],
            image.url
        );
        assert!(h
            .store
            .save_profile_with_picture(profile(), false, Some(attachment.id))
            .is_err());
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        assert!(reopened
            .client_state()
            .unwrap()
            .deliveries
            .iter()
            .any(|d| d.id == id && d.status == "pending-images"));
        reopened.unlock_identity().unwrap();
        let mut settings = reopened.settings.clone();
        settings.blossom_url = "https://different.agency.be".into();
        reopened.save_settings(settings).unwrap();
        let state = reopened.retry_deliveries(vec![id.clone()]).unwrap();
        assert!(state
            .deliveries
            .iter()
            .any(|d| d.id == id && d.status == "pending-images"));
        h.data.lock().unwrap().profile_image_denied = false;
        let state = reopened.retry_deliveries(vec![id.clone()]).unwrap();
        assert!(state
            .deliveries
            .iter()
            .any(|d| d.id == id && d.status == "accepted" && d.error.is_none()));
        let unchanged: String = reopened
            .db
            .query_row("SELECT raw FROM outbox WHERE id=?1", [&id], |r| r.get(0))
            .unwrap();
        assert_eq!(unchanged, raw);
        assert_eq!(reopened.cache.read(&image).unwrap(), prepared);
        let data = h.data.lock().unwrap();
        assert_eq!(
            data.sent.len(),
            1,
            "Image retries must never republish or re-sign the profile"
        );
        assert_eq!(
            data.trace,
            [
                format!("event:{id}"),
                format!("put:{}", image.digest),
                format!("put:{}", image.digest),
                format!("put:{}", image.digest)
            ]
        );
    }
    #[test]
    fn initial_profile_images_hold_onboarding_across_restart_until_upload_completes() {
        for already_onboarded in [false, true] {
            let mut h = Harness::new();
            if already_onboarded {
                h.ready();
            } else {
                h.store.create_identity().unwrap();
                h.store.export_to(&h.dir.path().join("key.txt")).unwrap();
            }
            let path = h.dir.path().join("picture.png");
            image::DynamicImage::new_rgba8(3, 2)
                .save_with_format(&path, image::ImageFormat::Png)
                .unwrap();
            let shared = Mutex::new(h.store);
            let attachment = Store::select_profile_picture_shared(&shared, || Ok(Some(path)))
                .unwrap()
                .unwrap();
            h.store = shared.into_inner().unwrap();
            h.data.lock().unwrap().profile_image_denied = true;
            let state = h
                .store
                .save_profile_with_picture(profile(), true, Some(attachment.id))
                .unwrap();
            assert!(state.terms_accepted);
            assert_eq!(state.onboarded, already_onboarded);
            assert!(
                state.profile.is_some(),
                "The accepted profile must remain available for repair"
            );
            let delivery = state
                .deliveries
                .iter()
                .find(|d| d.status == "pending-images")
                .unwrap();
            let id = delivery.id.clone();
            let original_profile = state.profile;
            assert_eq!(h.store.client_state().unwrap().onboarded, already_onboarded);
            let mut reopened = Store::init(
                Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
                Cache::new(h.dir.path().join("images")).unwrap(),
                Box::new(h.vault.clone()),
                Box::new(FakeRelay(h.data.clone())),
                Box::new(FakeUploader(h.data.clone())),
            )
            .unwrap();
            let state = reopened.client_state().unwrap();
            assert!(state.identity.locked);
            assert_eq!(state.onboarded, already_onboarded);
            assert_eq!(state.profile, original_profile);
            reopened.unlock_identity().unwrap();
            let state = reopened.retry_deliveries(vec![id.clone()]).unwrap();
            assert_eq!(state.onboarded, already_onboarded);
            assert!(state
                .deliveries
                .iter()
                .any(|d| d.id == id && d.status == "pending-images"));
            h.data.lock().unwrap().profile_image_denied = false;
            let state = reopened.retry_deliveries(vec![id.clone()]).unwrap();
            assert!(state.onboarded);
            assert_eq!(state.profile, original_profile);
            assert!(state
                .deliveries
                .iter()
                .any(|d| d.id == id && d.status == "accepted"));
            assert_eq!(
                h.data.lock().unwrap().sent.len(),
                1,
                "Image retries must not resend metadata"
            );
        }
    }
    #[test]
    fn cancelling_profile_images_preserves_audit_releases_cache_and_unblocks_profile_repair() {
        for already_onboarded in [false, true] {
            let mut h = Harness::new();
            if already_onboarded {
                h.ready();
            } else {
                h.store.create_identity().unwrap();
                h.store.export_to(&h.dir.path().join("key.txt")).unwrap();
            }
            let path = h.dir.path().join("picture.png");
            image::DynamicImage::new_rgba8(3, 2)
                .save_with_format(&path, image::ImageFormat::Png)
                .unwrap();
            let shared = Mutex::new(h.store);
            let attachment = Store::select_profile_picture_shared(&shared, || Ok(Some(path)))
                .unwrap()
                .unwrap();
            h.store = shared.into_inner().unwrap();
            h.data.lock().unwrap().profile_image_denied = true;
            let state = h
                .store
                .save_profile_with_picture(profile(), true, Some(attachment.id))
                .unwrap();
            assert_eq!(state.onboarded, already_onboarded);
            let id = state
                .deliveries
                .iter()
                .find(|d| d.status == "pending-images")
                .unwrap()
                .id
                .clone();
            let published_profile = state.profile;
            let (raw, value): (String, String) = h
                .store
                .db
                .query_row("SELECT raw,value FROM outbox WHERE id=?1", [&id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            let mut expected_job: Value = serde_json::from_str(&value).unwrap();
            let pending: Pending = serde_json::from_str(&value).unwrap();
            let image = &pending.images[0];
            assert!(h.store.protected().unwrap().contains(&image.digest));
            assert!(h.store.save_profile(profile(), false).is_err());
            let original_key = h.store.unlocked().unwrap().secret_key().to_secret_hex();
            let original_vault = h.vault.0.lock().unwrap().clone();
            let original_trace = h.data.lock().unwrap().trace.clone();
            let original_queries = h.data.lock().unwrap().queries.clone();
            let state = h.store.cancel_profile_upload(id.clone()).unwrap();
            assert!(
                state.onboarded,
                "Explicit cancellation completes initial onboarding"
            );
            assert_eq!(
                state.profile, published_profile,
                "Cancellation never rolls back the public profile"
            );
            let cancelled = state.deliveries.iter().find(|d| d.id == id).unwrap();
            assert_eq!(cancelled.kind, "profile");
            assert_eq!(cancelled.status, "cancelled-images");
            let error = cancelled.error.as_ref().unwrap();
            assert!(
                error.contains("profile remains public")
                    && error.contains("picture URL may not load")
            );
            let (unchanged_raw, updated): (String, String) = h
                .store
                .db
                .query_row("SELECT raw,value FROM outbox WHERE id=?1", [&id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(unchanged_raw, raw);
            expected_job["status"] = json!("cancelled-images");
            expected_job["error"] = json!(error);
            assert_eq!(serde_json::from_str::<Value>(&updated).unwrap(), expected_job,
                "Only status and its explanation change; signed bytes, destinations and image job stay immutable");
            assert!(!h.store.has_pending("@profile").unwrap());
            assert!(!h.store.protected().unwrap().contains(&image.digest));
            assert!(
                h.store.cache.read(image).is_ok(),
                "Cancellation releases protection, not the file itself"
            );
            assert_eq!(
                h.store.unlocked().unwrap().secret_key().to_secret_hex(),
                original_key
            );
            assert_eq!(*h.vault.0.lock().unwrap(), original_vault);
            let state = h.store.retry_deliveries(vec![id.clone()]).unwrap();
            assert_eq!(state.profile, published_profile);
            assert!(state
                .deliveries
                .iter()
                .any(|d| d.id == id && d.status == "cancelled-images"));
            assert_eq!(h.data.lock().unwrap().trace, original_trace);
            assert_eq!(h.data.lock().unwrap().queries, original_queries);
            let mut reopened = Store::init(
                Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
                Cache::new(h.dir.path().join("images")).unwrap(),
                Box::new(h.vault.clone()),
                Box::new(FakeRelay(h.data.clone())),
                Box::new(FakeUploader(h.data.clone())),
            )
            .unwrap();
            let state = reopened.client_state().unwrap();
            assert!(state.onboarded);
            assert_eq!(state.profile, published_profile);
            assert!(state
                .deliveries
                .iter()
                .any(|d| d.id == id && d.status == "cancelled-images"));
            reopened.unlock_identity().unwrap();
            let mut settings = reopened.settings.clone();
            settings.blossom_url = "https://replacement.agency.be".into();
            reopened.save_settings(settings).unwrap();
            let mut repaired = published_profile.unwrap();
            repaired.phone.clear();
            repaired.picture = None;
            let state = reopened.save_profile(repaired.clone(), false).unwrap();
            assert_eq!(state.profile, Some(repaired.clone()));
            assert!(state.onboarded);
            let trace = h.data.lock().unwrap().trace.clone();
            let state = reopened.retry_deliveries(vec![id.clone()]).unwrap();
            assert_eq!(state.profile, Some(repaired));
            assert_eq!(h.data.lock().unwrap().trace, trace);
            assert_eq!(
                h.data.lock().unwrap().sent.len(),
                2,
                "Only explicit repair creates a new signed profile"
            );
            let (retained_raw, retained): (String, String) = reopened
                .db
                .query_row("SELECT raw,value FROM outbox WHERE id=?1", [&id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(retained_raw, raw);
            assert_eq!(
                serde_json::from_str::<Value>(&retained).unwrap(),
                expected_job
            );
            assert_eq!(
                reopened.unlocked().unwrap().secret_key().to_secret_hex(),
                original_key
            );
            assert_eq!(*h.vault.0.lock().unwrap(), original_vault);
        }
    }
    #[test]
    fn profile_upload_cancellation_refuses_other_accounts_locked_unknown_and_terminal_jobs() {
        let mut h = Harness::new();
        h.ready();
        let accepted = h.store.client_state().unwrap().deliveries[0].id.clone();
        assert!(h.store.cancel_profile_upload(accepted).is_err());
        assert!(h
            .store
            .cancel_profile_upload("unknown-private-delivery".into())
            .is_err());
        let path = h.dir.path().join("picture.png");
        image::DynamicImage::new_rgb8(2, 3)
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        let shared = Mutex::new(h.store);
        let attachment = Store::select_profile_picture_shared(&shared, || Ok(Some(path)))
            .unwrap()
            .unwrap();
        h.store = shared.into_inner().unwrap();
        h.data.lock().unwrap().profile_image_denied = true;
        let state = h
            .store
            .save_profile_with_picture(profile(), false, Some(attachment.id))
            .unwrap();
        let id = state
            .deliveries
            .iter()
            .find(|d| d.status == "pending-images")
            .unwrap()
            .id
            .clone();
        let original_secret = h
            .store
            .unlocked()
            .unwrap()
            .secret_key()
            .to_bech32()
            .unwrap();
        let before: String = h
            .store
            .db
            .query_row("SELECT value FROM outbox WHERE id=?1", [&id], |r| r.get(0))
            .unwrap();
        h.store.keys = None;
        assert!(h.store.cancel_profile_upload(id.clone()).is_err());
        h.store.unlock_identity().unwrap();
        h.store.logout().unwrap();
        h.store.create_identity().unwrap();
        assert!(h
            .store
            .cancel_profile_upload(id.clone())
            .unwrap_err()
            .to_string()
            .contains("this identity"));
        h.store.login_identity(&original_secret, "").unwrap();
        let unchanged: String = h
            .store
            .db
            .query_row("SELECT value FROM outbox WHERE id=?1", [&id], |r| r.get(0))
            .unwrap();
        assert_eq!(unchanged, before);
        let mut unaccepted: Pending = serde_json::from_str(&before).unwrap();
        unaccepted.accepted = false;
        h.store.update_job(&id, &unaccepted).unwrap();
        assert!(
            h.store.cancel_profile_upload(id.clone()).is_err(),
            "Status alone is not evidence of acceptance"
        );
        let unchanged: String = h
            .store
            .db
            .query_row("SELECT value FROM outbox WHERE id=?1", [&id], |r| r.get(0))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&unchanged).unwrap(),
            serde_json::to_value(&unaccepted).unwrap()
        );
        h.store
            .update_job(&id, &serde_json::from_str::<Pending>(&before).unwrap())
            .unwrap();
        h.store.cancel_profile_upload(id.clone()).unwrap();
        assert!(
            h.store.cancel_profile_upload(id).is_err(),
            "Cancellation only accepts pending-images jobs"
        );
    }
    #[test]
    fn profile_picture_rejection_and_uncertain_send_never_upload_early() {
        for rejected in [true, false] {
            let mut h = Harness::new();
            h.ready();
            let before = h.store.account().unwrap().profile;
            let path = h.dir.path().join("picture.jpg");
            image::DynamicImage::new_rgb8(3, 2)
                .save_with_format(&path, image::ImageFormat::Jpeg)
                .unwrap();
            let shared = Mutex::new(h.store);
            let attachment = Store::select_profile_picture_shared(&shared, || Ok(Some(path)))
                .unwrap()
                .unwrap();
            h.store = shared.into_inner().unwrap();
            {
                let mut data = h.data.lock().unwrap();
                data.rejected = rejected;
                data.uncertain = !rejected;
                data.accepted_uncertain = !rejected;
            }
            let state = h
                .store
                .save_profile_with_picture(profile(), false, Some(attachment.id))
                .unwrap();
            assert_eq!(state.profile, before);
            let delivery = state
                .deliveries
                .iter()
                .find(|d| d.status != "accepted")
                .unwrap();
            assert_eq!(
                delivery.status,
                if rejected { "rejected" } else { "failed" }
            );
            assert_eq!(h.data.lock().unwrap().trace.len(), 1);
            let before: String = h
                .store
                .db
                .query_row(
                    "SELECT value FROM outbox WHERE id=?1",
                    [&delivery.id],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(h.store.cancel_profile_upload(delivery.id.clone()).is_err());
            let unchanged: String = h
                .store
                .db
                .query_row(
                    "SELECT value FROM outbox WHERE id=?1",
                    [&delivery.id],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                unchanged, before,
                "Rejected and uncertain deliveries cannot be cancelled"
            );
            assert_eq!(h.data.lock().unwrap().trace.len(), 1);
            if !rejected {
                let state = h.store.retry_deliveries(vec![delivery.id.clone()]).unwrap();
                assert!(state.deliveries.iter().all(|d| d.status == "accepted"));
                assert_eq!(h.data.lock().unwrap().sent.len(), 1);
                assert_eq!(h.data.lock().unwrap().trace.len(), 2);
            }
        }
    }
    #[test]
    fn persisted_profile_picture_still_requires_export_terms_and_a_fresh_profile_read() {
        let mut h = Harness::new();
        h.store.create_identity().unwrap();
        let path = h.dir.path().join("picture.png");
        image::DynamicImage::new_rgb8(2, 3)
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        let shared = Mutex::new(h.store);
        let attachment = Store::select_profile_picture_shared(&shared, || Ok(Some(path)))
            .unwrap()
            .unwrap();
        h.store = shared.into_inner().unwrap();
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        assert!(reopened
            .save_profile_with_picture(profile(), true, Some(attachment.id.clone()))
            .unwrap_err()
            .to_string()
            .contains("Unlock"));
        reopened.unlock_identity().unwrap();
        assert!(reopened
            .save_profile_with_picture(profile(), true, Some(attachment.id.clone()))
            .unwrap_err()
            .to_string()
            .contains("Export"));
        reopened.export_to(&h.dir.path().join("key.txt")).unwrap();
        assert!(reopened
            .save_profile_with_picture(profile(), false, Some(attachment.id.clone()))
            .unwrap_err()
            .to_string()
            .contains("acceptance"));
        h.data.lock().unwrap().read_failure = true;
        assert!(reopened
            .save_profile_with_picture(profile(), true, Some(attachment.id.clone()))
            .is_err());
        assert!(reopened.client_state().unwrap().deliveries.is_empty());
        assert_eq!(
            reopened.rows::<ImageJob>("profile_pictures").unwrap().len(),
            1
        );
        assert!(h.data.lock().unwrap().trace.is_empty());
        h.data.lock().unwrap().read_failure = false;
        let state = reopened
            .save_profile_with_picture(profile(), false, Some(attachment.id))
            .unwrap();
        assert!(state.terms_accepted && state.onboarded);
        assert_eq!(state.deliveries[0].status, "accepted");
        assert_eq!(h.data.lock().unwrap().trace.len(), 2);
    }
    #[test]
    fn new_profile_requires_a_website_before_accepting_terms_or_publishing() {
        let mut h = Harness::new();
        h.store.create_identity().unwrap();
        h.store.export_to(&h.dir.path().join("key.txt")).unwrap();
        let mut missing = profile();
        missing.website = "  ".into();
        assert!(h
            .store
            .save_profile(missing, true)
            .unwrap_err()
            .to_string()
            .contains("website is required"));
        assert!(h.store.account().unwrap().terms.is_none());
        assert!(h.data.lock().unwrap().sent.is_empty());
        assert!(h.store.save_profile(profile(), true).unwrap().onboarded);
    }
    #[test]
    fn export_terms_and_profile_gates_fail_closed() {
        let mut h = Harness::new();
        assert!(h.store.save_profile(profile(), true).is_err());
        h.store.create_identity().unwrap();
        assert!(h
            .store
            .save_profile(profile(), true)
            .unwrap_err()
            .to_string()
            .contains("Export"));
        h.store.export_to(&h.dir.path().join("key.txt")).unwrap();
        assert!(h.store.save_profile(profile(), false).is_err());
        h.store.edit_listing(listing("one")).unwrap();
        let change = h.store.client_state().unwrap().changes.remove(0);
        assert!(h
            .store
            .publish_changes(vec![Approval {
                id: change.id,
                revision: change.revision
            }])
            .is_err());
        assert!(h.data.lock().unwrap().sent.is_empty());
        let state = h.store.save_profile(profile(), true).unwrap();
        assert!(state.terms_accepted && state.onboarded);
        assert_eq!(h.data.lock().unwrap().sent[0].kind, Kind::Metadata);
        let consent = h.store.account().unwrap().terms.unwrap();
        assert_eq!(consent.pubkey, h.store.public().unwrap());
        assert_eq!(consent.version, TERMS_VERSION);
        assert!(consent.timestamp > 0);
        let json = serde_json::to_string(&state).unwrap();
        assert!(!json.contains("nsec1"));
        assert!(!json.contains(&h.store.unlocked().unwrap().secret_key().to_secret_hex()));
    }
    #[test]
    fn missing_key_never_regenerates_and_logout_preserves_credential() {
        let mut h = Harness::new();
        h.ready();
        let public = h.store.public().unwrap();
        let secret = h
            .store
            .unlocked()
            .unwrap()
            .secret_key()
            .to_bech32()
            .unwrap();
        h.store.logout().unwrap();
        assert_eq!(h.vault.0.lock().unwrap().len(), 1);
        h.store.login_identity(&secret, "").unwrap();
        assert_eq!(h.store.public().unwrap(), public);
        h.store.keys = None;
        h.vault.0.lock().unwrap().clear();
        assert!(h.store.unlock_identity().is_err());
        assert!(h.store.client_state().unwrap().identity.locked);
        assert_eq!(h.store.public().unwrap(), public);
    }
    #[test]
    fn identity_generated_phrase_restores_same_key_and_never_enters_state_or_database() {
        let mut h = Harness::new();
        let state = h.store.create_identity().unwrap();
        let public = state.identity.public_key.as_deref().unwrap();
        let before = serde_json::to_value(&state).unwrap();
        let reveal = h.store.reveal_identity(public).unwrap();
        let phrase = reveal.recovery_phrase.as_deref().unwrap();
        assert_eq!(phrase.split_whitespace().count(), 24);
        bip39::Mnemonic::parse_in(bip39::Language::English, phrase).unwrap();
        assert_eq!(
            identity::import(phrase, "").unwrap().public_key().to_hex(),
            public
        );
        assert_eq!(
            identity::import(&reveal.nsec, "")
                .unwrap()
                .public_key()
                .to_hex(),
            public
        );
        assert_eq!(reveal.npub, state.identity.npub.as_deref().unwrap());
        let json = serde_json::to_value(&reveal).unwrap();
        assert_eq!(
            json.as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["npub", "nsec", "publicKey", "recoveryPhrase"]
        );
        assert_eq!(json["recoveryPhrase"], phrase);
        assert_eq!(
            before,
            serde_json::to_value(h.store.client_state().unwrap()).unwrap()
        );
        assert!(!state.identity.key_exported);
        assert!(h
            .store
            .save_profile(profile(), true)
            .unwrap_err()
            .to_string()
            .contains("Export"));
        assert!(h.store.account().unwrap().recovery_phrase_required);
        assert!(before["identity"].get("recoveryPhrase").is_none());
        assert!(before["identity"].get("recoveryPhraseRequired").is_none());
        let hex = h.store.unlocked().unwrap().secret_key().to_secret_hex();
        let state_text = serde_json::to_string(&before).unwrap();
        for secret in [phrase, reveal.nsec.as_str(), hex.as_str()] {
            assert!(!state_text.contains(secret));
            for name in ["client.sqlite3", "client.sqlite3-wal", "client.sqlite3-shm"] {
                let bytes = std::fs::read(h.dir.path().join(name)).unwrap_or_default();
                assert!(!bytes
                    .windows(secret.len())
                    .any(|window| window == secret.as_bytes()));
            }
        }
        assert_eq!(h.vault.0.lock().unwrap().len(), 1);
        assert_eq!(h.vault.1.lock().unwrap().get(public).unwrap(), phrase);
        let mut restored = Harness::new();
        assert_eq!(
            restored
                .store
                .login_identity(phrase, "")
                .unwrap()
                .identity
                .public_key
                .as_deref(),
            Some(public)
        );
        // Imports still do not retain or fabricate a phrase.
        assert!(restored
            .store
            .reveal_identity(public)
            .unwrap()
            .recovery_phrase
            .is_none());
    }
    #[test]
    fn identity_reveal_requires_matching_active_unlocked_identity_without_implicit_unlock() {
        let mut h = Harness::new();
        assert!(h.store.reveal_identity("not active").is_err());
        h.store.create_identity().unwrap();
        let public = h.store.public().unwrap();
        let other = Keys::generate();
        assert!(h
            .store
            .reveal_identity(&other.public_key().to_hex())
            .is_err());
        h.store.keys = None;
        assert!(h.store.reveal_identity(&public).is_err());
        assert!(h.store.keys.is_none());
        h.store.unlock_identity().unwrap();
        h.store.keys = Some(other);
        assert!(h.store.reveal_identity(&public).is_err());
        h.store.logout().unwrap();
        assert!(h.store.reveal_identity(&public).is_err());
        assert!(h.store.active.is_none() && h.store.keys.is_none());
    }
    #[test]
    fn identity_legacy_accounts_and_imports_reveal_null_phrase_without_changing_keys() {
        let mut h = Harness::new();
        let keys = Keys::generate();
        let public = keys.public_key().to_hex();
        h.store.activate(keys.clone(), true).unwrap();
        // A shipped generated account has no recovery-phrase marker or saved mnemonic.
        let mut legacy = serde_json::to_value(h.store.account().unwrap()).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("recovery_phrase_required");
        h.store
            .db
            .execute(
                "UPDATE accounts SET value=?1 WHERE pubkey=?2",
                params![legacy.to_string(), public],
            )
            .unwrap();
        h.store.keys = None;
        h.store.unlock_identity().unwrap();
        let reveal = h.store.reveal_identity(&public).unwrap();
        assert_eq!(reveal.nsec, keys.secret_key().to_bech32().unwrap());
        assert!(reveal.recovery_phrase.is_none());
        assert!(serde_json::to_value(&reveal).unwrap()["recoveryPhrase"].is_null());
        assert!(h.store.account().unwrap().generated);
        assert!(!h.store.account().unwrap().recovery_phrase_required);
        let backup = h.dir.path().join("legacy.txt");
        h.store.export_to(&backup).unwrap();
        assert!(!std::fs::read_to_string(backup)
            .unwrap()
            .contains("Recovery phrase"));
        let (_, phrase) = identity::generate().unwrap();
        for (secret, passphrase) in [
            (keys.secret_key().to_bech32().unwrap(), ""),
            (phrase.to_string(), ""),
            (phrase.to_string(), "TREZOR"),
        ] {
            h.store.logout().unwrap();
            let expected = identity::import(&secret, passphrase)
                .unwrap()
                .public_key()
                .to_hex();
            h.store.login_identity(&secret, passphrase).unwrap();
            assert_eq!(h.store.public().unwrap(), expected);
            assert!(h
                .store
                .reveal_identity(&expected)
                .unwrap()
                .recovery_phrase
                .is_none());
        }
        assert!(h.vault.1.lock().unwrap().is_empty());
    }
    #[test]
    fn identity_generated_phrase_survives_restart_unlock_logout_and_nsec_login() {
        let mut h = Harness::new();
        h.store.create_identity().unwrap();
        let public = h.store.public().unwrap();
        let original = h.store.reveal_identity(&public).unwrap();
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        assert!(reopened.client_state().unwrap().identity.locked);
        assert!(reopened.reveal_identity(&public).is_err());
        reopened.unlock_identity().unwrap();
        assert_eq!(
            reopened.reveal_identity(&public).unwrap().recovery_phrase,
            original.recovery_phrase
        );
        reopened.logout().unwrap();
        reopened.login_identity(&original.nsec, "").unwrap();
        assert_eq!(
            reopened.reveal_identity(&public).unwrap().recovery_phrase,
            original.recovery_phrase
        );
        assert!(
            reopened.account().unwrap().generated
                && reopened.account().unwrap().recovery_phrase_required
        );
        assert!(!reopened.account().unwrap().exported);
    }
    #[test]
    fn identity_reveal_fails_closed_but_phrase_is_not_an_unlock_or_nsec_restore_factor() {
        for failure in [
            "missing_phrase",
            "corrupt_phrase",
            "mismatched_phrase",
            "nsec_as_phrase",
            "missing_key",
            "mismatched_key",
            "corrupt_key",
            "get_key",
            "get_phrase",
        ] {
            let mut h = Harness::new();
            h.store.create_identity().unwrap();
            let public = h.store.public().unwrap();
            let original = h.store.reveal_identity(&public).unwrap();
            match failure {
                "missing_phrase" => {
                    h.vault.1.lock().unwrap().remove(&public);
                }
                "corrupt_phrase" => {
                    h.vault
                        .1
                        .lock()
                        .unwrap()
                        .insert(public.clone(), "private invalid mnemonic".into());
                }
                "mismatched_phrase" => {
                    h.vault
                        .1
                        .lock()
                        .unwrap()
                        .insert(public.clone(), identity::generate().unwrap().1.to_string());
                }
                "nsec_as_phrase" => {
                    h.vault
                        .1
                        .lock()
                        .unwrap()
                        .insert(public.clone(), original.nsec.clone());
                }
                "missing_key" => {
                    h.vault.0.lock().unwrap().remove(&public);
                }
                "mismatched_key" => {
                    h.vault.0.lock().unwrap().insert(
                        public.clone(),
                        Keys::generate().secret_key().to_secret_hex(),
                    );
                }
                "corrupt_key" => {
                    h.vault
                        .0
                        .lock()
                        .unwrap()
                        .insert(public.clone(), "private invalid key".into());
                }
                mode => {
                    *h.vault.2.lock().unwrap() = Some(mode);
                }
            }
            let keys_before = h.vault.0.lock().unwrap().clone();
            let phrases_before = h.vault.1.lock().unwrap().clone();
            let error = h.store.reveal_identity(&public).err().unwrap().to_string();
            for secret in [
                original.nsec.as_str(),
                original.recovery_phrase.as_deref().unwrap(),
                "private invalid",
            ] {
                assert!(!error.contains(secret));
            }
            let backup = h.dir.path().join("backup.txt");
            std::fs::write(&backup, "previous backup").unwrap();
            assert!(h.store.export_to(&backup).is_err(), "{failure}");
            assert_eq!(std::fs::read_to_string(&backup).unwrap(), "previous backup");
            assert!(!h.store.account().unwrap().exported);
            h.store.keys = None;
            let primary_failed = matches!(
                failure,
                "missing_key" | "mismatched_key" | "corrupt_key" | "get_key"
            );
            assert_eq!(
                h.store.unlock_identity().is_err(),
                primary_failed,
                "{failure}"
            );
            assert_eq!(h.store.keys.is_none(), primary_failed);
            assert!(h.store.create_identity().is_err());
            assert_eq!(*h.vault.0.lock().unwrap(), keys_before);
            assert_eq!(*h.vault.1.lock().unwrap(), phrases_before);
            h.store.logout().unwrap();
            if failure == "get_key" {
                assert!(h.store.login_identity(&original.nsec, "").is_err());
                assert!(h.store.active.is_none() && h.store.keys.is_none());
            } else {
                h.store.login_identity(&original.nsec, "").unwrap();
                assert_eq!(h.store.public().unwrap(), public);
                assert!(h.store.account().unwrap().recovery_phrase_required);
                assert!(h.store.account().unwrap().generated);
                assert!(!h.store.account().unwrap().exported);
                assert_eq!(
                    h.store.reveal_identity(&public).is_err(),
                    !primary_failed,
                    "{failure}"
                );
                assert_eq!(
                    h.store.unlocked().unwrap().secret_key(),
                    identity::import(&original.nsec, "").unwrap().secret_key()
                );
            }
            assert_eq!(*h.vault.1.lock().unwrap(), phrases_before);
        }
    }
    #[test]
    fn identity_keystore_creation_failures_retry_the_original_pair_in_process_without_rotation() {
        for failure in [
            "put_key",
            "put_phrase",
            "get_key",
            "get_phrase",
            "put_key_corrupt",
            "put_phrase_corrupt",
        ] {
            let mut h = Harness::new();
            *h.vault.2.lock().unwrap() = Some(failure);
            assert!(h.store.create_identity().is_err(), "{failure}");
            assert!(h.store.active.is_none() && h.store.keys.is_none());
            let public = h.store.pending_identity().unwrap().unwrap();
            let (original_keys, original_phrase) = h.store.pending_creation.as_ref().unwrap();
            let original_nsec = original_keys.secret_key().to_bech32().unwrap();
            let original_phrase = original_phrase.to_string();
            let state = h.store.client_state().unwrap();
            assert!(state.identity.creation_pending && state.identity.public_key.is_none());
            let json = serde_json::to_string(&state).unwrap();
            assert!(!json.contains(&original_phrase) && !json.contains(&original_nsec));
            for name in ["client.sqlite3", "client.sqlite3-wal", "client.sqlite3-shm"] {
                let bytes = std::fs::read(h.dir.path().join(name)).unwrap_or_default();
                for secret in [original_phrase.as_str(), original_nsec.as_str()] {
                    assert!(!bytes
                        .windows(secret.len())
                        .any(|window| window == secret.as_bytes()));
                }
            }
            let keys_before = h.vault.0.lock().unwrap().clone();
            let phrases_before = h.vault.1.lock().unwrap().clone();
            assert!(h.store.create_identity().is_err());
            assert_eq!(*h.vault.0.lock().unwrap(), keys_before);
            assert_eq!(*h.vault.1.lock().unwrap(), phrases_before);
            *h.vault.2.lock().unwrap() = None;
            let state = h.store.create_identity().unwrap();
            assert_eq!(state.identity.public_key.as_deref(), Some(public.as_str()));
            assert!(!state.identity.creation_pending);
            let reveal = h.store.reveal_identity(&public).unwrap();
            assert_eq!(reveal.nsec, original_nsec);
            assert_eq!(
                reveal.recovery_phrase.as_deref(),
                Some(original_phrase.as_str())
            );
            assert!(h.store.pending_creation.is_none());
            assert!(h.store.pending_identity().unwrap().is_none());
            assert!(!h.store.account().unwrap().creation_pending);
            assert_eq!(h.vault.0.lock().unwrap().len(), 1);
            assert_eq!(h.vault.1.lock().unwrap().len(), 1);
            let count: usize = h
                .store
                .db
                .query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 1);
        }
    }
    #[test]
    fn identity_restart_uses_retained_original_phrase_to_repair_only_the_reserved_key() {
        for failure in ["put_key", "get_key", "put_key_corrupt", "get_phrase"] {
            let mut h = Harness::new();
            *h.vault.2.lock().unwrap() = Some(failure);
            assert!(h.store.create_identity().is_err());
            let public = h.store.pending_identity().unwrap().unwrap();
            let original_phrase = h.vault.1.lock().unwrap()[&public].clone();
            let original_keys = identity::import(&original_phrase, "").unwrap();
            assert_eq!(original_keys.public_key().to_hex(), public);
            h.store.pending_creation = None;
            *h.vault.2.lock().unwrap() = None;
            // Even a valid but unrelated stored private key must be repaired from
            // the retained phrase, never adopted as a replacement identity.
            h.vault.0.lock().unwrap().insert(
                public.clone(),
                Keys::generate().secret_key().to_secret_hex(),
            );
            let mut reopened = Store::init(
                Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
                Cache::new(h.dir.path().join("images")).unwrap(),
                Box::new(h.vault.clone()),
                Box::new(FakeRelay(h.data.clone())),
                Box::new(FakeUploader(h.data.clone())),
            )
            .unwrap();
            assert!(reopened.pending_creation.is_none());
            assert!(reopened.client_state().unwrap().identity.creation_pending);
            assert_eq!(
                reopened
                    .create_identity()
                    .unwrap()
                    .identity
                    .public_key
                    .as_deref(),
                Some(public.as_str())
            );
            assert_eq!(
                reopened.unlocked().unwrap().secret_key(),
                original_keys.secret_key()
            );
            assert_eq!(
                reopened
                    .reveal_identity(&public)
                    .unwrap()
                    .recovery_phrase
                    .as_deref(),
                Some(original_phrase.as_str())
            );
        }
    }
    #[test]
    fn identity_restart_refuses_missing_invalid_or_unrelated_pending_phrase_without_rotation() {
        for phrase in [
            None,
            Some("private invalid mnemonic".to_owned()),
            Some(identity::generate().unwrap().1.to_string()),
        ] {
            let mut h = Harness::new();
            *h.vault.2.lock().unwrap() = Some("put_key");
            assert!(h.store.create_identity().is_err());
            let public = h.store.pending_identity().unwrap().unwrap();
            h.store.pending_creation = None;
            *h.vault.2.lock().unwrap() = None;
            h.vault.1.lock().unwrap().clear();
            if let Some(phrase) = phrase {
                h.vault.1.lock().unwrap().insert(public.clone(), phrase);
            }
            let keys_before = h.vault.0.lock().unwrap().clone();
            let phrases_before = h.vault.1.lock().unwrap().clone();
            assert!(h.store.create_identity().is_err());
            assert_eq!(
                h.store.pending_identity().unwrap().as_deref(),
                Some(public.as_str())
            );
            assert!(h.store.active.is_none() && h.store.keys.is_none());
            assert_eq!(*h.vault.0.lock().unwrap(), keys_before);
            assert_eq!(*h.vault.1.lock().unwrap(), phrases_before);
            assert!(
                !h.store
                    .abandon_pending_identity()
                    .unwrap()
                    .identity
                    .creation_pending
            );
        }
    }
    #[test]
    fn identity_unrecoverable_creation_after_restart_can_be_explicitly_abandoned() {
        let mut h = Harness::new();
        *h.vault.2.lock().unwrap() = Some("put_phrase");
        assert!(h.store.create_identity().is_err());
        let public = h.store.pending_identity().unwrap().unwrap();
        assert!(h.vault.0.lock().unwrap().is_empty() && h.vault.1.lock().unwrap().is_empty());
        drop(h.store);
        *h.vault.2.lock().unwrap() = None;
        let mut reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        assert!(reopened.client_state().unwrap().identity.creation_pending);
        assert!(reopened.create_identity().is_err());
        assert_eq!(
            reopened.pending_identity().unwrap().as_deref(),
            Some(public.as_str())
        );
        assert!(
            !reopened
                .abandon_pending_identity()
                .unwrap()
                .identity
                .creation_pending
        );
        assert!(reopened.active.is_none());
        assert!(h.vault.0.lock().unwrap().is_empty() && h.vault.1.lock().unwrap().is_empty());
        assert_ne!(
            reopened
                .create_identity()
                .unwrap()
                .identity
                .public_key
                .as_deref(),
            Some(public.as_str())
        );
    }
    #[test]
    fn identity_original_backup_can_complete_a_pending_creation_after_restart_and_pair_loss() {
        for use_nsec in [false, true] {
            let mut h = Harness::new();
            *h.vault.2.lock().unwrap() = Some("put_key");
            assert!(h.store.create_identity().is_err());
            let public = h.store.pending_identity().unwrap().unwrap();
            let phrase = h.vault.1.lock().unwrap()[&public].clone();
            let nsec = identity::import(&phrase, "")
                .unwrap()
                .secret_key()
                .to_bech32()
                .unwrap();
            h.vault.0.lock().unwrap().clear();
            h.vault.1.lock().unwrap().clear();
            drop(h.store);
            *h.vault.2.lock().unwrap() = None;
            let mut reopened = Store::init(
                Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
                Cache::new(h.dir.path().join("images")).unwrap(),
                Box::new(h.vault.clone()),
                Box::new(FakeRelay(h.data.clone())),
                Box::new(FakeUploader(h.data.clone())),
            )
            .unwrap();
            let state = reopened
                .login_identity(if use_nsec { &nsec } else { &phrase }, "")
                .unwrap();
            assert_eq!(state.identity.public_key.as_deref(), Some(public.as_str()));
            assert!(!state.identity.creation_pending && !state.identity.key_exported);
            assert!(reopened.pending_identity().unwrap().is_none());
            let account = reopened.account().unwrap();
            assert!(
                account.generated && account.recovery_phrase_required && !account.creation_pending
            );
            if use_nsec {
                assert!(h.vault.1.lock().unwrap().is_empty());
                assert!(reopened.reveal_identity(&public).is_err());
            } else {
                assert_eq!(
                    reopened
                        .reveal_identity(&public)
                        .unwrap()
                        .recovery_phrase
                        .as_deref(),
                    Some(phrase.as_str())
                );
            }
            reopened.logout().unwrap();
            assert!(reopened.abandon_pending_identity().is_err());
        }
    }
    #[test]
    fn identity_original_mnemonic_repairs_lost_keyring_pair_and_preserves_account_flags() {
        let mut h = Harness::new();
        h.ready();
        let public = h.store.public().unwrap();
        let original = h.store.reveal_identity(&public).unwrap();
        let account_before = serde_json::to_value(h.store.account().unwrap()).unwrap();
        h.store.logout().unwrap();
        h.vault.0.lock().unwrap().clear();
        h.vault.1.lock().unwrap().clear();
        let spaced = format!(
            "  {}\n",
            original
                .recovery_phrase
                .as_deref()
                .unwrap()
                .replace(' ', " \t ")
        );
        let state = h.store.login_identity(&spaced, "").unwrap();
        assert_eq!(state.identity.public_key.as_deref(), Some(public.as_str()));
        assert_eq!(
            serde_json::to_value(h.store.account().unwrap()).unwrap(),
            account_before
        );
        assert_eq!(
            h.store.reveal_identity(&public).unwrap().recovery_phrase,
            original.recovery_phrase
        );
        assert_eq!(
            h.store.unlocked().unwrap().secret_key(),
            identity::import(&original.nsec, "").unwrap().secret_key()
        );
        h.store.keys = None;
        h.store.unlock_identity().unwrap();
        assert_eq!(
            h.store.reveal_identity(&public).unwrap().recovery_phrase,
            original.recovery_phrase
        );
    }
    #[test]
    fn identity_explicit_nsec_restores_signing_without_downgrading_missing_phrase_requirement() {
        let mut h = Harness::new();
        h.ready();
        let public = h.store.public().unwrap();
        let original = h.store.reveal_identity(&public).unwrap();
        let account_before = serde_json::to_value(h.store.account().unwrap()).unwrap();
        h.store.logout().unwrap();
        h.vault.0.lock().unwrap().clear();
        h.vault.1.lock().unwrap().clear();
        h.store.login_identity(&original.nsec, "").unwrap();
        assert_eq!(h.store.public().unwrap(), public);
        assert_eq!(
            serde_json::to_value(h.store.account().unwrap()).unwrap(),
            account_before
        );
        assert!(h.vault.1.lock().unwrap().is_empty());
        assert!(h.store.reveal_identity(&public).is_err());
        let backup = h.dir.path().join("restored.txt");
        assert!(h.store.export_to(&backup).is_err());
        assert!(!backup.exists());
        h.store.keys = None;
        h.store.unlock_identity().unwrap();
        let signed = nostr::sign(&listing("restored"), None, h.store.unlocked().unwrap()).unwrap();
        assert_eq!(signed.pubkey.to_hex(), public);
        assert!(h.store.reveal_identity(&public).is_err());
        h.store
            .login_identity(original.recovery_phrase.as_deref().unwrap(), "")
            .unwrap();
        assert_eq!(
            h.store.reveal_identity(&public).unwrap().recovery_phrase,
            original.recovery_phrase
        );
    }
    #[test]
    fn identity_passphrase_import_never_saves_a_phrase_without_its_required_passphrase() {
        let mut h = Harness::new();
        h.store.create_identity().unwrap();
        let public = h.store.public().unwrap();
        let original = h.store.reveal_identity(&public).unwrap();
        let phrase = original.recovery_phrase.as_deref().unwrap();
        let expected = identity::import(phrase, "TREZOR")
            .unwrap()
            .public_key()
            .to_hex();
        h.store.logout().unwrap();
        h.vault.0.lock().unwrap().clear();
        h.vault.1.lock().unwrap().clear();
        h.store.login_identity(phrase, "TREZOR").unwrap();
        assert_eq!(h.store.public().unwrap(), expected);
        assert_ne!(expected, public);
        assert!(h.vault.1.lock().unwrap().is_empty());
        assert!(h
            .store
            .reveal_identity(&expected)
            .unwrap()
            .recovery_phrase
            .is_none());
        let original_account: String = h
            .store
            .db
            .query_row(
                "SELECT value FROM accounts WHERE pubkey=?1",
                [&public],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            serde_json::from_str::<Account>(&original_account)
                .unwrap()
                .recovery_phrase_required
        );
    }
    #[test]
    fn identity_abandon_only_removes_the_never_activated_reservation_and_keeps_os_entries() {
        let mut h = Harness::new();
        h.ready();
        let established = h.store.public().unwrap();
        let account_before = serde_json::to_value(h.store.account().unwrap()).unwrap();
        assert!(h.store.abandon_pending_identity().is_err());
        h.store.logout().unwrap();
        assert!(h.store.abandon_pending_identity().is_err());
        *h.vault.2.lock().unwrap() = Some("put_key");
        assert!(h.store.create_identity().is_err());
        let unfinished = h.store.pending_identity().unwrap().unwrap();
        let keys_before = h.vault.0.lock().unwrap().clone();
        let phrases_before = h.vault.1.lock().unwrap().clone();
        *h.vault.2.lock().unwrap() = None;
        let state = h.store.abandon_pending_identity().unwrap();
        assert!(state.identity.public_key.is_none() && !state.identity.creation_pending);
        assert!(h.store.pending_creation.is_none());
        assert!(h.store.pending_identity().unwrap().is_none());
        assert_eq!(*h.vault.0.lock().unwrap(), keys_before);
        assert_eq!(*h.vault.1.lock().unwrap(), phrases_before);
        let accounts: Vec<String> = h
            .store
            .db
            .prepare("SELECT pubkey FROM accounts")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(accounts, [established.clone()]);
        let state = h.store.create_identity().unwrap();
        assert_ne!(
            state.identity.public_key.as_deref(),
            Some(unfinished.as_str())
        );
        let value: String = h
            .store
            .db
            .query_row(
                "SELECT value FROM accounts WHERE pubkey=?1",
                [&established],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&value).unwrap(),
            account_before
        );
    }
    #[test]
    fn identity_abandon_rejects_active_established_and_nonempty_accounts_without_deleting_anything()
    {
        for guard in [
            "active",
            "activated",
            "exported",
            "onboarded",
            "terms",
            "profile",
            "nip05",
            "events",
            "outbox",
            "drafts",
            "active_config",
        ] {
            let mut h = Harness::new();
            *h.vault.2.lock().unwrap() = Some("put_phrase");
            assert!(h.store.create_identity().is_err());
            *h.vault.2.lock().unwrap() = None;
            let public = h.store.pending_identity().unwrap().unwrap();
            let value: String = h
                .store
                .db
                .query_row(
                    "SELECT value FROM accounts WHERE pubkey=?1",
                    [&public],
                    |r| r.get(0),
                )
                .unwrap();
            let mut account: Account = serde_json::from_str(&value).unwrap();
            match guard {
                "active" => {
                    h.store.activate(Keys::generate(), false).unwrap();
                }
                "activated" => account.creation_pending = false,
                "exported" => account.exported = true,
                "onboarded" => account.onboarded = true,
                "terms" => {
                    account.terms = Some(Consent {
                        version: TERMS_VERSION.into(),
                        timestamp: crate::now(),
                        pubkey: public.clone(),
                        license: LICENSE_URL.into(),
                    })
                }
                "profile" => account.profile = Some(profile()),
                "nip05" => account.nip05.revision = 1,
                "events" => {
                    h.store
                        .db
                        .execute("INSERT INTO events VALUES(?1,'event','{}')", [&public])
                        .unwrap();
                }
                "outbox" => {
                    h.store
                        .db
                        .execute(
                            "INSERT INTO outbox VALUES(?1,'job',NULL,'{}','{}')",
                            [&public],
                        )
                        .unwrap();
                }
                "drafts" => {
                    h.store
                        .db
                        .execute("INSERT INTO drafts VALUES(?1,'draft','{}')", [&public])
                        .unwrap();
                }
                "active_config" => {
                    h.store
                        .db
                        .execute("INSERT INTO config VALUES('active',?1)", [&public])
                        .unwrap();
                }
                _ => unreachable!(),
            }
            h.store
                .db
                .execute(
                    "UPDATE accounts SET value=?1 WHERE pubkey=?2",
                    params![serde_json::to_string(&account).unwrap(), public],
                )
                .unwrap();
            let keys_before = h.vault.0.lock().unwrap().clone();
            let phrases_before = h.vault.1.lock().unwrap().clone();
            let active_before = h.store.active.clone();
            assert!(h.store.abandon_pending_identity().is_err(), "{guard}");
            assert_eq!(h.store.active, active_before);
            assert_eq!(
                h.store.pending_identity().unwrap().as_deref(),
                Some(public.as_str())
            );
            let value_after: String = h
                .store
                .db
                .query_row(
                    "SELECT value FROM accounts WHERE pubkey=?1",
                    [&public],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&value_after).unwrap(),
                serde_json::to_value(account).unwrap()
            );
            assert_eq!(*h.vault.0.lock().unwrap(), keys_before);
            assert_eq!(*h.vault.1.lock().unwrap(), phrases_before);
        }
    }
    #[test]
    fn identity_database_activation_failure_keeps_the_verified_key_and_phrase_for_retry() {
        let mut h = Harness::new();
        h.store.db.execute_batch("CREATE TRIGGER reject_active BEFORE INSERT ON config WHEN NEW.key='active' BEGIN SELECT RAISE(ABORT,'test activation failure'); END;").unwrap();
        assert!(h.store.create_identity().is_err());
        assert!(h.store.active.is_none() && h.store.keys.is_none());
        let public: String = h
            .store
            .db
            .query_row(
                "SELECT value FROM config WHERE key='pending_identity'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let keys = h.vault.0.lock().unwrap().clone();
        let phrases = h.vault.1.lock().unwrap().clone();
        assert_eq!(keys.len(), 1);
        assert_eq!(phrases.len(), 1);
        assert!(h.store.create_identity().is_err());
        h.store
            .db
            .execute_batch("DROP TRIGGER reject_active")
            .unwrap();
        assert_eq!(
            h.store.create_identity().unwrap().identity.public_key,
            Some(public.clone())
        );
        assert_eq!(*h.vault.0.lock().unwrap(), keys);
        assert_eq!(*h.vault.1.lock().unwrap(), phrases);
        assert_eq!(
            h.store
                .reveal_identity(&public)
                .unwrap()
                .recovery_phrase
                .as_ref(),
            phrases.get(&public)
        );
        let pending: bool = h
            .store
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM config WHERE key='pending_identity')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!pending);
    }
    #[test]
    fn identity_backup_has_genuine_phrase_and_marks_exported_only_after_successful_write() {
        let mut h = Harness::new();
        h.store.create_identity().unwrap();
        let reveal = h.store.reveal_identity(&h.store.public().unwrap()).unwrap();
        let shared = Mutex::new(h.store);
        *h.vault.2.lock().unwrap() = Some("get_key");
        assert!(!Store::export_key_shared(&shared, || {
            assert!(shared.try_lock().is_ok());
            Ok(None)
        })
        .unwrap());
        *h.vault.2.lock().unwrap() = None;
        assert!(!shared.lock().unwrap().account().unwrap().exported);
        let target = h.dir.path().join("backup.txt");
        std::fs::create_dir(&target).unwrap();
        assert!(Store::export_key_shared(&shared, || Ok(Some(target.clone()))).is_err());
        assert!(!shared.lock().unwrap().account().unwrap().exported);
        std::fs::remove_dir(&target).unwrap();
        std::fs::write(&target, "previous backup").unwrap();
        assert!(Store::export_key_shared(&shared, || Ok(Some(target.clone()))).unwrap());
        let text = std::fs::read_to_string(&target).unwrap();
        assert!(text.contains(&reveal.nsec) && text.contains(&reveal.npub));
        assert!(text.contains(reveal.recovery_phrase.as_deref().unwrap()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(target).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert!(shared.lock().unwrap().account().unwrap().exported);
        h.store = shared.into_inner().unwrap();
    }
    #[test]
    fn identity_export_dialog_rejects_session_changes_before_any_secret_read_or_write() {
        for change in [
            "logout",
            "different_identity",
            "same_identity",
            "unlock",
            "locked",
        ] {
            let mut h = Harness::new();
            h.store.create_identity().unwrap();
            let public = h.store.public().unwrap();
            let nsec = h.store.reveal_identity(&public).unwrap().nsec.clone();
            let shared = Mutex::new(h.store);
            let target = h.dir.path().join("backup.txt");
            std::fs::write(&target, "previous backup").unwrap();
            let error = Store::export_key_shared(&shared, || {
                let mut store = shared.try_lock().expect("dialog must not hold Store mutex");
                match change {
                    "locked" => store.keys = None,
                    "logout" => {
                        store.logout()?;
                    }
                    "different_identity" => {
                        store.logout()?;
                        store.create_identity()?;
                    }
                    "same_identity" => {
                        store.logout()?;
                        store.login_identity(&nsec, "")?;
                    }
                    "unlock" => {
                        store.unlock_identity()?;
                    }
                    _ => unreachable!(),
                }
                // Session/lock checks must reject even if the vault becomes unavailable.
                *h.vault.2.lock().unwrap() = Some("get_key");
                Ok(Some(target.clone()))
            })
            .unwrap_err()
            .to_string();
            assert!(
                error.contains("session changed") || error.contains("Unlock"),
                "{error}"
            );
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "previous backup");
            let store = shared.lock().unwrap();
            let accounts: Vec<String> = store
                .db
                .prepare("SELECT value FROM accounts")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap();
            assert!(accounts
                .iter()
                .all(|value| !serde_json::from_str::<Account>(value).unwrap().exported));
        }
    }
    #[test]
    fn profile_fetch_preserves_unknown_metadata_and_zero_repeat_writes() {
        let mut h = Harness::new();
        h.ready();
        let keys = h.store.unlocked().unwrap();
        let event = EventBuilder::new(Kind::Metadata, json!({"name":"Old","about":"Keep exactly","nip05":"agency@example.be","future":{"a":[1,2]},"picture":"https://cdn.agency.be/old.jpg"}).to_string()).custom_created_at(Timestamp::from(crate::now()+2)).sign_with_keys(keys).unwrap();
        h.data.lock().unwrap().events.push(event);
        let state = h.store.save_profile(profile(), false).unwrap();
        assert!(state.onboarded);
        let sent = h.data.lock().unwrap().sent.last().unwrap().clone();
        let metadata: Value = serde_json::from_str(&sent.content).unwrap();
        assert_eq!(metadata["about"], "Keep exactly");
        assert_eq!(metadata["nip05"], "agency@example.be");
        assert_eq!(metadata["future"]["a"], json!([1, 2]));
        let count = h.data.lock().unwrap().sent.len();
        h.store.save_profile(profile(), false).unwrap();
        assert_eq!(h.data.lock().unwrap().sent.len(), count);
    }
    #[test]
    fn zero_repeat_one_edit_selected_only_and_existing_extras_untouched() {
        let mut h = Harness::new();
        h.ready();
        let one = h.seed("one");
        let extra = h.seed("extra");
        let unchanged = nostr::parse(&one).unwrap();
        assert!(h
            .store
            .edit_listing(unchanged.clone())
            .unwrap()
            .changes
            .is_empty());
        let mut edited = unchanged;
        edited.title = "One title edit".into();
        h.store.edit_listing(edited).unwrap();
        h.store.edit_listing(listing("new-unselected")).unwrap();
        let state = h.approve("one");
        assert_eq!(h.data.lock().unwrap().sent.len(), 1);
        assert_eq!(state.changes.len(), 1);
        assert_eq!(state.changes[0].id, "new-unselected");
        assert_eq!(
            h.store.baseline("extra").unwrap().unwrap().as_json(),
            extra.as_json()
        );
        let latest = h.store.baseline("one").unwrap().unwrap();
        assert_eq!(latest.content, one.content);
        let state = h
            .store
            .edit_listing(nostr::parse(&latest).unwrap())
            .unwrap();
        assert_eq!(state.changes.len(), 1);
        assert_eq!(h.data.lock().unwrap().sent.len(), 1);
    }
    #[test]
    fn immutable_uncertain_delivery_reconciles_then_reuses_identical_id() {
        for accepted_uncertain in [false, true] {
            let mut h = Harness::new();
            h.ready();
            h.store.edit_listing(listing("one")).unwrap();
            {
                let mut data = h.data.lock().unwrap();
                data.uncertain = true;
                data.accepted_uncertain = accepted_uncertain;
            }
            let state = h.approve("one");
            assert_eq!(state.deliveries[0].status, "failed");
            let id = state.deliveries[0].id.clone();
            let raw = h.data.lock().unwrap().sent[0].as_json();
            let state = h.store.retry_deliveries(vec![id.clone()]).unwrap();
            assert_eq!(state.deliveries[0].status, "accepted");
            let data = h.data.lock().unwrap();
            assert_eq!(data.sent.len(), if accepted_uncertain { 1 } else { 2 });
            assert!(data
                .sent
                .iter()
                .all(|e| e.id.to_hex() == id && e.as_json() == raw));
            assert!(data.queries.iter().any(|q| q["ids"] == json!([id])));
            assert!(h
                .store
                .db
                .execute("UPDATE outbox SET raw='changed'", [])
                .is_err());
        }
    }
    #[test]
    fn rejected_event_is_explicit_and_never_accepted() {
        let mut h = Harness::new();
        h.ready();
        h.store.edit_listing(listing("one")).unwrap();
        h.data.lock().unwrap().rejected = true;
        let state = h.approve("one");
        assert_eq!(state.deliveries[0].status, "rejected");
        assert!(state.deliveries[0]
            .error
            .as_ref()
            .unwrap()
            .contains("restricted"));
        assert!(h.store.baseline("one").unwrap().is_none());
    }
    #[test]
    fn publish_progress_tracks_real_work_and_returns_the_terminal_snapshot() {
        let mut h = Harness::new();
        h.ready();
        for id in ["one", "two"] {
            let mut item = listing(id);
            item.title = id.into();
            h.store.edit_listing(item).unwrap();
        }
        let approvals = h
            .store
            .client_state()
            .unwrap()
            .changes
            .into_iter()
            .map(|c| Approval {
                id: c.id,
                revision: c.revision,
            })
            .collect();
        let data = h.data.clone();
        let db = Connection::open(h.dir.path().join("client.sqlite3")).unwrap();
        let mut updates = Vec::new();
        let response = h.store.publish_changes_with_progress(approvals, |p| {
            assert_eq!(p.total, 2);
            assert!(p.batch_id.is_empty());
            assert_eq!(
                p.accepted + p.pending_images + p.failed + p.rejected + p.held + p.not_attempted,
                2
            );
            assert_eq!(data.lock().unwrap().sent.len(), p.processed);
            if p.phase == PublishPhase::Preparing {
                assert_eq!(p.processed, 0);
                assert!(p.outcomes.iter().all(|o| o.event_id.is_none()));
            } else {
                let queued: usize = db
                    .query_row(
                        "SELECT count(*) FROM outbox WHERE listing_id != '@profile'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(
                    queued, 2,
                    "the whole selection is queued before the first send"
                );
                assert!(p
                    .outcomes
                    .iter()
                    .all(|o| o.event_id.as_ref() == Some(&o.id)));
            }
            updates.push(p);
        });
        assert_eq!(updates.last(), Some(&response.summary));
        assert_eq!(response.summary.phase, PublishPhase::Complete);
        assert_eq!(response.summary.accepted, 2);
        assert_eq!(response.summary.processed, 2);
        assert!(response.state.unwrap().changes.is_empty());
        assert!(updates
            .iter()
            .any(|p| p.phase == PublishPhase::Publishing && p.processed == 0));
        assert!(updates
            .iter()
            .any(|p| p.phase == PublishPhase::Publishing && p.processed == 1));
    }
    #[test]
    fn publish_summary_keeps_mixed_outcomes_and_exposes_pending_delivery_blockers() {
        let mut h = Harness::new();
        h.ready();
        let image = h.store.cache.test_image(vec![1, 2, 3]);
        std::fs::copy(
            h.dir.path().join("images/source-test.json"),
            h.dir.path().join(format!(
                "images/source-{}.json",
                crate::media::hash(image.url.as_bytes())
            )),
        )
        .unwrap();
        for id in ["accepted", "failed", "rejected", "pending-images"] {
            let mut item = listing(id);
            item.title = id.into();
            if id == "pending-images" {
                item.images.push(image.url.clone());
            }
            h.store.edit_listing(item).unwrap();
        }
        let approvals = h
            .store
            .client_state()
            .unwrap()
            .changes
            .into_iter()
            .map(|c| Approval {
                id: c.id,
                revision: c.revision,
            })
            .collect();
        let data = h.data.clone();
        let response = h.store.publish_changes_with_progress(approvals, |p| {
            if p.phase == PublishPhase::Publishing && p.message == "Publishing listing and images" {
                let mut data = data.lock().unwrap();
                data.uncertain = p.current_title.as_deref() == Some("failed");
                data.rejected = p.current_title.as_deref() == Some("rejected");
                data.image_failure = p.current_title.as_deref() == Some("pending-images");
            }
        });
        let summary = response.summary;
        assert_eq!(summary.phase, PublishPhase::Failed);
        assert_eq!(
            (
                summary.total,
                summary.processed,
                summary.accepted,
                summary.failed,
                summary.rejected,
                summary.pending_images,
                summary.held,
                summary.not_attempted
            ),
            (4, 4, 1, 1, 1, 1, 0, 0)
        );
        assert_eq!(
            summary
                .outcomes
                .iter()
                .map(|o| o.status)
                .collect::<Vec<_>>(),
            vec![
                PublishStatus::Accepted,
                PublishStatus::Failed,
                PublishStatus::Rejected,
                PublishStatus::PendingImages
            ]
        );
        assert!(summary
            .outcomes
            .iter()
            .all(|o| o.event_id.as_ref() == Some(&o.id)));
        assert!(summary.outcomes[1..].iter().all(|o| o.error.is_some()));
        let state = response.state.unwrap();
        let failed = state.changes.iter().find(|c| c.id == "failed").unwrap();
        assert!(failed.can_publish);
        assert_eq!(
            failed.publication_blocker.as_deref(),
            Some("pending-delivery")
        );
        let rejected = state.changes.iter().find(|c| c.id == "rejected").unwrap();
        assert_eq!(rejected.publication_blocker, None);

        let mut item = nostr::parse(&h.store.baseline("pending-images").unwrap().unwrap()).unwrap();
        item.title = "An edit while images are pending".into();
        let state = h.store.edit_listing(item).unwrap();
        let change = state
            .changes
            .iter()
            .find(|c| c.id == "pending-images")
            .unwrap();
        assert!(change.can_publish);
        assert_eq!(
            change.publication_blocker.as_deref(),
            Some("pending-delivery")
        );
        assert!(h
            .store
            .publish_changes(vec![Approval {
                id: change.id.clone(),
                revision: change.revision.clone(),
            }])
            .is_err());
        let sent = h.data.lock().unwrap().sent.len();
        let state = h
            .store
            .retry_deliveries(vec![summary.outcomes[3].id.clone()])
            .unwrap();
        assert_eq!(
            h.data.lock().unwrap().sent.len(),
            sent,
            "image retry must not resend"
        );
        assert_eq!(
            state
                .changes
                .iter()
                .find(|c| c.id == "pending-images")
                .unwrap()
                .publication_blocker,
            None
        );
    }
    #[test]
    fn publish_summary_reports_approval_holds_without_sending_any_selection() {
        for invalid in ["stale", "duplicate", "missing", "issues"] {
            let mut h = Harness::new();
            h.ready();
            for id in ["one", "two"] {
                h.store.edit_listing(listing(id)).unwrap();
            }
            let mut approvals: Vec<_> = h
                .store
                .client_state()
                .unwrap()
                .changes
                .into_iter()
                .map(|c| Approval {
                    id: c.id,
                    revision: c.revision,
                })
                .collect();
            match invalid {
                "stale" => approvals[1].revision = "obsolete".into(),
                "duplicate" => approvals[1] = approvals[0].clone(),
                "missing" => approvals[1].id = "missing".into(),
                "issues" => {
                    let mut draft = h.store.draft("two").unwrap().unwrap();
                    draft
                        .change
                        .draft
                        .warnings
                        .push("Conflicting source values: reference".into());
                    draft.change.can_publish = false;
                    h.store.save_draft(&draft).unwrap();
                }
                _ => unreachable!(),
            }
            let legacy_approvals = approvals.clone();
            let response = h.store.publish_changes_with_progress(approvals, |_| {});
            assert_eq!(response.summary.phase, PublishPhase::Failed);
            assert_eq!(
                (
                    response.summary.processed,
                    response.summary.accepted,
                    response.summary.held,
                    response.summary.not_attempted
                ),
                (0, 0, 1, 1)
            );
            assert!(response.summary.outcomes[1].error.is_some());
            assert!(response
                .summary
                .outcomes
                .iter()
                .all(|o| o.event_id.is_none()));
            assert!(response.state.is_some());
            assert!(h.store.publish_changes(legacy_approvals).is_err());
            assert!(h.data.lock().unwrap().sent.is_empty());
        }
    }
    #[test]
    fn publish_summary_reports_remote_and_preparation_holds_as_unsent() {
        for preparation in [false, true] {
            let mut h = Harness::new();
            h.ready();
            h.store.edit_listing(listing("one")).unwrap();
            h.store.edit_listing(listing("two")).unwrap();
            if preparation {
                // Exercise a saved approval whose source image cannot be prepared,
                // without relying on DNS or a live image host.
                let mut draft = h.store.draft("two").unwrap().unwrap();
                draft.change.draft.images.push("not-an-image-url".into());
                h.store.save_draft(&draft).unwrap();
            } else {
                let event =
                    nostr::sign(&listing("two"), None, h.store.unlocked().unwrap()).unwrap();
                h.data.lock().unwrap().events.push(event);
            }
            let approvals = h
                .store
                .client_state()
                .unwrap()
                .changes
                .into_iter()
                .map(|c| Approval {
                    id: c.id,
                    revision: c.revision,
                })
                .collect();
            let response = h.store.publish_changes_with_progress(approvals, |_| {});
            assert_eq!(response.summary.phase, PublishPhase::Failed);
            assert_eq!(
                (
                    response.summary.processed,
                    response.summary.accepted,
                    response.summary.held,
                    response.summary.not_attempted
                ),
                (0, 0, 1, 1)
            );
            assert_eq!(response.summary.outcomes[1].id, "two");
            assert!(response.summary.outcomes[1].error.is_some());
            assert!(response
                .summary
                .outcomes
                .iter()
                .all(|o| o.event_id.is_none()));
            assert!(
                !response
                    .state
                    .unwrap()
                    .changes
                    .iter()
                    .find(|c| c.id == "two")
                    .unwrap()
                    .can_publish
            );
            assert!(h.data.lock().unwrap().sent.is_empty());
            assert_eq!(
                h.store.rows::<Pending>("outbox").unwrap().len(),
                1,
                "only the unrelated profile exists"
            );
        }
    }
    #[test]
    fn publish_summary_preserves_partial_work_and_queued_unattempted_retry_ids() {
        let mut h = Harness::new();
        h.ready();
        for id in ["one", "two", "three"] {
            h.store.edit_listing(listing(id)).unwrap();
        }
        let approvals = h
            .store
            .client_state()
            .unwrap()
            .changes
            .into_iter()
            .map(|c| Approval {
                id: c.id,
                revision: c.revision,
            })
            .collect();
        let db = Connection::open(h.dir.path().join("client.sqlite3")).unwrap();
        let mut injected = false;
        let response = h.store.publish_changes_with_progress(approvals, |p| {
            if !injected && p.processed == 1 {
                db.execute_batch("CREATE TRIGGER fail_second BEFORE UPDATE ON outbox
                    WHEN NEW.listing_id='two' BEGIN SELECT RAISE(ABORT,'storage unavailable'); END;").unwrap();
                injected = true;
            }
        });
        assert!(injected);
        assert_eq!(response.summary.phase, PublishPhase::Failed);
        assert_eq!(
            (
                response.summary.processed,
                response.summary.accepted,
                response.summary.failed,
                response.summary.not_attempted
            ),
            (2, 1, 1, 1)
        );
        assert_eq!(
            response.summary.outcomes[2].status,
            PublishStatus::NotAttempted
        );
        assert!(response
            .summary
            .outcomes
            .iter()
            .all(|o| o.event_id.as_ref() == Some(&o.id)));
        assert_eq!(h.data.lock().unwrap().sent.len(), 1);
        db.execute_batch("DROP TRIGGER fail_second").unwrap();
        let retry_ids: Vec<_> = response.summary.outcomes[1..]
            .iter()
            .map(|o| o.id.clone())
            .collect();
        let state = h.store.retry_deliveries(retry_ids.clone()).unwrap();
        assert!(retry_ids.iter().all(|id| state
            .deliveries
            .iter()
            .any(|d| d.id == *id && d.status == "accepted")));
    }
    #[test]
    fn publish_summary_is_authoritative_beyond_the_delivery_history_cap_without_a_listener() {
        let mut h = Harness::new();
        h.ready();
        for index in 0..205 {
            h.store
                .edit_listing(listing(&format!("batch-{index}")))
                .unwrap();
        }
        let approvals = h
            .store
            .client_state()
            .unwrap()
            .changes
            .into_iter()
            .map(|c| Approval {
                id: c.id,
                revision: c.revision,
            })
            .collect();
        let response = h.store.publish_changes_with_progress(approvals, |_| {});
        assert_eq!(response.summary.phase, PublishPhase::Complete);
        assert_eq!(
            (
                response.summary.total,
                response.summary.processed,
                response.summary.accepted
            ),
            (205, 205, 205)
        );
        assert_eq!(response.summary.outcomes.len(), 205);
        let state = response.state.unwrap();
        assert_eq!(state.deliveries.len(), 200);
        assert!(state.changes.is_empty());
        assert!(response
            .summary
            .outcomes
            .iter()
            .all(|o| o.status == PublishStatus::Accepted && o.error.is_none()));
        assert!(!state
            .deliveries
            .iter()
            .any(|d| d.id == response.summary.outcomes[0].id));
        assert_eq!(h.data.lock().unwrap().sent.len(), 205);
    }
    #[test]
    fn publish_summary_survives_terms_and_final_state_read_failures() {
        let mut h = Harness::new();
        h.store.create_identity().unwrap();
        h.store.edit_listing(listing("one")).unwrap();
        let change = h.store.client_state().unwrap().changes.remove(0);
        let response = h.store.publish_changes_with_progress(
            vec![Approval {
                id: change.id,
                revision: change.revision,
            }],
            |_| {},
        );
        assert_eq!(response.summary.phase, PublishPhase::Failed);
        assert_eq!(response.summary.not_attempted, 1);
        assert!(response.summary.message.contains("acceptance"));
        assert!(response.state.is_some());

        let mut h = Harness::new();
        h.ready();
        h.store.edit_listing(listing("one")).unwrap();
        let change = h.store.client_state().unwrap().changes.remove(0);
        let public = h.store.public().unwrap();
        let mut terminal = None;
        let db = Connection::open(h.dir.path().join("client.sqlite3")).unwrap();
        let response = h.store.publish_changes_with_progress(
            vec![Approval {
                id: change.id,
                revision: change.revision,
            }],
            |p| {
                if p.phase == PublishPhase::Publishing && p.processed == 1 {
                    db.execute(
                        "INSERT OR REPLACE INTO scans VALUES(?1,'invalid','[]',NULL)",
                        [&public],
                    )
                    .unwrap();
                }
                terminal = Some(p);
            },
        );
        assert_eq!(terminal.as_ref(), Some(&response.summary));
        assert_eq!(response.summary.phase, PublishPhase::Failed);
        assert_eq!(
            (
                response.summary.total,
                response.summary.processed,
                response.summary.accepted
            ),
            (1, 1, 1)
        );
        assert!(response.state.is_none());
    }
    #[test]
    fn remote_conflict_holds_all_selected_events_before_any_send() {
        let mut h = Harness::new();
        h.ready();
        let old = h.seed("one");
        let mut edited = nostr::parse(&old).unwrap();
        edited.title = "Local".into();
        h.store.edit_listing(edited).unwrap();
        h.store.edit_listing(listing("two")).unwrap();
        let mut remote = nostr::parse(&old).unwrap();
        remote.title = "Remote".into();
        let newer = nostr::sign(&remote, Some(&old), h.store.unlocked().unwrap()).unwrap();
        h.data.lock().unwrap().events.push(newer);
        let approvals = h
            .store
            .client_state()
            .unwrap()
            .changes
            .into_iter()
            .map(|c| Approval {
                id: c.id,
                revision: c.revision,
            })
            .collect();
        let state = h.store.publish_changes(approvals).unwrap();
        assert!(h.data.lock().unwrap().sent.is_empty());
        assert!(
            !state
                .changes
                .iter()
                .find(|c| c.id == "one")
                .unwrap()
                .can_publish
        );
    }
    #[test]
    fn accepted_listing_precedes_images_and_pending_retry_does_not_resign() {
        let mut h = Harness::new();
        h.ready();
        let job = h.store.cache.test_image(vec![1, 2, 3]);
        let mut l = listing("one");
        l.images.push(job.url.clone());
        let event = nostr::sign(&l, None, h.store.unlocked().unwrap()).unwrap();
        let pending = Pending {
            title: l.title.clone(),
            target: h.store.settings.relay_url.clone(),
            blossom: h.store.settings.blossom_url.clone(),
            listing: Some(l),
            profile: None,
            source: None,
            images: vec![job.clone()],
            done: HashSet::new(),
            attempted: false,
            accepted: false,
            baseline_id: None,
            revision: "r".into(),
            status: "failed".into(),
            error: None,
        };
        h.store.queue(&event, "one", &pending).unwrap();
        h.data.lock().unwrap().image_failure = true;
        h.store.deliver(&event.id.to_hex()).unwrap();
        let state = h.store.client_state().unwrap();
        assert_eq!(state.deliveries[0].status, "pending-images");
        let before: String = h
            .store
            .db
            .query_row(
                "SELECT value FROM outbox WHERE id=?1",
                [event.id.to_hex()],
                |r| r.get(0),
            )
            .unwrap();
        assert!(h.store.cancel_profile_upload(event.id.to_hex()).is_err());
        let unchanged: String = h
            .store
            .db
            .query_row(
                "SELECT value FROM outbox WHERE id=?1",
                [event.id.to_hex()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            unchanged, before,
            "Accepted listing image jobs cannot be cancelled as profile uploads"
        );
        assert!(h.store.has_pending("one").unwrap());
        assert!(h.store.protected().unwrap().contains(&job.digest));
        let state = h.store.retry_deliveries(vec![event.id.to_hex()]).unwrap();
        assert_eq!(state.deliveries[0].status, "accepted");
        let data = h.data.lock().unwrap();
        assert_eq!(data.sent.len(), 1);
        assert_eq!(data.trace[0], format!("event:{}", event.id));
        assert_eq!(data.trace[1], format!("put:{}", job.digest));
        assert_eq!(data.trace[1], data.trace[2]);
    }
    #[test]
    fn retries_never_send_unrelated_failed_jobs() {
        let mut h = Harness::new();
        h.ready();
        h.store.edit_listing(listing("one")).unwrap();
        h.data.lock().unwrap().uncertain = true;
        let state = h.approve("one");
        let failed = state.deliveries[0].id.clone();
        h.store.edit_listing(listing("two")).unwrap();
        h.approve("two");
        let data = h.data.lock().unwrap();
        assert_eq!(data.sent.len(), 2);
        assert_eq!(
            data.sent.iter().filter(|e| e.id.to_hex() == failed).count(),
            1
        );
    }
    #[test]
    fn scan_is_preview_only_keeps_last_complete_inventory_and_missing_extras() {
        let mut h = Harness::new();
        h.ready();
        let extra = h.seed("extra");
        let one = listing("web-one");
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![one.clone()],
                report: ScanReport {
                    complete: true,
                    pages_discovered: 3,
                    pages_scanned: 3,
                    listing_pages: 1,
                    errors: vec![],
                },
                ..Default::default()
            })
            .unwrap();
        assert_eq!(h.store.client_state().unwrap().changes.len(), 1);
        assert!(h.data.lock().unwrap().sent.is_empty());
        h.store
            .ingest_scan(crate::scrape::Scan {
                report: ScanReport {
                    complete: false,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        let complete: String = h
            .store
            .db
            .query_row("SELECT complete_inventory FROM scans", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<Listing>>(&complete).unwrap()[0],
            one
        );
        assert_eq!(
            h.store.baseline("extra").unwrap().unwrap().as_json(),
            extra.as_json()
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn legacy_reader_edit_does_not_require_new_profile_facts() {
        let mut h = Harness::new();
        h.ready();
        let keys = h.store.unlocked().unwrap();
        let old = EventBuilder::new(Kind::Custom(30402), "Legacy body")
            .tags([
                Tag::parse(["d", "legacy"]).unwrap(),
                Tag::parse(["title", "Legacy"]).unwrap(),
                Tag::parse(["future", "keep", "all", "extras"]).unwrap(),
            ])
            .sign_with_keys(keys)
            .unwrap();
        h.store.save_event(&old).unwrap();
        h.data.lock().unwrap().events.push(old.clone());
        let mut edited = nostr::parse(&old).unwrap();
        edited.title = "Edited".into();
        let state = h.store.edit_listing(edited).unwrap();
        assert!(state.changes[0].can_publish);
        h.approve("legacy");
        let sent = h.data.lock().unwrap().sent[0].clone();
        assert!(!nostr::tags(&sent).iter().any(|t| t[0] == "vastgoed-schema"));
        assert!(nostr::tags(&sent).contains(&vec![
            "future".into(),
            "keep".into(),
            "all".into(),
            "extras".into()
        ]));
    }
    #[test]
    fn unrelated_legacy_edit_preserves_noncanonical_price_and_live_urls_without_fetch() {
        let mut h = Harness::new();
        h.ready();
        let old = EventBuilder::new(Kind::Custom(30402), "Legacy body")
            .tags([
                Tag::parse(["d", "legacy"]).unwrap(),
                Tag::parse(["title", "Old"]).unwrap(),
                Tag::parse([
                    "price",
                    "12.00",
                    "FUTURE_CURRENCY",
                    "future-period",
                    "extra",
                ])
                .unwrap(),
                Tag::parse([
                    "image",
                    "https://cdn.agency.be/existing.jpg",
                    "800x600",
                    "extra",
                ])
                .unwrap(),
                Tag::parse(["image", "http://legacy.agency.be/old.jpg"]).unwrap(),
            ])
            .sign_with_keys(h.store.unlocked().unwrap())
            .unwrap();
        h.store.save_event(&old).unwrap();
        h.data.lock().unwrap().events.push(old.clone());
        let mut edit = nostr::parse(&old).unwrap();
        edit.title = "One title edit".into();
        let state = h.store.edit_listing(edit).unwrap();
        assert!(state.changes[0].can_publish);
        h.approve("legacy");
        let data = h.data.lock().unwrap();
        assert_eq!(data.sent.len(), 1);
        assert!(data.trace.iter().all(|s| !s.starts_with("put:")));
        let mut expected = nostr::tags(&old);
        expected[1][1] = "One title edit".into();
        assert_eq!(nostr::tags(&data.sent[0]), expected);
    }
    #[test]
    fn complete_website_repeat_makes_zero_writes_and_single_price_change_is_a_diff() {
        let mut h = Harness::new();
        h.ready();
        h.seed("extra");
        let source = listing("web-one");
        let scan = || crate::scrape::Scan {
            listings: vec![source.clone()],
            report: ScanReport {
                complete: true,
                ..Default::default()
            },
            ..Default::default()
        };
        h.store.ingest_scan(scan()).unwrap();
        h.approve("web-one");
        assert_eq!(h.data.lock().unwrap().sent.len(), 1);
        h.store.ingest_scan(scan()).unwrap();
        assert!(h.store.client_state().unwrap().changes.is_empty());
        let mut changed = scan();
        changed.listings[0].price.as_mut().unwrap().amount = "260000.25".into();
        h.store.ingest_scan(changed).unwrap();
        let state = h.store.client_state().unwrap();
        assert_eq!(state.changes.len(), 1);
        assert_eq!(state.changes[0].fields.len(), 1);
        assert_eq!(state.changes[0].fields[0].field, "price");
        assert_eq!(h.data.lock().unwrap().sent.len(), 1);
        h.approve("web-one");
        assert_eq!(h.data.lock().unwrap().sent.len(), 2);
        assert!(h.store.baseline("extra").unwrap().is_some());
    }
    #[test]
    fn language_chosen_is_false_until_even_unchanged_defaults_are_saved() {
        let mut h = Harness::new();
        let state = h.store.client_state().unwrap();
        assert_eq!(state.settings, Settings::default());
        assert!(!state.language_chosen);
        let json = serde_json::to_value(&state).unwrap();
        assert_eq!(json["languageChosen"], false);
        assert!(json.get("language_chosen").is_none());
        assert_eq!(
            json["settings"],
            json!({
                "relayUrl": "wss://relay.vastgoed.net",
                "profileRelayUrl": "wss://relay.damus.io",
                "blossomUrl": "https://blossom.vastgoed.net",
                "language": "nl"
            })
        );

        let state = h.store.save_settings(state.settings).unwrap();
        assert!(state.language_chosen);
        assert_eq!(state.settings, Settings::default());
        assert_eq!(
            serde_json::to_value(&state).unwrap()["languageChosen"],
            true
        );
        assert!(h.store.client_state().unwrap().language_chosen);
    }
    #[test]
    fn language_chosen_stays_false_after_settings_validation_failures() {
        let mut h = Harness::new();
        for field in [
            "relay",
            "profile_relay",
            "blossom",
            "blossom_path",
            "language",
        ] {
            let mut settings = Settings::default();
            match field {
                "relay" => settings.relay_url = "http://relay.example.com".into(),
                "profile_relay" => settings.profile_relay_url = "http://relay.example.com".into(),
                "blossom" => settings.blossom_url = "http://blossom.example.com".into(),
                "blossom_path" => settings.blossom_url = "https://blossom.example.com/path".into(),
                "language" => settings.language = "es".into(),
                _ => unreachable!(),
            }
            assert!(h.store.save_settings(settings).is_err(), "{field}");
            let state = h.store.client_state().unwrap();
            assert!(!state.language_chosen, "{field}");
            assert_eq!(state.settings, Settings::default());
        }
    }
    #[test]
    fn language_chosen_uses_existing_settings_and_survives_logout_and_reopen() {
        for language in ["nl", "fr", "en", "de"] {
            let h = Harness::new();
            let settings = Settings {
                language: language.into(),
                ..Settings::default()
            };
            h.store
                .db
                .execute(
                    "INSERT INTO config VALUES('settings',?1)",
                    [serde_json::to_string(&settings).unwrap()],
                )
                .unwrap();
            assert!(h.store.client_state().unwrap().language_chosen);
            for _ in 0..2 {
                let mut reopened = Store::init(
                    Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
                    Cache::new(h.dir.path().join("images")).unwrap(),
                    Box::new(h.vault.clone()),
                    Box::new(FakeRelay(h.data.clone())),
                    Box::new(FakeUploader(h.data.clone())),
                )
                .unwrap();
                let state = reopened.client_state().unwrap();
                assert!(state.language_chosen);
                assert_eq!(state.settings, settings);
                assert!(reopened.create_identity().unwrap().language_chosen);
                let state = reopened.logout().unwrap();
                assert!(state.language_chosen);
                assert!(state.identity.public_key.is_none());
                assert_eq!(state.settings, settings);
            }
            let data = h.data.lock().unwrap();
            assert!(data.queries.is_empty());
            assert!(data.sent.is_empty());
        }
    }
    #[test]
    fn changed_delivery_targets_invalidate_old_approvals() {
        let mut h = Harness::new();
        h.ready();
        h.store.edit_listing(listing("one")).unwrap();
        let before = h.store.client_state().unwrap().changes.remove(0);
        let mut settings = h.store.settings.clone();
        settings.relay_url = "wss://another.agency.be".into();
        let state = h.store.save_settings(settings).unwrap();
        assert_ne!(before.revision, state.changes[0].revision);
        assert!(h
            .store
            .publish_changes(vec![Approval {
                id: before.id,
                revision: before.revision
            }])
            .is_err());
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn new_database_never_reads_migrates_or_deletes_the_prototype_database() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("inventory.sqlite3");
        std::fs::write(&old, b"untouched old user data, not a current database").unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert!(store.client_state().unwrap().identity.public_key.is_none());
        assert!(dir.path().join("client.sqlite3").is_file());
        assert_eq!(
            std::fs::read(old).unwrap(),
            b"untouched old user data, not a current database"
        );
    }
    #[test]
    fn persisted_account_reopens_locked_without_automatic_key_store_access_or_writes() {
        let mut h = Harness::new();
        h.ready();
        let public = h.store.public().unwrap();
        let reopened = Store::init(
            Connection::open(h.dir.path().join("client.sqlite3")).unwrap(),
            Cache::new(h.dir.path().join("images")).unwrap(),
            Box::new(h.vault.clone()),
            Box::new(FakeRelay(h.data.clone())),
            Box::new(FakeUploader(h.data.clone())),
        )
        .unwrap();
        let state = reopened.client_state().unwrap();
        assert_eq!(state.identity.public_key.as_deref(), Some(public.as_str()));
        assert!(
            state.identity.locked
                && state.identity.key_exported
                && state.terms_accepted
                && state.onboarded
        );
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn own_discovery_includes_accepted_future_seconds_but_never_other_authors() {
        let mut h = Harness::new();
        h.ready();
        let event = EventBuilder::new(Kind::Custom(30402), "Body")
            .tags([
                Tag::parse(["d", "future"]).unwrap(),
                Tag::parse(["title", "Future"]).unwrap(),
            ])
            .custom_created_at(Timestamp::from(crate::now() + 60))
            .sign_with_keys(h.store.unlocked().unwrap())
            .unwrap();
        let other = EventBuilder::new(Kind::Custom(30402), "Body")
            .tags([Tag::parse(["d", "other"]).unwrap()])
            .sign_with_keys(&Keys::generate())
            .unwrap();
        h.data.lock().unwrap().events.extend([event, other]);
        let state = h.store.load_listings().unwrap();
        assert_eq!(state.listings.len(), 1);
        assert_eq!(state.listings[0].id, "future");
        assert!(state.changes.is_empty());
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn retrying_an_accepted_profile_is_a_noop_not_a_local_profile_rollback() {
        let mut h = Harness::new();
        h.ready();
        let old = h.store.client_state().unwrap().deliveries[0].id.clone();
        let mut newer = profile();
        newer.phone = "+32 999".into();
        h.store.save_profile(newer.clone(), false).unwrap();
        let sends = h.data.lock().unwrap().sent.len();
        let state = h.store.retry_deliveries(vec![old]).unwrap();
        assert_eq!(state.profile, Some(newer));
        assert_eq!(h.data.lock().unwrap().sent.len(), sends);
    }
    #[test]
    fn failed_fresh_profile_read_never_blindly_overwrites_cached_or_unknown_metadata() {
        struct RefuseRead;
        impl Relay for RefuseRead {
            fn query(&mut self, _: &str, _: Value) -> Result<Vec<Event>> {
                Err(fail("Profile relay unavailable"))
            }
            fn send(&mut self, _: &str, _: &Event) -> Result<Outcome> {
                panic!("No profile write is authorized after a failed read")
            }
        }
        let mut h = Harness::new();
        h.ready();
        let before = h.store.rows::<Pending>("outbox").unwrap().len();
        h.store.relay = Box::new(RefuseRead);
        let mut edited = profile();
        edited.phone = "+32 999".into();
        assert!(h.store.save_profile(edited, false).is_err());
        assert_eq!(h.store.rows::<Pending>("outbox").unwrap().len(), before);
        assert_eq!(h.store.client_state().unwrap().profile, Some(profile()));
        assert!(h.data.lock().unwrap().sent.is_empty());
    }
    #[test]
    fn signup_uses_the_separate_profile_relay_and_keeps_an_uncertain_signed_event_queued() {
        let mut h = Harness::new();
        h.store.create_identity().unwrap();
        h.store.export_to(&h.dir.path().join("key.txt")).unwrap();
        h.data.lock().unwrap().uncertain = true;
        let state = h.store.save_profile(profile(), true).unwrap();
        assert!(!state.onboarded);
        assert!(state.terms_accepted);
        assert_eq!(state.deliveries[0].status, "failed");
        let pending = h.store.rows::<Pending>("outbox").unwrap().remove(0);
        assert_eq!(pending.target, "wss://relay.damus.io");
        assert_ne!(pending.target, h.store.settings.relay_url);
        let id = state.deliveries[0].id.clone();
        let original = h.data.lock().unwrap().sent[0].as_json();
        let state = h.store.retry_deliveries(vec![id]).unwrap();
        assert!(state.onboarded);
        assert_eq!(state.profile, Some(profile()));
        assert!(h
            .data
            .lock()
            .unwrap()
            .sent
            .iter()
            .all(|e| e.kind == Kind::Metadata && e.as_json() == original));
    }
    #[test]
    fn accepted_but_unacknowledged_profile_blocks_second_publish_until_exact_id_is_reconciled() {
        let mut h = Harness::new();
        h.store.create_identity().unwrap();
        h.store.export_to(&h.dir.path().join("key.txt")).unwrap();
        {
            let mut data = h.data.lock().unwrap();
            data.uncertain = true;
            data.accepted_uncertain = true;
        }
        let state = h.store.save_profile(profile(), true).unwrap();
        assert!(!state.onboarded);
        assert_eq!(state.deliveries[0].status, "failed");
        let id = state.deliveries[0].id.clone();
        let original = h.data.lock().unwrap().sent[0].as_json();
        let queries = h.data.lock().unwrap().queries.len();
        // The relay already has equal metadata, but Publish must not bypass the outbox.
        for unavailable in [false, true] {
            h.data.lock().unwrap().read_failure = unavailable;
            let error = h.store.save_profile(profile(), false).unwrap_err();
            assert!(error.to_string().contains("retry that exact delivery"));
            assert_eq!(h.data.lock().unwrap().queries.len(), queries);
            let state = h.store.client_state().unwrap();
            assert!(!state.onboarded);
            assert_eq!(state.deliveries.len(), 1);
            assert_eq!(state.deliveries[0].id, id);
            assert_eq!(state.deliveries[0].status, "failed");
        }
        h.data.lock().unwrap().read_failure = false;
        let state = h.store.retry_deliveries(vec![id.clone()]).unwrap();
        assert!(state.onboarded);
        assert_eq!(state.profile, Some(profile()));
        assert_eq!(state.deliveries[0].status, "accepted");
        let data = h.data.lock().unwrap();
        assert_eq!(data.sent.len(), 1, "reconcile by ID, never blindly resend");
        assert_eq!(data.sent[0].as_json(), original);
        assert_eq!(data.queries.last().unwrap()["ids"], json!([id]));
    }
    #[test]
    fn unresolved_profile_remains_retryable_outside_recent_delivery_history() {
        for rejected in [false, true] {
            let mut h = Harness::new();
            h.store.create_identity().unwrap();
            h.store.export_to(&h.dir.path().join("key.txt")).unwrap();
            {
                let mut data = h.data.lock().unwrap();
                data.uncertain = true;
                data.accepted_uncertain = !rejected;
            }
            let state = h.store.save_profile(profile(), true).unwrap();
            let id = state.deliveries[0].id.clone();
            let (raw, value): (String, String) = h
                .store
                .db
                .query_row("SELECT raw,value FROM outbox WHERE id=?1", [&id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            let mut terminal: Pending = serde_json::from_str(&value).unwrap();
            terminal.profile = None;
            terminal.status = "accepted".into();
            terminal.error = None;
            for i in 0..205 {
                terminal.status = if i % 2 == 0 {
                    "cancelled-images"
                } else {
                    "accepted"
                }
                .into();
                h.store
                    .db
                    .execute(
                        "INSERT INTO outbox VALUES(?1,?2,?3,?4,?5)",
                        params![
                            h.store.public().unwrap(),
                            format!("history-{i}"),
                            format!("listing-{i}"),
                            raw,
                            serde_json::to_string(&terminal).unwrap(),
                        ],
                    )
                    .unwrap();
            }
            let state = h.store.client_state().unwrap();
            assert_eq!(state.deliveries.len(), 201);
            let pending = state.deliveries.last().unwrap();
            assert_eq!(pending.id, id);
            assert_eq!(pending.kind, "profile");
            assert_eq!(pending.status, "failed");
            {
                let mut data = h.data.lock().unwrap();
                data.uncertain = false;
                data.rejected = rejected;
            }
            let state = h.store.retry_deliveries(vec![id.clone()]).unwrap();
            assert_eq!(state.onboarded, !rejected);
            let outcome = state.deliveries.iter().find(|d| d.id == id).unwrap();
            assert_eq!(
                outcome.status,
                if rejected { "rejected" } else { "accepted" }
            );
            if rejected {
                assert_eq!(outcome.error.as_deref(), Some("restricted: rejected"));
            }
            assert_eq!(
                state.deliveries.len(),
                201,
                "include this retry's terminal outcome"
            );
            assert_eq!(h.store.client_state().unwrap().deliveries.len(), 200);
        }
    }
}
