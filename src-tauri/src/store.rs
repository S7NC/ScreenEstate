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
    exported: bool,
    terms: Option<Consent>,
    profile: Option<Profile>,
    onboarded: bool,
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

pub struct Store {
    db: Connection,
    cache: Cache,
    active: Option<String>,
    keys: Option<Keys>,
    settings: Settings,
    vault: Box<dyn Vault>,
    relay: Box<dyn Relay>,
    uploader: Box<dyn Uploader>,
    previews: BTreeMap<String, String>,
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
            CREATE TABLE IF NOT EXISTS mappings(pubkey TEXT NOT NULL, source_id TEXT NOT NULL, listing_id TEXT NOT NULL, snapshot TEXT NOT NULL, PRIMARY KEY(pubkey,source_id));
            CREATE TABLE IF NOT EXISTS scans(pubkey TEXT PRIMARY KEY, report TEXT NOT NULL, inventory TEXT NOT NULL, complete_inventory TEXT);
            CREATE TABLE IF NOT EXISTS outbox(pubkey TEXT NOT NULL, id TEXT PRIMARY KEY, listing_id TEXT, raw TEXT NOT NULL, value TEXT NOT NULL);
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
            settings,
            vault,
            relay,
            uploader,
            previews: BTreeMap::new(),
        })
    }
    fn public(&self) -> Result<String> {
        self.active
            .clone()
            .ok_or_else(|| fail("Create or log in to an identity first"))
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
            },
            profile: account.as_ref().and_then(|a| a.profile.clone()),
            settings: self.settings.clone(),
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
            previews: self.previews.clone(),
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
        for draft in self.rows::<Draft>("drafts")? {
            listings.insert(draft.change.listing_id.clone(), draft.change.draft.clone());
            state.changes.push(draft.change);
        }
        state.listings = listings.into_values().collect();
        let mut stmt = self
            .db
            .prepare("SELECT id,value FROM outbox WHERE pubkey=?1 ORDER BY rowid DESC LIMIT 200")?;
        let jobs = stmt
            .query_map([self.public()?], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for (id, value) in jobs {
            let pending: Pending = serde_json::from_str(&value)?;
            state.deliveries.push(Delivery {
                id: id.clone(),
                title: pending.title,
                status: pending.status,
                error: pending.error,
                event_id: Some(id),
            });
        }
        Ok(state)
    }
    fn activate(&mut self, keys: Keys, generated: bool) -> Result<AppState> {
        self.vault.put(&keys)?;
        let public = keys.public_key().to_hex();
        let account = Account {
            generated,
            ..Account::default()
        };
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO accounts VALUES(?1,?2)",
            params![public, serde_json::to_string(&account)?],
        )?;
        tx.execute("INSERT INTO config VALUES('active',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [&public])?;
        tx.commit()?;
        self.keys = Some(keys);
        self.active = Some(public);
        self.previews.clear();
        self.client_state()
    }
    pub fn create_identity(&mut self) -> Result<AppState> {
        if self.active.is_some() {
            return Err(fail(
                "Log out before explicitly creating a different identity",
            ));
        }
        self.activate(Keys::generate(), true)
    }
    pub fn login_identity(&mut self, secret: &str, passphrase: &str) -> Result<AppState> {
        self.activate(identity::import(secret, passphrase)?, false)?;
        // Login remains possible offline, but every save still requires a successful fresh read.
        let _ = self.refresh_profile();
        self.client_state()
    }
    pub fn unlock_identity(&mut self) -> Result<AppState> {
        let public = self.public()?;
        let keys = self.vault.get(&public)?;
        self.keys = Some(keys);
        self.client_state()
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn export_to(&mut self, path: &Path) -> Result<bool> {
        identity::export(self.unlocked()?, path)?;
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
        self.previews.clear();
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
    pub fn save_profile(&mut self, profile: Profile, accept_terms: bool) -> Result<AppState> {
        self.unlocked()?;
        let mut account = self.account()?;
        if account.generated && !account.exported {
            return Err(fail(
                "Export the new private key to a text file before finishing the profile",
            ));
        }
        if profile.name.trim().is_empty() || profile.business_name.trim().is_empty() {
            return Err(fail("Public contact name and business name are required"));
        }
        if !profile.website.is_empty() {
            crate::net::https_url(&profile.website)?;
        }
        if let Some(picture) = profile.picture.as_ref().filter(|s| !s.is_empty()) {
            crate::net::https_url(picture)?;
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
        let public = self.public()?;
        let target = self.settings.profile_relay_url.clone();
        let remote = nostr::latest(self.relay.as_mut(), &target, &public, 0, None)?;
        let mut metadata = match remote.as_ref() {
            Some(e) => serde_json::from_str::<Value>(&e.content).map_err(|_| {
                fail("Existing profile metadata is malformed; refusing to clear unknown fields")
            })?,
            None => json!({}),
        };
        let object = metadata.as_object_mut().ok_or_else(|| {
            fail("Existing profile is not a metadata object; review it before replacing")
        })?;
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
        if remote.as_ref().is_some_and(|e| {
            serde_json::from_str::<Value>(&e.content).ok().as_ref() == Some(&metadata)
        }) {
            account.profile = Some(profile);
            account.onboarded = true;
            self.put_account(&account)?;
            return self.client_state();
        }
        if self.has_pending("@profile")? {
            return Err(fail(
                "An approved profile event is already pending; retry that exact delivery first",
            ));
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
            images: vec![],
            done: HashSet::new(),
            attempted: false,
            accepted: false,
            baseline_id: remote.map(|e| e.id.to_hex()),
            revision: event.id.to_hex(),
            status: "failed".into(),
            error: Some("Approved profile is queued, not yet confirmed".into()),
        };
        self.queue(&event, "@profile", &pending)?;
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
                });
                self.put_account(&account)?;
            }
        }
        Ok(())
    }
    fn build_draft(
        &self,
        listing: Listing,
        baseline: Option<Event>,
        source: Option<Listing>,
        translations: Vec<Vec<String>>,
        manual: bool,
    ) -> Result<Draft> {
        let old = baseline.as_ref().map(nostr::parse).transpose()?;
        let mut fields = nostr::fields(old.as_ref(), &listing);
        if !translations.is_empty() {
            let before: Vec<_> = baseline
                .as_ref()
                .map(nostr::tags)
                .unwrap_or_default()
                .into_iter()
                .filter(|t| t.first().is_some_and(|s| s == "vastgoed-i18n"))
                .collect();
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
                .filter(|s| {
                    [
                        "Conflicting",
                        "conflict",
                        "ambiguous",
                        "duplicate",
                        "disagrees",
                        "Malformed",
                        "Unsafe/unsupported",
                        "Unresolved ",
                        "Price currency needs review",
                        "Inferred transaction",
                        "not currently offered",
                        "inventory unavailable",
                    ]
                    .iter()
                    .any(|needle| s.contains(needle))
                })
                .cloned(),
        );
        let revision = crate::media::hash(
            format!(
                "{}:{}:{}:{}:{}",
                self.public()?,
                self.settings.relay_url,
                self.settings.blossom_url,
                nostr::revision(baseline.as_ref(), &listing),
                json!(translations)
            )
            .as_bytes(),
        );
        let change = Change {
            id: listing.id.clone(),
            listing_id: listing.id.clone(),
            title: listing.title.clone(),
            kind: if baseline.is_some() { "update" } else { "new" }.into(),
            fields,
            revision,
            can_publish: issues.is_empty(),
            issues,
            draft: listing,
        };
        Ok(Draft {
            change,
            baseline,
            source,
            translations,
            manual,
        })
    }
    pub fn edit_listing(&mut self, mut listing: Listing) -> Result<AppState> {
        self.unlocked()?;
        let existing = self.draft(&listing.id)?;
        let baseline = match &existing {
            Some(d) => d.baseline.clone(),
            None => self.baseline(&listing.id)?,
        };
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
        if draft.baseline.is_some() && draft.change.fields.is_empty() {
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
        for id in ids {
            self.db.execute(
                "DELETE FROM drafts WHERE pubkey=?1 AND id=?2",
                params![self.public()?, id],
            )?;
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
    fn scan_website_using<F: crate::net::Fetch>(
        &mut self,
        url: &str,
        callback: &mut dyn FnMut(ScanProgress),
        network: impl FnOnce(&url::Url) -> Result<F>,
    ) -> Result<AppState> {
        let mut progress = ScanProgress::default();
        progress.emit(ScanPhase::Robots, None, "Starting website scan", callback);
        let result = (|| {
            let public = self.public()?;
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
            progress.emit(
                ScanPhase::Matching,
                None,
                "Listing comparison finished",
                callback,
            );
            // Covers of the first 24 listings only, preserving the existing selection.
            let covers: Vec<_> = self
                .client_state()?
                .listings
                .into_iter()
                .take(24)
                .filter_map(|listing| {
                    listing
                        .images
                        .first()
                        .cloned()
                        .map(|image| (listing.id, image))
                })
                .collect();
            progress.thumbnails_total = covers.len();
            progress.emit(
                ScanPhase::Thumbnails,
                None,
                "Processing cover thumbnails",
                callback,
            );
            let protected = self.protected()?;
            let mut previews = BTreeMap::new();
            for (id, image) in covers {
                progress.emit(
                    ScanPhase::Thumbnails,
                    Some(&image),
                    "Processing cover thumbnail",
                    callback,
                );
                match self.cache.preview(&image, &protected) {
                    Ok(preview) => {
                        previews.insert(id, preview);
                    }
                    Err(_) => {
                        progress.record_error("A cover thumbnail could not be processed");
                    }
                }
                progress.thumbnails_processed += 1;
                progress.emit(
                    ScanPhase::Thumbnails,
                    Some(&image),
                    "Cover thumbnail attempt processed",
                    callback,
                );
            }
            let mut state = self.client_state()?;
            state.previews = previews.clone();
            transaction.commit()?;
            self.previews = previews;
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
        let mut inventory = Vec::new();
        for source in scan.listings {
            let mapping = self
                .db
                .query_row(
                    "SELECT listing_id,snapshot FROM mappings WHERE pubkey=?1 AND source_id=?2",
                    params![self.public()?, source.id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?;
            let matches: Vec<_> = events
                .iter()
                .filter(|e| {
                    nostr::parse(e).is_ok_and(|l| {
                        source.reference.as_deref().is_some_and(|reference| {
                            l.reference.as_deref() == Some(reference)
                                || l.facts
                                    .get("reference")
                                    .is_some_and(|fact| fact.values().contains(&reference))
                        })
                    })
                })
                .collect();
            let mut listing = source.clone();
            let mut baseline = None;
            if let Some((id, previous)) = &mapping {
                listing.id = id.clone();
                baseline = self.baseline(id)?;
                let previous: Listing = serde_json::from_str(previous)?;
                if nostr::fields(Some(&previous), &source).is_empty() {
                    inventory.push(
                        baseline
                            .as_ref()
                            .map(nostr::parse)
                            .transpose()?
                            .unwrap_or(listing),
                    );
                    continue;
                }
                if let Some(event) = &baseline {
                    listing = merge_source(nostr::parse(event)?, &previous, &source);
                }
            } else if matches.len() == 1 {
                baseline = Some(matches[0].clone());
                let live = nostr::parse(matches[0])?;
                listing = merge_source(live, &Listing::default(), &source);
            } else if matches.len() > 1 {
                listing.warnings.push(
                    "Conflicting own listings with this reference; map manually before authoring"
                        .into(),
                );
            }
            if let Some(event) = &baseline {
                listing.event_id = Some(event.id.to_hex());
                listing.updated_at = Some(event.created_at.as_secs());
            }
            inventory.push(listing.clone());
            if self.draft(&listing.id)?.is_some_and(|d| d.manual) {
                continue;
            }
            let translations = scan
                .translations
                .get(&source.id)
                .cloned()
                .unwrap_or_default();
            let draft = self.build_draft(listing, baseline, Some(source), translations, false)?;
            if !draft.change.fields.is_empty() {
                self.save_draft(&draft)?;
            } else {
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
            if !["accepted", "rejected"]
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
            if job.status != "accepted" {
                protected.extend(job.images.into_iter().map(|i| i.digest));
            }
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
        self.terms()?;
        let mut selected = Vec::new();
        let mut ids = HashSet::new();
        for approval in approvals {
            if !ids.insert(approval.id.clone()) {
                return Err(fail("Duplicate approval ID"));
            }
            let draft = self
                .draft(&approval.id)?
                .ok_or_else(|| fail("The change no longer exists; review again"))?;
            if draft.change.revision != approval.revision
                || !draft.change.can_publish
                || draft.change.fields.is_empty()
            {
                return Err(fail("The approved revision changed or still has unresolved issues; nothing was sent"));
            }
            if self.has_pending(&draft.change.listing_id)? {
                return Err(fail("An immutable approved delivery for this listing is pending; retry that event first"));
            }
            selected.push(draft);
        }
        // Validate the entire selection before preparing or sending any selected event.
        let public = self.public()?;
        for draft in &mut selected {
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
                self.save_draft(draft)?;
                return self.client_state();
            }
        }
        let mut staged = Vec::new();
        let mut protected = self.protected()?;
        for mut draft in selected {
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
                let job = match self
                    .cache
                    .prepare(image, &self.settings.blossom_url, &protected)
                {
                    Ok(job) => job,
                    Err(e) => {
                        draft.change.can_publish = false;
                        draft.change.issues.push(format!("Gallery image was not uploaded: {e}. Remove or replace unsupported images, then review again"));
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
            staged.push((event, listing.id, pending));
        }
        let mut queued = Vec::new();
        for (event, listing_id, pending) in staged {
            self.queue(&event, &listing_id, &pending)?;
            queued.push(event.id.to_hex());
        }
        for id in queued {
            self.deliver(&id)?;
        }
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
        for id in ids {
            self.deliver(&id)?;
        }
        self.client_state()
    }
    fn deliver(&mut self, id: &str) -> Result<()> {
        self.terms()?;
        let (raw, value): (String, String) = self.db.query_row(
            "SELECT raw,value FROM outbox WHERE pubkey=?1 AND id=?2",
            params![self.public()?, id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let event = Event::from_json(&raw).map_err(|_| fail("Invalid immutable outbox event"))?;
        event
            .verify()
            .map_err(|_| fail("Stored signature verification failed"))?;
        if event.id.to_hex() != id || event.pubkey != self.unlocked()?.public_key() {
            return Err(fail("Outbox event does not match this identity"));
        }
        let mut job: Pending = serde_json::from_str(&value)?;
        if job.status == "accepted" {
            return Ok(());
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
                    return Ok(());
                }
                Err(e) => {
                    job.status = "failed".into();
                    job.error = Some(e.to_string());
                    self.update_job(id, &job)?;
                    return Ok(());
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
                job.error = Some(e.to_string());
                self.update_job(id, &job)?;
                return Ok(());
            }
            job.done.insert(image.digest.clone());
            self.update_job(id, &job)?;
        }
        job.status = "accepted".into();
        job.error = None;
        self.update_job(id, &job)?;
        self.db.execute("DELETE FROM outbox WHERE pubkey=?1 AND json_extract(value,'$.status')='accepted' AND rowid NOT IN (SELECT rowid FROM outbox WHERE pubkey=?1 AND json_extract(value,'$.status')='accepted' ORDER BY rowid DESC LIMIT 200)", [self.public()?])?;
        Ok(())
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
            account.onboarded = true;
            self.put_account(&account)?;
        }
        Ok(())
    }
}

fn merge_source(mut live: Listing, previous: &Listing, source: &Listing) -> Listing {
    if previous.title != source.title && !source.title.is_empty() {
        live.title = source.title.clone();
    }
    if previous.summary != source.summary && source.summary.is_some() {
        live.summary = source.summary.clone();
    }
    if previous.status != source.status && source.status.is_some() {
        live.status = source.status.clone();
    }
    if previous.description != source.description && !source.description.is_empty() {
        live.description = source.description.clone();
    }
    if previous.location != source.location && !source.location.is_empty() {
        live.location = source.location.clone();
    }
    if previous.price != source.price && source.price.is_some() {
        live.price = source.price.clone();
    }
    if previous.images != source.images && !source.images.is_empty() {
        live.images = source.images.clone();
    }
    if previous.language != source.language && !source.language.is_empty() {
        live.language = source.language.clone();
    }
    if previous.reference != source.reference && source.reference.is_some() {
        live.reference = source.reference.clone();
    }
    for (key, value) in &source.facts {
        if previous.facts.get(key) != source.facts.get(key) {
            live.facts.insert(key.clone(), value.clone());
        }
    }
    live.source_url = source.source_url.clone();
    for warning in &source.warnings {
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
        fn upload(&mut self, _: &str, image: &ImageJob, bytes: &[u8], keys: &Keys) -> Result<()> {
            assert_eq!(crate::media::hash(bytes), image.digest);
            let mut data = self.0.lock().unwrap();
            assert!(data.events.iter().any(|e| e.pubkey == keys.public_key() && nostr::tags(e).iter().any(|t| t[0] == "image" && t.get(1) == Some(&image.url))), "Blossom requires an already accepted same-key listing referencing the exact public URL");
            data.trace.push(format!("put:{}", image.digest));
            if data.image_failure {
                data.image_failure = false;
                return Err(fail("Temporary image failure"));
            }
            Ok(())
        }
    }
    #[derive(Clone, Default)]
    struct FakeVault(Arc<Mutex<BTreeMap<String, String>>>);
    impl Vault for FakeVault {
        fn put(&self, keys: &Keys) -> Result<()> {
            self.0.lock().unwrap().insert(
                keys.public_key().to_hex(),
                keys.secret_key().to_secret_hex(),
            );
            Ok(())
        }
        fn get(&self, public: &str) -> Result<Keys> {
            self.0
                .lock()
                .unwrap()
                .get(public)
                .map(|s| Keys::new(SecretKey::from_hex(s).unwrap()))
                .ok_or_else(|| fail("OS key store unavailable"))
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
        }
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
    fn cached_progress_cover(h: &Harness) {
        std::fs::write(
            h.dir.path().join("images").join(format!(
                "thumb-{}.jpg",
                crate::media::hash(b"https://agency.be/cover.jpg?secret=nsec1IMAGE")
            )),
            b"cached thumbnail",
        )
        .unwrap();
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
        h.store
            .ingest_scan(crate::scrape::Scan {
                listings: vec![listing("previous")],
                report: ScanReport {
                    complete: true,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        h.store
            .previews
            .insert("previous".into(), "previous preview".into());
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
        assert_eq!(state.previews["previous"], "previous preview");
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
        assert!(!change.can_publish);
        let mut edit = change.draft;
        edit.title = "An unrelated correction".into();
        let change = h.store.edit_listing(edit).unwrap().changes.remove(0);
        assert!(change
            .issues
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
        assert!(state.changes[0]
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
    fn new_and_current_profile_require_real_profile_inputs_but_legacy_edits_do_not_upgrade() {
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
            assert_eq!(change.can_publish, !current, "{:?}", change.issues);
            if current {
                assert!(change.issues.iter().any(|s| s.contains("has_building")));
            } else {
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
        }
        let mut new = listing("new");
        new.facts.remove("has_building");
        h.store.edit_listing(new).unwrap();
        assert!(!h.store.draft("new").unwrap().unwrap().change.can_publish);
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
        let merged = merge_source(live, &previous, &source);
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
}
