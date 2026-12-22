use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const TERMS_VERSION: &str = "ScreenEstate-0.2.0/CC0-1.0";
pub const LICENSE_URL: &str = "https://creativecommons.org/publicdomain/zero/1.0/";
pub const SCHEMA: &str = "0.2.0-draft";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub relay_url: String,
    pub profile_relay_url: String,
    pub blossom_url: String,
    pub language: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            relay_url: "wss://relay.vastgoed.net".into(),
            profile_relay_url: "wss://relay.damus.io".into(),
            blossom_url: "https://blossom.vastgoed.net".into(),
            language: "nl".into(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    pub business_name: String,
    pub website: String,
    pub phone: String,
    pub picture: Option<String>,
    #[serde(default)]
    pub nip05: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureAttachment {
    pub id: String,
    pub name: String,
    pub preview: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub public_key: Option<String>,
    pub npub: Option<String>,
    pub locked: bool,
    pub key_exported: bool,
    #[serde(default)]
    pub creation_pending: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityReveal {
    pub public_key: String,
    pub npub: String,
    pub nsec: String,
    pub recovery_phrase: Option<String>,
}
impl Drop for IdentityReveal {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.nsec.zeroize();
        if let Some(phrase) = &mut self.recovery_phrase {
            phrase.zeroize();
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Fact {
    One(String),
    Many(Vec<String>),
}
impl Fact {
    pub fn values(&self) -> Vec<&str> {
        match self {
            Self::One(s) => vec![s],
            Self::Many(v) => v.iter().map(String::as_str).collect(),
        }
    }
    pub fn scalar(&self) -> Option<&str> {
        match self {
            Self::One(s) => Some(s),
            Self::Many(v) if v.len() == 1 => Some(&v[0]),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Price {
    pub amount: String,
    pub currency: String,
    pub frequency: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub id: String,
    pub event_id: Option<String>,
    pub reference: Option<String>,
    pub title: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    pub description: String,
    pub location: String,
    pub price: Option<Price>,
    pub images: Vec<String>,
    pub facts: BTreeMap<String, Fact>,
    pub language: String,
    pub source_url: Option<String>,
    pub updated_at: Option<u64>,
    pub warnings: Vec<String>,
}

pub(crate) const BUILDING_AREA_INFERENCE: &str =
    "Building presence inferred from positive property floor area";
const BUILDING_AREA_UNCERTAIN: &str =
    "Building presence remains unknown: source describes proposed or absent construction";

impl Listing {
    pub(crate) fn infer_building_presence(&mut self, has_floor_size: bool, evidence: &str) {
        if self.facts.contains_key("has_building")
            || self.facts.contains_key("source_has_building")
            || self
                .facts
                .get("category")
                .is_some_and(|fact| fact.scalar().is_none() || fact.values().contains(&"land"))
            || self
                .facts
                .get("construction_stage")
                .is_some_and(|fact| fact.scalar() != Some("existing"))
            || self.warnings.iter().any(|warning| {
                warning.contains("has_building")
                    || warning.starts_with("Unresolved construction_stage:")
                    || warning == BUILDING_AREA_UNCERTAIN
            })
        {
            return;
        }
        // Proposed floor plans do not establish that a building already exists.
        let context = format!(
            "{} {} {} {}",
            self.title,
            self.summary.as_deref().unwrap_or(""),
            self.description,
            evidence
        )
        .to_lowercase();
        if [
            "off-plan",
            "off plan",
            "to be built",
            "not yet built",
            "proposed building",
            "planned building",
            "no building",
            "no existing building",
            "bare plot",
            "unbuilt plot",
            "without a building",
            "under construction",
            "op plan",
            "nog te bouwen",
            "geen gebouw",
            "zonder gebouw",
            "onbebouwd perceel",
            "in aanbouw",
            "sur plan",
            "à construire",
            "sans bâtiment",
            "terrain nu",
            "en construction",
            "noch zu bauen",
            "ohne gebäude",
            "im bau",
        ]
        .iter()
        .any(|phrase| context.contains(phrase))
        {
            self.warnings.push(BUILDING_AREA_UNCERTAIN.into());
            return;
        }
        let positive = |value: &str| {
            crate::nostr::decimal(value)
                && !value.starts_with('-')
                && value.bytes().any(|byte| matches!(byte, b'1'..=b'9'))
        };
        let has_floor_area = has_floor_size
            || [
                "living_area",
                "usable_area",
                "gross_area",
                "habitable_area",
                "lettable_area",
                "office_area",
                "retail_area",
                "storage_area",
                "production_area",
                "warehouse_area",
            ]
            .iter()
            .any(|key| {
                self.facts
                    .get(*key)
                    .and_then(Fact::scalar)
                    .is_some_and(positive)
                    && !self.facts.contains_key(&format!("source_{key}"))
                    && !self.warnings.iter().any(|warning| {
                        warning.contains(key)
                            && ["Unresolved", "Conflicting", "Local AI suggestion:"]
                                .iter()
                                .any(|prefix| warning.contains(prefix))
                    })
            });
        if has_floor_area {
            self.facts
                .insert("has_building".into(), Fact::One("true".into()));
            if !self
                .warnings
                .iter()
                .any(|warning| warning == BUILDING_AREA_INFERENCE)
            {
                self.warnings.push(BUILDING_AREA_INFERENCE.into());
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldChange {
    pub field: String,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub id: String,
    pub listing_id: String,
    pub title: String,
    pub kind: String,
    pub fields: Vec<FieldChange>,
    pub draft: Listing,
    pub revision: String,
    pub can_publish: bool,
    #[serde(default)]
    pub demo: bool,
    // Computed from the outbox when reading state, not part of revision approval.
    #[serde(default)]
    pub publication_blocker: Option<String>,
    pub issues: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub id: String,
    pub revision: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub error: Option<String>,
    pub event_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PublishPhase {
    #[default]
    Preparing,
    Publishing,
    Complete,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PublishStatus {
    Accepted,
    Demo,
    PendingImages,
    Failed,
    Rejected,
    Held,
    #[default]
    NotAttempted,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublishOutcome {
    // Before queueing this is the change ID; afterwards it is the retryable job ID.
    pub id: String,
    pub title: String,
    pub status: PublishStatus,
    pub event_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublishProgress {
    // Bound to the caller's validated UUID at the desktop boundary.
    pub batch_id: String,
    pub phase: PublishPhase,
    pub total: usize,
    // Finished delivery attempts or local demo completions, not preparation steps.
    pub processed: usize,
    pub accepted: usize,
    pub pending_images: usize,
    pub failed: usize,
    pub rejected: usize,
    pub held: usize,
    pub not_attempted: usize,
    pub current_title: Option<String>,
    pub message: String,
    pub outcomes: Vec<PublishOutcome>,
}
impl PublishProgress {
    pub(crate) fn new(approvals: &[Approval]) -> Self {
        Self {
            total: approvals.len(),
            outcomes: approvals
                .iter()
                .map(|approval| PublishOutcome {
                    id: approval.id.clone(),
                    title: approval.id.clone(),
                    status: PublishStatus::NotAttempted,
                    event_id: None,
                    error: None,
                })
                .collect(),
            not_attempted: approvals.len(),
            ..Self::default()
        }
    }

    pub(crate) fn emit(
        &mut self,
        phase: PublishPhase,
        message: &str,
        callback: &mut dyn FnMut(Self),
    ) {
        self.phase = phase;
        self.message = message.into();
        self.accepted = 0;
        self.pending_images = 0;
        self.failed = 0;
        self.rejected = 0;
        self.held = 0;
        self.not_attempted = 0;
        for outcome in &self.outcomes {
            match outcome.status {
                PublishStatus::Accepted => self.accepted += 1,
                PublishStatus::Demo => {}
                PublishStatus::PendingImages => self.pending_images += 1,
                PublishStatus::Failed => self.failed += 1,
                PublishStatus::Rejected => self.rejected += 1,
                PublishStatus::Held => self.held += 1,
                PublishStatus::NotAttempted => self.not_attempted += 1,
            }
        }
        callback(self.clone());
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishResponse {
    // Null only if the final local state could not be read (or desktop work failed).
    pub state: Option<AppState>,
    pub summary: PublishProgress,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanError {
    pub url: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub pages_discovered: usize,
    pub pages_scanned: usize,
    pub listing_pages: usize,
    pub complete: bool,
    pub errors: Vec<ScanError>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ScanPhase {
    #[default]
    Robots,
    Sitemap,
    Page,
    Interpreting,
    Matching,
    Thumbnails,
    Complete,
    Failed,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    // The desktop boundary binds the caller's validated UUID, never a source value.
    pub scan_id: String,
    pub phase: ScanPhase,
    pub current_url: Option<String>,
    pub sitemaps_read: usize,
    pub pages_discovered: usize,
    pub pages_scanned: usize,
    pub listing_pages: usize,
    pub unique_listings: usize,
    // Source report errors plus relay-read, thumbnail-attempt and terminal failures.
    pub errors: usize,
    pub thumbnails_processed: usize,
    pub thumbnails_total: usize,
    #[serde(default)]
    pub interpreted: usize,
    #[serde(default)]
    pub interpretation_total: usize,
    pub complete: Option<bool>,
    pub message: String,
    pub last_error: Option<String>,
}
impl ScanProgress {
    pub(crate) fn emit(
        &mut self,
        phase: ScanPhase,
        url: Option<&str>,
        message: &'static str,
        callback: &mut dyn FnMut(Self),
    ) {
        self.phase = phase;
        self.current_url = url.and_then(|value| {
            let mut url = url::Url::parse(value).ok()?;
            if url.scheme() != "https" || url.host_str().is_none() {
                return None;
            }
            url.set_username("").ok()?;
            url.set_password(None).ok()?;
            url.set_query(None);
            url.set_fragment(None);
            // Also omit recognizable private keys in the host or encoded path.
            if url::form_urlencoded::parse(url.as_str().as_bytes()).any(|(key, value)| {
                key.to_ascii_lowercase().contains("nsec")
                    || value.to_ascii_lowercase().contains("nsec")
            }) {
                return None;
            }
            Some(url.as_str().chars().take(1024).collect())
        });
        self.message = message.chars().take(512).collect();
        callback(self.clone());
    }

    pub(crate) fn source(
        &mut self,
        report: &ScanReport,
        phase: ScanPhase,
        url: Option<&str>,
        message: &'static str,
        callback: &mut dyn FnMut(Self),
    ) {
        self.pages_discovered = report.pages_discovered;
        self.pages_scanned = report.pages_scanned;
        self.listing_pages = report.listing_pages;
        if report.errors.len() > self.errors {
            self.last_error =
                Some("A source read or discovery step failed; review the scan report".into());
        }
        self.errors = report.errors.len();
        self.emit(phase, url, message, callback);
    }

    pub(crate) fn record_error(&mut self, message: &'static str) {
        self.errors += 1;
        self.last_error = Some(message.chars().take(512).collect());
    }

    pub(crate) fn failed(&mut self, callback: &mut dyn FnMut(Self)) {
        self.complete = Some(false);
        self.record_error("Scan could not finish; previous inventory remains available");
        self.emit(ScanPhase::Failed, None, "Scan could not finish", callback);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub identity: Identity,
    pub profile: Option<Profile>,
    #[serde(default)]
    pub nip05: crate::Nip05State,
    pub settings: Settings,
    pub language_chosen: bool,
    pub terms_accepted: bool,
    pub onboarded: bool,
    pub listings: Vec<Listing>,
    pub scan: Option<ScanReport>,
    pub changes: Vec<Change>,
    pub deliveries: Vec<Delivery>,
    pub previews: BTreeMap<String, String>,
    #[serde(default)]
    pub preview_errors: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_creation_pending_is_public_metadata_and_defaults_false_for_older_state() {
        let identity: Identity = serde_json::from_value(serde_json::json!({
            "publicKey": null, "npub": null, "locked": true, "keyExported": false,
        }))
        .unwrap();
        assert!(!identity.creation_pending);
        assert_eq!(
            serde_json::to_value(identity).unwrap(),
            serde_json::json!({
                "publicKey": null, "npub": null, "locked": true, "keyExported": false,
                "creationPending": false,
            })
        );
    }
    #[test]
    fn building_floor_area_implies_presence_without_guessing_other_details() {
        for key in ["living_area", "usable_area", "gross_area", "warehouse_area"] {
            let mut listing = Listing::default();
            listing.facts.insert(key.into(), Fact::One("125.5".into()));
            listing
                .facts
                .insert("plot_area".into(), Fact::One("400".into()));
            listing.infer_building_presence(false, "");
            assert_eq!(
                listing.facts["has_building"].scalar(),
                Some("true"),
                "{key}"
            );
            assert_eq!(listing.facts.len(), 3);
            let inferred = listing.clone();
            listing.infer_building_presence(false, "");
            assert_eq!(listing, inferred);
        }
        let mut listing = Listing::default();
        listing.infer_building_presence(true, "");
        assert_eq!(listing.facts["has_building"].scalar(), Some("true"));
        assert_eq!(
            listing.facts.len(),
            1,
            "Unscoped floor size must not become living area"
        );
    }
    #[test]
    fn building_inference_preserves_answers_and_declines_uncertain_or_planned_areas() {
        for answer in [
            Fact::One("false".into()),
            Fact::One("".into()),
            Fact::Many(vec!["true".into(), "false".into()]),
        ] {
            let mut listing = Listing::default();
            listing.facts.insert("has_building".into(), answer.clone());
            listing
                .facts
                .insert("living_area".into(), Fact::One("100".into()));
            listing.infer_building_presence(true, "");
            assert_eq!(listing.facts["has_building"], answer);
        }
        for (key, value) in [
            ("plot_area", "100"),
            ("buildable_area", "100"),
            ("terrace_area", "100"),
            ("living_area", "0"),
            ("living_area", "-10"),
            ("living_area", "100-200"),
            ("living_area", "NaN"),
            ("living_area", "100 m2"),
        ] {
            let mut listing = Listing::default();
            listing.facts.insert(key.into(), Fact::One(value.into()));
            listing.infer_building_presence(false, "");
            assert!(
                !listing.facts.contains_key("has_building"),
                "{key}: {value}"
            );
        }
        for (key, value) in [
            ("category", "land"),
            ("construction_stage", "off-plan"),
            ("construction_stage", "under-construction"),
            ("source_has_building", "no"),
        ] {
            let mut listing = Listing::default();
            listing
                .facts
                .insert("living_area".into(), Fact::One("100".into()));
            listing.facts.insert(key.into(), Fact::One(value.into()));
            listing.infer_building_presence(true, "");
            assert!(
                !listing.facts.contains_key("has_building"),
                "{key}: {value}"
            );
        }
        for context in [
            "Off-plan apartment",
            "Nog te bouwen woning",
            "Maison sur plan",
            "Haus im Bau",
        ] {
            let mut listing = Listing {
                description: context.into(),
                ..Default::default()
            };
            listing
                .facts
                .insert("living_area".into(), Fact::One("100".into()));
            listing.infer_building_presence(true, "");
            assert!(!listing.facts.contains_key("has_building"), "{context}");
        }
        for warning in [
            "Unresolved living_area: confirm units",
            "Conflicting source values: living_area",
            "Local AI suggestion: living_area=100; source: Living area 100 m2",
        ] {
            let mut listing = Listing {
                warnings: vec![warning.into()],
                ..Default::default()
            };
            listing
                .facts
                .insert("living_area".into(), Fact::One("100".into()));
            listing.infer_building_presence(false, "");
            assert!(!listing.facts.contains_key("has_building"), "{warning}");
        }
    }
    #[test]
    fn publish_contract_has_exact_fields_statuses_and_nullable_state() {
        let mut summary = PublishProgress::new(&[Approval {
            id: "change".into(),
            revision: "revision".into(),
        }]);
        summary.batch_id = "550e8400-e29b-41d4-a716-446655440000".into();
        assert_eq!(
            serde_json::to_value(PublishResponse {
                state: None,
                summary
            })
            .unwrap(),
            serde_json::json!({
                "state": null,
                "summary": {
                    "batchId": "550e8400-e29b-41d4-a716-446655440000",
                    "phase": "preparing", "total": 1, "processed": 0,
                    "accepted": 0, "pendingImages": 0, "failed": 0,
                    "rejected": 0, "held": 0, "notAttempted": 1,
                    "currentTitle": null, "message": "",
                    "outcomes": [{"id": "change", "title": "change",
                        "status": "not-attempted", "eventId": null, "error": null}]
                }
            })
        );
        for (phase, expected) in [
            (PublishPhase::Preparing, "preparing"),
            (PublishPhase::Publishing, "publishing"),
            (PublishPhase::Complete, "complete"),
            (PublishPhase::Failed, "failed"),
        ] {
            assert_eq!(serde_json::to_value(phase).unwrap(), expected);
        }
        for (status, expected) in [
            (PublishStatus::Accepted, "accepted"),
            (PublishStatus::Demo, "demo"),
            (PublishStatus::PendingImages, "pending-images"),
            (PublishStatus::Failed, "failed"),
            (PublishStatus::Rejected, "rejected"),
            (PublishStatus::Held, "held"),
            (PublishStatus::NotAttempted, "not-attempted"),
        ] {
            assert_eq!(serde_json::to_value(status).unwrap(), expected);
        }
    }
    #[test]
    fn demo_completion_is_not_relay_acceptance_or_a_retryable_delivery() {
        let mut summary = PublishProgress::new(&[Approval {
            id: "demo-listing".into(),
            revision: "approved-demo-revision".into(),
        }]);
        summary.outcomes[0].status = PublishStatus::Demo;
        summary.processed = 1;
        summary.emit(
            PublishPhase::Complete,
            "Demo completed locally",
            &mut |_| {},
        );
        assert_eq!(summary.accepted, 0);
        assert_eq!(summary.not_attempted, 0);
        assert_eq!(summary.processed, summary.total);
        let json = serde_json::to_value(summary).unwrap();
        assert_eq!(json["outcomes"][0]["status"], "demo");
        assert!(json["outcomes"][0]["eventId"].is_null());
    }
    #[test]
    fn progress_contract_has_exact_fields_phases_and_nullable_values() {
        let progress = ScanProgress {
            scan_id: "550e8400-e29b-41d4-a716-446655440000".into(),
            ..ScanProgress::default()
        };
        assert_eq!(
            serde_json::to_value(&progress).unwrap(),
            serde_json::json!({
                "scanId": "550e8400-e29b-41d4-a716-446655440000",
                "phase": "robots", "currentUrl": null, "sitemapsRead": 0,
                "pagesDiscovered": 0, "pagesScanned": 0, "listingPages": 0,
                "uniqueListings": 0, "errors": 0, "thumbnailsProcessed": 0,
                "thumbnailsTotal": 0, "interpreted": 0, "interpretationTotal": 0,
                "complete": null, "message": "", "lastError": null
            })
        );
        for (phase, expected) in [
            (ScanPhase::Robots, "robots"),
            (ScanPhase::Sitemap, "sitemap"),
            (ScanPhase::Page, "page"),
            (ScanPhase::Interpreting, "interpreting"),
            (ScanPhase::Matching, "matching"),
            (ScanPhase::Thumbnails, "thumbnails"),
            (ScanPhase::Complete, "complete"),
            (ScanPhase::Failed, "failed"),
        ] {
            assert_eq!(serde_json::to_value(phase).unwrap(), expected);
        }
    }
    #[test]
    fn progress_urls_and_text_are_bounded_and_do_not_expose_credentials_or_keys() {
        let mut progress = ScanProgress::default();
        let mut updates = Vec::new();
        for url in [
            "https://username:password@agency.be/listing?secret=nsec1QUERY#nsec1FRAGMENT".into(),
            format!("https://agency.be/{}?secret=nsec1QUERY", "a".repeat(2000)),
            "https://agency.be/%6e%73%65%63%31PATH".into(),
            "not a URL nsec1INVALID".into(),
            "https://nsec1HOST.agency.be/listing".into(),
            "https://agency.be/path&key=%6e%73%65%63%31PATH".into(),
        ] {
            progress.emit(ScanPhase::Page, Some(&url), "Reading page", &mut |p| {
                updates.push(p)
            });
        }
        assert_eq!(
            updates[0].current_url.as_deref(),
            Some("https://agency.be/listing")
        );
        assert_eq!(updates[1].current_url.as_ref().unwrap().len(), 1024);
        assert!(updates[2..].iter().all(|p| p.current_url.is_none()));
        let payload = serde_json::to_string(&updates).unwrap();
        for secret in [
            "username", "password", "secret", "nsec", "QUERY", "FRAGMENT", "PATH", "INVALID",
        ] {
            assert!(!payload.contains(secret));
        }
        const LONG: &str = concat!(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "overflow"
        );
        progress.record_error(LONG);
        progress.emit(ScanPhase::Failed, None, LONG, &mut |_| {});
        assert_eq!(progress.message.len(), 512);
        assert_eq!(progress.last_error.unwrap().len(), 512);
    }
    #[test]
    fn older_listing_dtos_default_only_the_new_optional_fields() {
        let mut json = serde_json::to_value(Listing::default()).unwrap();
        json.as_object_mut().unwrap().remove("summary");
        json.as_object_mut().unwrap().remove("status");
        let listing: Listing = serde_json::from_value(json).unwrap();
        assert_eq!(listing.summary, None);
        assert_eq!(listing.status, None);
        assert_eq!(listing.price, None);
        assert!(listing.facts.is_empty());
    }
    #[test]
    fn ipc_contract_is_camel_case_with_exact_decimal_strings() {
        let listing = Listing {
            id: "stable-d".into(),
            event_id: Some("event".into()),
            price: Some(Price {
                amount: "123456789012345678901234.05".into(),
                currency: "EUR".into(),
                frequency: None,
            }),
            ..Default::default()
        };
        let json = serde_json::to_value(&listing).unwrap();
        assert_eq!(json["id"], "stable-d");
        assert_eq!(json["eventId"], "event");
        assert!(json.get("event_id").is_none());
        assert_eq!(json["price"]["amount"], "123456789012345678901234.05");
        assert_eq!(json["price"]["frequency"], serde_json::Value::Null);
        let fields = json
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            fields,
            [
                "description",
                "eventId",
                "facts",
                "id",
                "images",
                "language",
                "location",
                "price",
                "reference",
                "sourceUrl",
                "status",
                "summary",
                "title",
                "updatedAt",
                "warnings"
            ]
        );
        assert_eq!(
            serde_json::to_value(Settings::default()).unwrap()["profileRelayUrl"],
            "wss://relay.damus.io"
        );
    }
}
