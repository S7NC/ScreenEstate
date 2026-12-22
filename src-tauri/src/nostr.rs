use crate::{fail, media::hash, Fact, FieldChange, Listing, Price, Result, SCHEMA};
use ::nostr::{Event, EventBuilder, JsonUtil, Keys, Kind, Tag, Timestamp};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};
use tungstenite::{
    client::IntoClientRequest, handshake::client::Request, http::HeaderValue,
    stream::MaybeTlsStream, Message, WebSocket,
};
use url::Url;

pub(crate) fn relay_url(value: &str) -> Result<Url> {
    if !value.starts_with("wss://") {
        return Err(fail("A public wss:// relay is required"));
    }
    let https = crate::net::https_url(&value.replacen("wss://", "https://", 1))?;
    if https.query().is_some() {
        return Err(fail("Relay query strings are not supported"));
    }
    Url::parse(value).map_err(|_| fail("Invalid relay URL"))
}

pub(crate) fn tags(event: &Event) -> Vec<Vec<String>> {
    event.tags.iter().map(|t| t.as_slice().to_vec()).collect()
}
fn first(raw: &[Vec<String>], name: &str) -> Option<String> {
    raw.iter()
        .find(|t| t.first().is_some_and(|s| s == name))
        .and_then(|t| t.get(1))
        .cloned()
}
pub(crate) fn parse(event: &Event) -> Result<Listing> {
    event
        .verify()
        .map_err(|_| fail("Invalid Nostr signature or event ID"))?;
    if event.kind != Kind::Custom(30402) {
        return Err(fail("Not an active NIP-99 listing"));
    }
    let raw = tags(event);
    let id = first(&raw, "d")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fail("Listing has no stable d identifier"))?;
    let mut listing = Listing {
        id,
        event_id: Some(event.id.to_hex()),
        title: first(&raw, "title").unwrap_or_default(),
        summary: first(&raw, "summary"),
        status: first(&raw, "status"),
        description: event.content.clone(),
        location: first(&raw, "location").unwrap_or_default(),
        language: first(&raw, "vastgoed-language").unwrap_or_default(),
        updated_at: Some(event.created_at.as_secs()),
        ..Listing::default()
    };
    for tag in &raw {
        match tag.first().map(String::as_str) {
            Some("image") if tag.len() >= 2 => listing.images.push(tag[1].clone()),
            Some("price") if tag.len() >= 3 && listing.price.is_none() => {
                listing.price = Some(Price {
                    amount: tag[1].clone(),
                    currency: tag[2].clone(),
                    frequency: tag.get(3).cloned(),
                })
            }
            Some("vastgoed") if tag.len() >= 3 => {
                let entry = listing
                    .facts
                    .entry(tag[1].clone())
                    .or_insert_with(|| Fact::Many(Vec::new()));
                if let Fact::Many(values) = entry {
                    values.push(tag[2].clone());
                }
                if tag.len() != 3 {
                    listing.warnings.push(format!(
                        "Extended fact tag '{}' retained in raw event",
                        tag[1]
                    ));
                }
            }
            _ => (),
        }
    }
    for value in listing.facts.values_mut() {
        if let Fact::Many(values) = value {
            if values.len() == 1 {
                *value = Fact::One(values[0].clone());
            }
        }
    }
    for key in registry_fields()
        .iter()
        .filter(|field| field["repeat"] != true)
        .filter_map(|field| field["key"].as_str())
    {
        if listing
            .facts
            .get(key)
            .is_some_and(|v| v.values().into_iter().collect::<HashSet<_>>().len() > 1)
        {
            listing.warnings.push(format!(
                "Conflicting scalar fact {key}; raw declarations retained"
            ));
        }
    }
    listing.reference = listing
        .facts
        .get("reference")
        .and_then(Fact::scalar)
        .map(str::to_owned);
    for name in [
        "d",
        "title",
        "summary",
        "status",
        "price",
        "location",
        "published_at",
        "vastgoed-schema",
        "vastgoed-language",
    ] {
        if raw
            .iter()
            .filter(|t| t.first().is_some_and(|s| s == name))
            .count()
            > 1
        {
            listing.warnings.push(format!(
                "Conflicting or repeated {name} tags require review; raw values retained"
            ));
        }
    }
    if let Some(version) = first(&raw, "vastgoed-schema") {
        if version != SCHEMA {
            listing.warnings.push(format!(
                "Schema {version} preserved; validation is unsupported"
            ));
        }
    }
    Ok(listing)
}

pub(crate) fn decimal(value: &str) -> bool {
    if value.is_empty() || value.len() > 100 {
        return false;
    }
    let s = value.strip_prefix('-').unwrap_or(value);
    let (a, b) = s.split_once('.').unwrap_or((s, ""));
    !a.is_empty()
        && a.bytes().all(|c| c.is_ascii_digit())
        && (a == "0" || !a.starts_with('0'))
        && (!s.contains('.')
            || (!b.is_empty() && !b.ends_with('0') && b.bytes().all(|c| c.is_ascii_digit())))
        && value != "-0"
}
pub(crate) fn language(value: &str) -> bool {
    language_tags::LanguageTag::parse(value).is_ok()
}
fn registry_fields() -> &'static [Value] {
    static REGISTRY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        serde_json::from_str(include_str!("../../src/publication-registry.json"))
            .expect("pinned publication registry must be valid JSON")
    })["fields"]
        .as_array()
        .expect("pinned publication registry must contain fields")
}

fn compare_decimal(a: &str, b: &str) -> std::cmp::Ordering {
    let negative = a.starts_with('-');
    if negative != b.starts_with('-') {
        return if negative {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        };
    }
    let a = a.trim_start_matches('-');
    let b = b.trim_start_matches('-');
    let (aw, af) = a.split_once('.').unwrap_or((a, ""));
    let (bw, bf) = b.split_once('.').unwrap_or((b, ""));
    let order = aw
        .len()
        .cmp(&bw.len())
        .then_with(|| aw.cmp(bw))
        .then_with(|| {
            let scale = af.len().max(bf.len());
            af.bytes()
                .chain(std::iter::repeat(b'0'))
                .take(scale)
                .cmp(bf.bytes().chain(std::iter::repeat(b'0')).take(scale))
        });
    if negative {
        order.reverse()
    } else {
        order
    }
}

fn fact_issues(key: &str, fact: Option<&Fact>) -> Vec<String> {
    let Some(field) = registry_fields().iter().find(|f| f["key"] == key) else {
        return vec![];
    };
    let Some(fact) = fact else {
        return vec![];
    };
    let entries = fact.values();
    let mut issues = Vec::new();
    if entries.is_empty()
        || (entries.len() > 1 && field["repeat"] != true)
        || entries.iter().copied().collect::<HashSet<_>>().len() != entries.len()
    {
        issues.push(format!(
            "Review {key}: requires {}distinct value(s)",
            if field["repeat"] == true { "" } else { "one " }
        ));
    }
    for entry in entries {
        let kind = field["type"].as_str().unwrap_or("text");
        let numeric = matches!(kind, "decimal" | "integer");
        let valid_date = || {
            if entry.len() != 10
                || !entry.bytes().enumerate().all(|(index, byte)| {
                    if index == 4 || index == 7 {
                        byte == b'-'
                    } else {
                        byte.is_ascii_digit()
                    }
                })
            {
                return false;
            }
            let (Ok(year), Ok(month), Ok(day)) = (
                entry[..4].parse::<u32>(),
                entry[5..7].parse::<u32>(),
                entry[8..].parse::<u32>(),
            ) else {
                return false;
            };
            let days = match month {
                2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                _ => 0,
            };
            year > 0 && day > 0 && day <= days
        };
        if entry.trim().is_empty()
            || (numeric && (!decimal(entry) || (kind == "integer" && entry.contains('.'))))
            || (kind == "boolean" && !["true", "false"].contains(&entry))
            || field["options"]
                .as_array()
                .is_some_and(|options| !options.iter().any(|v| v == entry))
            || (kind == "url" && (entry != entry.trim() || crate::net::https_url(entry).is_err()))
            || (kind == "date" && !valid_date())
        {
            issues.push(format!("Review {key}: invalid {kind} input"));
        } else if numeric
            && (compare_decimal(entry, field["minimum"].as_str().unwrap_or("0")).is_lt()
                || field["maximum"]
                    .as_str()
                    .is_some_and(|max| compare_decimal(entry, max).is_gt()))
        {
            issues.push(format!("Review {key}: outside the registered range"));
        }
    }
    issues
}

pub(crate) fn availability_status(availability: &str) -> Option<&'static str> {
    match availability {
        "available" | "under-offer" | "reserved" => Some("active"),
        "sold" => Some("sold"),
        "let" => Some("rented"),
        "withdrawn" => Some("withdrawn"),
        _ => None,
    }
}

fn price_issues(listing: &Listing) -> Vec<String> {
    let mut issues = Vec::new();
    let fact = |key| listing.facts.get(key).and_then(Fact::scalar);
    if let Some(price) = &listing.price {
        if !decimal(&price.amount)
            || price.amount.starts_with('-')
            || price.currency.len() != 3
            || !price.currency.bytes().all(|c| c.is_ascii_uppercase())
        {
            issues.push("Price requires an exact nonnegative decimal and an uppercase three-letter currency".into());
        }
        if price
            .frequency
            .as_deref()
            .is_some_and(|s| !["hour", "day", "week", "month", "year"].contains(&s))
        {
            issues.push("Review rental recurrence: unsupported value".into());
        }
        if fact("price_mode") == Some("on-request") {
            issues.push("On-request mode must omit price and price basis".into());
        }
        if fact("transaction") == Some("sale")
            && price.frequency.as_ref().is_some_and(|s| !s.is_empty())
        {
            issues.push("Review rental recurrence before switching to sale".into());
        }
    }
    if fact("price_mode") == Some("on-request") {
        if ["price_basis", "rate_amount", "rate_area"]
            .iter()
            .any(|key| listing.facts.contains_key(*key))
        {
            issues.push("On-request mode must omit price basis and rates".into());
        }
    }
    issues
}

pub(crate) fn issues(listing: &Listing, before: Option<&Listing>, profile: bool) -> Vec<String> {
    let mut issues = Vec::new();
    let changes = before.map(|old| fields(Some(old), listing));
    let changed = |key: &str| {
        changes
            .as_ref()
            .is_none_or(|fields| fields.iter().any(|f| f.field == key))
    };
    let fact_changed =
        |key: &str| before.is_none_or(|old| old.facts.get(key) != listing.facts.get(key));
    let fact = |key| listing.facts.get(key).and_then(Fact::scalar);
    if listing.id.trim().is_empty() || listing.id.len() > 256 {
        issues.push("A stable identifier is required".into());
    }
    if (changed("title") && listing.title.trim().is_empty())
        || (changed("description") && listing.description.trim().is_empty())
    {
        issues.push("Title and Markdown description are required".into());
    }
    if changed("description")
        && serde_json::from_str::<Value>(&listing.description).is_ok_and(|v| v.is_object())
    {
        issues.push("Description must be Markdown, not a JSON object".into());
    }
    if changed("language") && !language(&listing.language) {
        issues.push("A BCP47 default language is required".into());
    }
    if changed("price")
        || [
            "transaction",
            "price_basis",
            "price_mode",
            "rate_amount",
            "rate_area",
        ]
        .iter()
        .any(|key| fact_changed(key))
    {
        issues.extend(price_issues(listing));
    }
    for field in registry_fields() {
        let key = field["key"].as_str().expect("registered field key");
        if fact_changed(key) {
            issues.extend(fact_issues(key, listing.facts.get(key)));
        }
    }
    if (before.is_none() || fact_changed("country") || fact_changed("jurisdiction"))
        && profile
        && fact("country")
            .zip(fact("jurisdiction"))
            .is_some_and(|(country, jurisdiction)| {
                !country.trim().is_empty()
                    && !jurisdiction.trim().is_empty()
                    && jurisdiction.split('-').next() != Some(country)
            })
    {
        issues.push("Country and jurisdiction disagree".into());
    }
    if fact_changed("temperature_min") || fact_changed("temperature_max") {
        if let (Some(min), Some(max)) = (fact("temperature_min"), fact("temperature_max")) {
            if decimal(min) && decimal(max) && compare_decimal(min, max).is_gt() {
                issues.push("temperature_min must not exceed temperature_max".into());
            }
        }
    }
    if changed("status")
        && listing
            .status
            .as_deref()
            .is_some_and(|s| !["active", "sold", "rented", "withdrawn"].contains(&s))
    {
        issues.push("Review status: unsupported value".into());
    }
    if changed("status") || fact_changed("availability") {
        if let Some(availability) = fact("availability") {
            if availability_status(availability) != listing.status.as_deref() {
                issues.push("Availability and status disagree".into());
            }
        }
    }
    if changed("images")
        && listing
            .images
            .iter()
            .any(|url| crate::net::https_url(url).is_err())
    {
        issues.push("Gallery contains a non-public-HTTPS URL".into());
    }
    issues
}

pub(crate) fn warning_blocks_publication(listing: &Listing, warning: &str) -> bool {
    // Omitted source details are notes, not assertions. Keep identity, availability
    // and source-integrity warnings held even when no canonical fact was extracted.
    if (warning.starts_with("Unresolved asking price")
        || warning.starts_with("Price currency needs review"))
        && listing.price.is_none()
    {
        return false;
    }
    if warning.starts_with("Unresolved local interpretation:")
        || warning == "Unresolved source evidence: confirm property facts"
        || (warning.starts_with("Inferred transaction ")
            && !listing.facts.contains_key("transaction"))
    {
        return false;
    }
    let field = warning
        .strip_prefix("Unresolved ")
        .and_then(|text| text.split_once(':'))
        .map(|(key, _)| key)
        .or_else(|| warning.strip_prefix("Conflicting source values: "))
        .or_else(|| {
            warning
                .strip_prefix("Conflicting scalar fact ")
                .and_then(|text| text.split_once(';').map(|(key, _)| key))
        });
    if let Some(key) = field {
        if !["reference", "availability", "source_availability"].contains(&key)
            && registry_fields().iter().any(|field| field["key"] == key)
            && !listing.facts.contains_key(key)
        {
            return false;
        }
    }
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
    .any(|needle| warning.contains(needle))
}

pub(crate) fn revalidate_warnings(before: &Listing, listing: &mut Listing) {
    for warning in &before.warnings {
        if !listing.warnings.contains(warning) {
            listing.warnings.push(warning.clone());
        }
    }
    let changed = fields(Some(before), listing);
    let changed = |field: &str| changed.iter().any(|f| f.field == field);
    let fact_changed = |key: &str| before.facts.get(key) != listing.facts.get(key);
    let resolved = |warning: &str| {
        if warning.starts_with("Unresolved asking")
            || warning.starts_with("Conflicting asking prices")
            || warning.starts_with("Price currency needs review")
        {
            return (changed("price")
                || (fact_changed("price_mode")
                    && listing.facts.get("price_mode").and_then(Fact::scalar)
                        == Some("on-request")))
                && price_issues(listing).is_empty();
        }
        if warning.starts_with("Source is not currently offered") {
            return (changed("status") || fact_changed("availability"))
                && listing
                    .facts
                    .get("availability")
                    .and_then(Fact::scalar)
                    .and_then(availability_status)
                    .is_some_and(|s| listing.status.as_deref() == Some(s));
        }
        if warning.starts_with("Inferred transaction ") {
            return fact_changed("transaction")
                && listing.facts.contains_key("transaction")
                && fact_issues("transaction", listing.facts.get("transaction")).is_empty();
        }
        let fact_key = warning
            .strip_prefix("Conflicting source values: ")
            .or_else(|| {
                warning
                    .strip_prefix("Conflicting scalar fact ")
                    .and_then(|s| s.split_once(';').map(|(key, _)| key))
            })
            .or_else(|| {
                warning
                    .strip_prefix("Unresolved ")
                    .and_then(|s| s.split_once(':').map(|(key, _)| key))
            });
        if let Some(key) = fact_key {
            if key == "availability" || key == "source_availability" {
                return (fact_changed("availability") || changed("status"))
                    && listing
                        .facts
                        .get("availability")
                        .and_then(Fact::scalar)
                        .and_then(availability_status)
                        .is_some_and(|s| listing.status.as_deref() == Some(s));
            }
            if key == "reference" {
                return false; // Identity matching needs a fresh relay inventory, not just text validation.
            }
            return registry_fields().iter().any(|f| f["key"] == key)
                && fact_changed(key)
                && fact_issues(key, listing.facts.get(key)).is_empty();
        }
        if let Some(tag) = warning
            .strip_prefix("Conflicting or repeated ")
            .and_then(|s| s.strip_suffix(" tags require review; raw values retained"))
        {
            return match tag {
                "title" => changed("title") && !listing.title.trim().is_empty(),
                "summary" => changed("summary"),
                "status" => {
                    changed("status")
                        && listing
                            .status
                            .as_deref()
                            .is_none_or(|s| ["active", "sold", "rented", "withdrawn"].contains(&s))
                }
                "location" => changed("location"),
                "vastgoed-language" => changed("language") && language(&listing.language),
                "price" => changed("price") && price_issues(listing).is_empty(),
                _ => false,
            };
        }
        false
    };
    listing.warnings = listing
        .warnings
        .iter()
        .filter(|warning| !resolved(warning))
        .cloned()
        .collect();
}

pub(crate) fn fields(before: Option<&Listing>, after: &Listing) -> Vec<FieldChange> {
    let value = |l: &Listing| json!({"title":l.title,"summary":l.summary,"status":l.status,"description":l.description,"location":l.location,"price":l.price,"images":l.images,"facts":l.facts,"language":l.language,"reference":l.reference});
    let current = value(after);
    let old = before.map(value).unwrap_or(json!({}));
    current
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, v)| old.get(*k) != Some(*v))
        .map(|(k, v)| FieldChange {
            field: k.clone(),
            before: old.get(k).map(Value::to_string).unwrap_or_default(),
            after: v.to_string(),
        })
        .collect()
}
pub(crate) fn revision(before: Option<&Event>, listing: &Listing) -> String {
    hash(format!("{}:{}", before.map(|e| e.id.to_hex()).unwrap_or_default(), json!({"fields": fields(None, listing), "warnings": listing.warnings, "source": listing.source_url})).as_bytes())
}
fn replace(raw: &mut Vec<Vec<String>>, name: &str, values: Vec<Vec<String>>) {
    let index = raw
        .iter()
        .position(|t| t.first().is_some_and(|s| s == name))
        .unwrap_or(raw.len());
    raw.retain(|t| !t.first().is_some_and(|s| s == name));
    raw.splice(index.min(raw.len())..index.min(raw.len()), values);
}
pub(crate) fn patch_translations(raw: &mut Vec<Vec<String>>, extra: &[Vec<String>]) {
    for translation in extra {
        let matches = |tag: &Vec<String>| {
            tag.first().is_some_and(|s| s == "vastgoed-i18n")
                && tag
                    .get(1)
                    .zip(translation.get(1))
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        };
        let existing: Vec<_> = raw.iter().filter(|t| matches(t)).collect();
        if existing.len() == 1 && existing[0].get(..5) == Some(translation.as_slice()) {
            continue;
        }
        let index = raw.iter().position(matches).unwrap_or(raw.len());
        raw.retain(|tag| !matches(tag));
        raw.insert(index.min(raw.len()), translation.clone());
    }
}
pub(crate) fn sign(listing: &Listing, baseline: Option<&Event>, keys: &Keys) -> Result<Event> {
    sign_extra(listing, baseline, keys, &[])
}
pub(crate) fn sign_extra(
    listing: &Listing,
    baseline: Option<&Event>,
    keys: &Keys,
    extra: &[Vec<String>],
) -> Result<Event> {
    if baseline.is_some_and(|b| b.pubkey != keys.public_key()) {
        return Err(fail("Only this key's own listings can be edited"));
    }
    let previous = baseline.map(parse).transpose()?;
    if previous.as_ref().is_some_and(|p| p.id != listing.id) {
        return Err(fail("The d identifier cannot change"));
    }
    let mut raw = baseline.map(tags).unwrap_or_default();
    let changed = |field: &str| {
        previous
            .as_ref()
            .is_none_or(|p| fields(Some(p), listing).iter().any(|f| f.field == field))
    };
    if baseline.is_none() {
        raw.extend([
            vec!["d".into(), listing.id.clone()],
            vec!["published_at".into(), crate::now().to_string()],
            vec!["t".into(), "real-estate".into()],
            vec!["vastgoed-schema".into(), SCHEMA.into()],
            vec![
                "license".into(),
                "CC0-1.0".into(),
                crate::LICENSE_URL.into(),
            ],
        ]);
    }
    if !extra.is_empty() {
        patch_translations(&mut raw, extra);
    }
    for (field, tag, value) in [
        ("title", "title", &listing.title),
        ("location", "location", &listing.location),
        ("language", "vastgoed-language", &listing.language),
    ] {
        if changed(field) {
            replace(
                &mut raw,
                tag,
                if value.is_empty() {
                    vec![]
                } else {
                    vec![vec![tag.into(), value.clone()]]
                },
            );
        }
    }
    for (field, value) in [("summary", &listing.summary), ("status", &listing.status)] {
        if changed(field) {
            replace(
                &mut raw,
                field,
                value
                    .iter()
                    .map(|value| vec![field.into(), value.clone()])
                    .collect(),
            );
        }
    }
    if changed("price") {
        replace(
            &mut raw,
            "price",
            listing
                .price
                .iter()
                .map(|p| {
                    let mut tag = vec!["price".into(), p.amount.clone(), p.currency.clone()];
                    if let Some(f) = &p.frequency {
                        tag.push(f.clone());
                    }
                    tag
                })
                .collect(),
        );
    }
    if changed("images") {
        replace(
            &mut raw,
            "image",
            listing
                .images
                .iter()
                .map(|s| vec!["image".into(), s.clone()])
                .collect(),
        );
    }
    let old_facts = previous
        .as_ref()
        .map(|p| p.facts.clone())
        .unwrap_or_default();
    let mut facts = listing.facts.clone();
    // Facts are the editor's canonical reference; the DTO alias is only used when
    // that fact was not edited. In particular, a removed fact must stay removed.
    if facts.get("reference") == old_facts.get("reference")
        && listing.reference != previous.as_ref().and_then(|p| p.reference.clone())
    {
        if let Some(reference) = &listing.reference {
            facts.insert("reference".into(), Fact::One(reference.clone()));
        } else {
            facts.remove("reference");
        }
    }
    for key in old_facts.keys().chain(facts.keys()).collect::<HashSet<_>>() {
        if old_facts.get(key) == facts.get(key) {
            continue;
        }
        let index = raw
            .iter()
            .position(|t| t.first().is_some_and(|s| s == "vastgoed") && t.get(1) == Some(key))
            .unwrap_or(raw.len());
        raw.retain(|t| !(t.first().is_some_and(|s| s == "vastgoed") && t.get(1) == Some(key)));
        let new: Vec<_> = facts
            .get(key)
            .map(|v| {
                v.values()
                    .into_iter()
                    .map(|v| vec!["vastgoed".into(), key.clone(), v.to_owned()])
                    .collect()
            })
            .unwrap_or_default();
        raw.splice(index.min(raw.len())..index.min(raw.len()), new);
    }
    let tags = raw
        .into_iter()
        .map(|v| Tag::parse(v).map_err(|_| fail("Cannot preserve malformed tag")))
        .collect::<Result<Vec<_>>>()?;
    let created = crate::now().max(baseline.map(|b| b.created_at.as_secs() + 1).unwrap_or(0));
    let event = EventBuilder::new(Kind::Custom(30402), &listing.description)
        .tags(tags)
        .custom_created_at(Timestamp::from(created))
        .sign_with_keys(keys)
        .map_err(|_| fail("Cannot sign listing"))?;
    limits(&event)?;
    Ok(event)
}
pub(crate) fn limits(event: &Event) -> Result<()> {
    if event.content.len() > 8192 || event.tags.len() > 64 || event.as_json().len() + 10 > 32768 {
        return Err(fail("Event exceeds relay limits: 8192 content bytes, 64 tags, or 32768 message bytes; nothing was sent"));
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Accepted,
    Rejected(String),
}
pub(crate) trait Relay: Send {
    fn query(&mut self, relay: &str, filter: Value) -> Result<Vec<Event>>;
    fn send(&mut self, relay: &str, event: &Event) -> Result<Outcome>;
}
pub(crate) struct LiveRelay;
type Socket = WebSocket<MaybeTlsStream<DeadlineStream>>;
type TransportResult<T> = std::result::Result<T, TransportFailure>;

#[derive(Debug)]
struct TransportFailure {
    error: crate::Error,
    transient: bool,
}
impl From<crate::Error> for TransportFailure {
    fn from(error: crate::Error) -> Self {
        Self {
            error,
            transient: false,
        }
    }
}
impl From<tungstenite::Error> for TransportFailure {
    fn from(error: tungstenite::Error) -> Self {
        let transient = match &error {
            tungstenite::Error::Io(error) => matches!(
                error.kind(),
                io::ErrorKind::ConnectionRefused
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::WouldBlock
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::BrokenPipe
                    | io::ErrorKind::NotConnected
            ),
            tungstenite::Error::ConnectionClosed => true,
            tungstenite::Error::Protocol(
                tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
            ) => true,
            tungstenite::Error::Http(response) => {
                matches!(response.status().as_u16(), 502 | 503 | 504)
            }
            _ => false,
        };
        Self {
            error: fail(format!("Relay transport failed: {error}")),
            transient,
        }
    }
}
fn retry_transient<T>(mut attempt: impl FnMut() -> TransportResult<T>) -> TransportResult<T> {
    match attempt() {
        Err(error) if error.transient => attempt(),
        result => result,
    }
}

// Recompute timeouts at every underlying I/O, including TLS/WS handshake reads.
// A peer sending a trickle of bytes must not extend an absolute attempt deadline.
#[derive(Debug)]
struct DeadlineStream {
    stream: TcpStream,
    deadline: Instant,
}
impl DeadlineStream {
    fn remaining(&self) -> io::Result<Duration> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Relay deadline exceeded",
            ))
        } else {
            Ok(remaining)
        }
    }
}
impl Read for DeadlineStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.remaining()?))?;
        self.stream.read(buf)
    }
}
impl Write for DeadlineStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.remaining()?))?;
        self.stream.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.set_write_timeout(Some(self.remaining()?))?;
        self.stream.flush()
    }
}
fn handshake_request(url: &Url) -> Result<Request> {
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|error| fail(format!("Invalid relay handshake request: {error}")))?;
    // Relay frontends can reject upgrades missing ordinary browser handshake headers.
    let headers = request.headers_mut();
    headers.insert("Cache-Control", HeaderValue::from_static("no-cache"));
    headers.insert("Pragma", HeaderValue::from_static("no-cache"));
    headers.insert(
        "User-Agent",
        HeaderValue::from_static(crate::net::USER_AGENT),
    );
    headers.insert("Accept", HeaderValue::from_static("*/*"));
    Ok(request)
}
fn connect(relay: &str, deadline: Instant) -> TransportResult<Socket> {
    let url = relay_url(relay)?;
    let host = url.host_str().ok_or_else(|| fail("Missing relay host"))?;
    let connect_deadline = deadline.min(Instant::now() + Duration::from_secs(15));
    let ips = crate::net::resolve_public(host, connect_deadline)?;
    let mut socket = connect_addresses(&url, &ips, connect_deadline)?;
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => {
            stream.deadline = deadline.min(Instant::now() + Duration::from_secs(30))
        }
        MaybeTlsStream::Rustls(stream) => {
            stream.sock.deadline = deadline.min(Instant::now() + Duration::from_secs(30))
        }
        _ => return Err(fail("Unsupported relay TLS stream").into()),
    }
    Ok(socket)
}
fn connect_addresses(url: &Url, ips: &[SocketAddr], deadline: Instant) -> TransportResult<Socket> {
    let mut last = TransportFailure::from(tungstenite::Error::Io(io::Error::new(
        io::ErrorKind::TimedOut,
        "Relay connection deadline exceeded",
    )));
    for ip in ips {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let address_deadline = Instant::now() + remaining.min(Duration::from_secs(4));
        let result = (|| {
            let stream = TcpStream::connect_timeout(
                ip,
                address_deadline.saturating_duration_since(Instant::now()),
            )
            .map_err(tungstenite::Error::Io)?;
            let stream = DeadlineStream {
                stream,
                deadline: address_deadline,
            };
            let config = tungstenite::protocol::WebSocketConfig::default()
                .max_message_size(Some(32768))
                .max_frame_size(Some(32768));
            tungstenite::client_tls_with_config(handshake_request(url)?, stream, Some(config), None)
                .map(|(socket, _)| socket)
                .map_err(|error| match error {
                    tungstenite::HandshakeError::Failure(error) => TransportFailure::from(error),
                    tungstenite::HandshakeError::Interrupted(_) => {
                        // Blocking socket timeouts can surface as WouldBlock, which
                        // tungstenite exposes as an interrupted handshake.
                        tungstenite::Error::Io(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "Relay handshake timed out",
                        ))
                        .into()
                    }
                })
        })();
        match result {
            Ok(socket) => return Ok(socket),
            Err(error) if error.transient => last = error,
            Err(error) => return Err(error),
        }
    }
    Err(last)
}
fn read<S: std::io::Read + std::io::Write>(
    socket: &mut WebSocket<S>,
    deadline: Instant,
) -> TransportResult<Value> {
    loop {
        if Instant::now() >= deadline {
            return Err(tungstenite::Error::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "Relay timed out; delivery uncertain; reconcile by ID",
            ))
            .into());
        }
        match socket.read()? {
            Message::Text(s) => {
                let value: Value =
                    serde_json::from_str(s.as_str()).map_err(|_| fail("Invalid relay message"))?;
                if !value.is_array() || !value[0].is_string() {
                    return Err(fail("Invalid relay message shape").into());
                }
                return Ok(value);
            }
            Message::Close(frame) => {
                use tungstenite::protocol::frame::coding::CloseCode;
                if frame.is_some_and(|frame| {
                    !matches!(
                        frame.code,
                        CloseCode::Normal | CloseCode::Away | CloseCode::Error
                    )
                }) {
                    return Err(fail("Relay closed for a protocol or policy failure").into());
                }
                return Err(tungstenite::Error::ConnectionClosed.into());
            }
            Message::Binary(_) => return Err(fail("Relay sent a non-text message").into()),
            _ => (),
        }
    }
}
fn query_socket<S: std::io::Read + std::io::Write>(
    socket: &mut WebSocket<S>,
    filter: Value,
) -> TransportResult<Vec<Event>> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    socket.send(Message::Text(json!(["REQ", id, filter]).to_string().into()))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut events = Vec::new();
    loop {
        let value = read(socket, deadline)?;
        if value[1] != id {
            continue;
        }
        match value[0].as_str() {
            Some("EVENT") => {
                let event = Event::from_json(value[2].to_string())
                    .map_err(|_| fail("Invalid relay event"))?;
                event
                    .verify()
                    .map_err(|_| fail("Relay returned an invalid signature"))?;
                events.push(event);
                if events.len() > 100 {
                    return Err(fail("Relay exceeded query bound; inventory is incomplete").into());
                }
            }
            Some("EOSE") => {
                if value.as_array().is_none_or(|value| value.len() != 2) {
                    return Err(fail("Malformed relay EOSE").into());
                }
                let _ = socket.send(Message::Text(json!(["CLOSE", id]).to_string().into()));
                return Ok(events);
            }
            Some("CLOSED") => return Err(fail("Relay refused the read subscription").into()),
            _ => (),
        }
    }
}
fn send_socket<S: std::io::Read + std::io::Write>(
    socket: &mut WebSocket<S>,
    event: &Event,
) -> Result<Outcome> {
    event
        .verify()
        .map_err(|_| fail("Invalid stored signature"))?;
    socket
        .send(Message::Text(
            format!("[\"EVENT\",{}]", event.as_json()).into(),
        ))
        .map_err(|_| fail("Relay send failed; delivery uncertain"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let value = read(socket, deadline).map_err(|error| {
            fail(format!(
                "{}; delivery uncertain; reconcile by ID",
                error.error
            ))
        })?;
        if value[0] == "OK" && value[1] == event.id.to_hex() {
            return match value[2].as_bool() {
                Some(true) => Ok(Outcome::Accepted),
                Some(false) => Ok(Outcome::Rejected(
                    value[3]
                        .as_str()
                        .unwrap_or("Relay rejected event")
                        .chars()
                        .take(512)
                        .collect(),
                )),
                None => Err(fail("Malformed relay OK; delivery uncertain")),
            };
        }
    }
}
impl Relay for LiveRelay {
    fn query(&mut self, relay: &str, filter: Value) -> Result<Vec<Event>> {
        let deadline = Instant::now() + Duration::from_secs(45);
        query_with(|| connect(relay, deadline), filter).map_err(|error| error.error)
    }
    fn send(&mut self, relay: &str, event: &Event) -> Result<Outcome> {
        let deadline = Instant::now() + Duration::from_secs(45);
        send_with(|| connect(relay, deadline), event)
    }
}
fn query_with<S: Read + Write>(
    mut connect: impl FnMut() -> TransportResult<WebSocket<S>>,
    filter: Value,
) -> TransportResult<Vec<Event>> {
    retry_transient(|| query_socket(&mut connect()?, filter.clone()))
}
fn send_with<S: Read + Write>(
    connect: impl FnMut() -> TransportResult<WebSocket<S>>,
    event: &Event,
) -> Result<Outcome> {
    event
        .verify()
        .map_err(|_| fail("Invalid stored signature"))?;
    // Only connection establishment is retried. Once EVENT send begins, its
    // immutable outbox ID must be reconciled before any explicit retry.
    let mut socket = retry_transient(connect).map_err(|error| error.error)?;
    send_socket(&mut socket, event)
}
pub(crate) fn latest(
    relay: &mut dyn Relay,
    target: &str,
    pubkey: &str,
    kind: u16,
    id: Option<&str>,
) -> Result<Option<Event>> {
    let mut filter = json!({"authors":[pubkey],"kinds":[kind],"limit":100});
    if let Some(id) = id {
        filter["#d"] = json!([id]);
    }
    let mut events = relay.query(target, filter)?;
    events.retain(|e| {
        e.pubkey.to_hex() == pubkey
            && e.kind == Kind::Custom(kind)
            && id.is_none_or(|id| {
                tags(e).iter().any(|t| {
                    t.first().is_some_and(|s| s == "d") && t.get(1).is_some_and(|s| s == id)
                })
            })
    });
    events.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(events.into_iter().next())
}
pub(crate) fn inventory(relay: &mut dyn Relay, target: &str, pubkey: &str) -> Result<Vec<Event>> {
    let mut until = None;
    let mut all = BTreeMap::<String, Event>::new();
    let mut seen = HashSet::new();
    for _ in 0..1000 {
        let mut filter = json!({"authors":[pubkey],"kinds":[30402],"limit":100});
        if let Some(until) = until {
            filter["until"] = json!(until);
        }
        let page = relay.query(target, filter)?;
        if page.is_empty() {
            return Ok(all.into_values().collect());
        }
        let oldest = page.iter().map(|e| e.created_at.as_secs()).min().unwrap();
        let len = page.len();
        let mut added = 0;
        for event in page {
            if event.pubkey.to_hex() != pubkey
                || event.kind != Kind::Custom(30402)
                || until.is_some_and(|until| event.created_at.as_secs() > until)
            {
                return Err(fail(
                    "Relay returned events outside the author/kind/time filter",
                ));
            }
            if !seen.insert(event.id) {
                continue;
            }
            added += 1;
            let id = parse(&event)?.id;
            let replace = all.get(&id).is_none_or(|old| {
                event.created_at > old.created_at
                    || (event.created_at == old.created_at && event.id < old.id)
            });
            if replace {
                all.insert(id, event);
            }
        }
        if len < 100 {
            return Ok(all.into_values().collect());
        }
        if Some(oldest) == until || added == 0 {
            return Err(fail("Relay timestamp collision at the 100-event boundary; own inventory is incomplete, not silently truncated"));
        }
        until = Some(oldest); // Inclusive overlap avoids dropping events that share the boundary second.
    }
    Err(fail(
        "Relay pagination limit reached; own inventory is incomplete",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(keys: &Keys) -> Event {
        let raw = vec![
            vec!["d", "stable"],
            vec!["title", "Old"],
            vec!["published_at", "12"],
            vec![
                "image",
                "https://cdn.agency.be/old.jpg",
                "800x600",
                "future",
            ],
            vec!["vastgoed-schema", "0.1.0-draft"],
            vec!["vastgoed", "future", "enum-2050", "extra"],
            vec!["unknown", "a", "b", "c"],
            vec!["vastgoed", "heating", "heat-pump"],
            vec!["vastgoed", "heating", "underfloor"],
            vec!["unknown", "a", "b", "c"],
            vec!["vastgoed-i18n", "fr", "Titre", "", "## Corps"],
            vec!["price", "12.05", "EUR", "month", "future"],
        ];
        EventBuilder::new(
            Kind::Custom(30402),
            "## Original\n\nMarkdown stays **exact**.\n",
        )
        .tags(raw.into_iter().map(|t| Tag::parse(t).unwrap()))
        .custom_created_at(Timestamp::from(20))
        .sign_with_keys(keys)
        .unwrap()
    }
    #[test]
    fn unrelated_edit_preserves_raw_unknown_repeated_and_extra_tag_elements() {
        let keys = Keys::generate();
        let old = event(&keys);
        let mut listing = parse(&old).unwrap();
        listing.title = "One edit".into();
        let edit = sign(&listing, Some(&old), &keys).unwrap();
        assert_eq!(edit.content, old.content);
        assert_eq!(edit.created_at.as_secs().max(21), edit.created_at.as_secs());
        let mut expected = tags(&old);
        expected[1][1] = "One edit".into();
        assert_eq!(tags(&edit), expected);
        assert_eq!(
            first(&tags(&edit), "vastgoed-schema").unwrap(),
            "0.1.0-draft"
        );
        assert_eq!(first(&tags(&edit), "published_at").unwrap(), "12");
        assert!(sign(&listing, Some(&old), &Keys::generate()).is_err());
    }
    #[test]
    fn summary_and_status_roundtrip_raw_shapes_until_explicitly_changed_or_cleared() {
        let keys = Keys::generate();
        let original = event(&keys);
        let old = EventBuilder::new(Kind::Custom(30402), &original.content)
            .tags(original.tags.iter().cloned().chain([
                Tag::parse(["summary", "Public summary", "extra"]).unwrap(),
                Tag::parse(["summary", "Second summary", "future"]).unwrap(),
                Tag::parse(["status", "future-status", "extra"]).unwrap(),
                Tag::parse(["status", "another-status"]).unwrap(),
            ]))
            .sign_with_keys(&keys)
            .unwrap();
        let mut listing = parse(&old).unwrap();
        assert_eq!(listing.summary.as_deref(), Some("Public summary"));
        assert_eq!(listing.status.as_deref(), Some("future-status"));
        listing.title = "An unrelated edit".into();
        let signed = sign(&listing, Some(&old), &keys).unwrap();
        let mut expected = tags(&old);
        expected[1][1] = listing.title.clone();
        assert_eq!(tags(&signed), expected);
        listing.summary = Some("Edited summary".into());
        let edited = sign(&listing, Some(&old), &keys).unwrap();
        assert_eq!(parse(&edited).unwrap().summary, listing.summary);
        assert_eq!(
            tags(&edited).iter().filter(|t| t[0] == "summary").count(),
            1
        );
        assert_eq!(
            tags(&edited)
                .iter()
                .filter(|t| t[0] == "status")
                .cloned()
                .collect::<Vec<_>>(),
            tags(&old)
                .iter()
                .filter(|t| t[0] == "status")
                .cloned()
                .collect::<Vec<_>>()
        );
        listing.summary = None;
        listing.status = None;
        let cleared = sign(&listing, Some(&old), &keys).unwrap();
        assert!(!tags(&cleared)
            .iter()
            .any(|t| ["summary", "status"].contains(&t[0].as_str())));
        assert_eq!(cleared.kind, Kind::Custom(30402));
        assert_eq!(parse(&cleared).unwrap().id, "stable");
    }
    #[test]
    fn missing_optional_values_are_not_generated_when_signing_a_new_listing() {
        let listing = Listing {
            id: "stable".into(),
            ..Listing::default()
        };
        let signed = sign(&listing, None, &Keys::generate()).unwrap();
        assert!(!tags(&signed).iter().any(|t| [
            "summary",
            "status",
            "price",
            "vastgoed-language",
            "vastgoed"
        ]
        .contains(&t[0].as_str())));
        let parsed = parse(&signed).unwrap();
        assert!(parsed.summary.is_none() && parsed.status.is_none() && parsed.price.is_none());
        assert!(parsed.facts.is_empty());
    }
    #[test]
    fn registered_input_types_options_ranges_and_repeatability_are_validated_exactly() {
        for (key, valid, invalid) in [
            ("bedrooms", "3", "3.5"),
            ("floor", "-2", "-101"),
            ("latitude", "-90", "90.00000000000000000000001"),
            ("longitude", "180", "180.00000000000000000000001"),
            ("temperature_min", "-273.15", "-273.15000000000000000000001"),
            ("has_building", "false", "unknown"),
            ("availability", "reserved", "future-availability"),
            ("available_from", "2028-02-29", "2027-02-29"),
            (
                "brochure",
                "https://agency.be/info.pdf",
                "http://agency.be/info.pdf",
            ),
        ] {
            assert!(
                fact_issues(key, Some(&Fact::One(valid.into()))).is_empty(),
                "{key}"
            );
            assert!(
                !fact_issues(key, Some(&Fact::One(invalid.into()))).is_empty(),
                "{key}"
            );
        }
        assert!(fact_issues("heating", Some(&Fact::Many(vec!["a".into(), "b".into()]))).is_empty());
        assert!(
            !fact_issues("heating", Some(&Fact::Many(vec!["a".into(), "a".into()]))).is_empty()
        );
        assert!(
            !fact_issues("bedrooms", Some(&Fact::Many(vec!["2".into(), "3".into()]))).is_empty()
        );
        assert!(fact_issues("future-fact", Some(&Fact::One("future-value".into()))).is_empty());
        assert!(!fact_issues("available_from", Some(&Fact::One("+001-01-01".into()))).is_empty());
    }
    #[test]
    fn fact_patch_does_not_rewrite_unedited_unknown_or_array_values() {
        let keys = Keys::generate();
        let old = event(&keys);
        let mut listing = parse(&old).unwrap();
        listing
            .facts
            .insert("bedrooms".into(), Fact::One("4".into()));
        let edit = sign(&listing, Some(&old), &keys).unwrap();
        let mut expected = tags(&old);
        expected.push(vec!["vastgoed".into(), "bedrooms".into(), "4".into()]);
        assert_eq!(tags(&edit), expected);
    }
    #[test]
    fn translation_patch_keeps_unedited_languages_and_extended_tags() {
        let mut raw = vec![
            vec![
                "vastgoed-i18n".into(),
                "fr".into(),
                "Titre".into(),
                "".into(),
                "Corps".into(),
                "future".into(),
            ],
            vec![
                "vastgoed-i18n".into(),
                "de".into(),
                "Titel".into(),
                "".into(),
                "Inhalt".into(),
            ],
        ];
        let original = raw.clone();
        patch_translations(
            &mut raw,
            &[vec![
                "vastgoed-i18n".into(),
                "fr".into(),
                "Titre".into(),
                "".into(),
                "Corps".into(),
            ]],
        );
        assert_eq!(raw, original);
        patch_translations(
            &mut raw,
            &[vec![
                "vastgoed-i18n".into(),
                "de".into(),
                "Neu".into(),
                "".into(),
                "Inhalt".into(),
            ]],
        );
        assert_eq!(raw[0], original[0]);
        assert_eq!(raw[1][2], "Neu");
    }
    #[test]
    fn authoring_shape_and_exact_decimal_validation() {
        for value in [
            "0",
            "6.25",
            "-24",
            "174800",
            "123456789012345678901234567890.01",
        ] {
            assert!(decimal(value), "{value}");
        }
        for value in ["-0", "1.0", "01", "1e6", "+1", "1,5", "NaN", ".5", "1."] {
            assert!(!decimal(value), "{value}");
        }
        let listing = Listing {
            id: "stable".into(),
            title: "Home".into(),
            description: "Body".into(),
            language: "nl-BE".into(),
            ..Listing::default()
        };
        assert!(issues(&listing, None, true).is_empty());
        assert!(issues(&listing, Some(&listing), false).is_empty());
        let event = sign(&listing, None, &Keys::generate()).unwrap();
        assert!(tags(&event).contains(&vec!["vastgoed-schema".into(), SCHEMA.into()]));
        assert!(!tags(&event)
            .iter()
            .any(|t| ["transaction", "living_area"].contains(&t[0].as_str())));
    }
    #[test]
    fn country_jurisdiction_conflicts_require_both_values_not_missing_details() {
        for (country, jurisdiction, conflict) in [
            (None, None, false),
            (Some("BE"), None, false),
            (None, Some("BE-VLG"), false),
            (Some("BE"), Some("BE-VLG"), false),
            (Some("NL"), Some("NL"), false),
            (Some("BE"), Some("NL"), true),
            (Some("NL"), Some("BE-BRU"), true),
        ] {
            let mut listing = Listing::default();
            if let Some(country) = country {
                listing
                    .facts
                    .insert("country".into(), Fact::One(country.into()));
            }
            if let Some(jurisdiction) = jurisdiction {
                listing
                    .facts
                    .insert("jurisdiction".into(), Fact::One(jurisdiction.into()));
            }
            let issues = issues(&listing, None, true);
            assert_eq!(
                issues
                    .iter()
                    .any(|issue| issue == "Country and jurisdiction disagree"),
                conflict
            );
            assert!(!issues
                .iter()
                .any(|issue| issue.starts_with("Review required:")));
        }
    }
    #[test]
    fn missing_metadata_and_price_terms_publish_without_placeholder_tags() {
        let mut listing = Listing {
            id: "minimal".into(),
            title: "Home".into(),
            description: "## Home\n\nDescription".into(),
            language: "nl".into(),
            ..Default::default()
        };
        assert_eq!(
            registry_fields()
                .iter()
                .filter(|f| f["requiredByProfile"] == true)
                .count(),
            5
        );
        assert!(issues(&listing, None, true).is_empty());
        let signed = sign(&listing, None, &Keys::generate()).unwrap();
        let parsed = parse(&signed).unwrap();
        assert!(parsed.facts.is_empty());
        assert!(parsed.price.is_none());
        assert!(!tags(&signed)
            .iter()
            .any(|tag| ["vastgoed", "price"].contains(&tag[0].as_str())));

        listing.price = Some(Price {
            amount: "1200".into(),
            currency: "EUR".into(),
            frequency: None,
        });
        for transaction in [None, Some("rent"), Some("sale")] {
            if let Some(transaction) = transaction {
                listing
                    .facts
                    .insert("transaction".into(), Fact::One(transaction.into()));
            }
            assert!(issues(&listing, None, true).is_empty());
            let signed = sign(&listing, None, &Keys::generate()).unwrap();
            assert!(tags(&signed).contains(&vec!["price".into(), "1200".into(), "EUR".into()]));
            assert!(!parse(&signed).unwrap().facts.contains_key("price_basis"));
            assert!(!parse(&signed).unwrap().facts.contains_key("price_mode"));
        }
    }
    #[test]
    fn optional_inputs_still_reject_invalid_values_and_explicit_pricing_conflicts() {
        let listing = Listing {
            id: "valid".into(),
            title: "Home".into(),
            description: "Body".into(),
            language: "nl".into(),
            price: Some(Price {
                amount: "1200".into(),
                currency: "EUR".into(),
                frequency: None,
            }),
            ..Default::default()
        };
        for (key, value) in [
            ("category", "unknown"),
            ("transaction", "unknown"),
            ("country", ""),
            ("jurisdiction", ""),
            ("has_building", "unknown"),
            ("bedrooms", "3.5"),
            ("price_basis", "per-m2"),
            ("price_mode", "on-request"),
        ] {
            let mut invalid = listing.clone();
            invalid.facts.insert(key.into(), Fact::One(value.into()));
            assert!(!issues(&invalid, None, true).is_empty(), "{key}");
        }
        for (amount, currency, frequency) in [
            ("-1", "EUR", None),
            ("1.0", "EUR", None),
            ("1200", "", None),
            ("1200", "eur", None),
            ("1200", "EURO", None),
            ("1200", "EUR", Some("")),
            ("1200", "EUR", Some("sometimes")),
        ] {
            let mut invalid = listing.clone();
            invalid.price = Some(Price {
                amount: amount.into(),
                currency: currency.into(),
                frequency: frequency.map(str::to_owned),
            });
            assert!(!issues(&invalid, None, true).is_empty(), "{invalid:?}");
        }
        let mut invalid = listing.clone();
        invalid
            .facts
            .insert("transaction".into(), Fact::One("sale".into()));
        invalid.price.as_mut().unwrap().frequency = Some("month".into());
        assert!(issues(&invalid, None, true)
            .iter()
            .any(|s| s.contains("switching to sale")));
        for key in ["price_basis", "rate_amount", "rate_area"] {
            let mut invalid = listing.clone();
            invalid.price = None;
            invalid
                .facts
                .insert("price_mode".into(), Fact::One("on-request".into()));
            invalid.facts.insert(
                key.into(),
                Fact::One(if key == "price_basis" { "total" } else { "12" }.into()),
            );
            assert!(
                issues(&invalid, None, true)
                    .iter()
                    .any(|s| s.contains("On-request")),
                "{key}"
            );
        }
        for field in ["id", "title", "description", "language"] {
            let mut invalid = listing.clone();
            match field {
                "id" => invalid.id.clear(),
                "title" => invalid.title.clear(),
                "description" => invalid.description = "{\"body\":\"not Markdown\"}".into(),
                "language" => invalid.language = "not a language".into(),
                _ => unreachable!(),
            }
            assert!(!issues(&invalid, None, true).is_empty(), "{field}");
        }
    }
    #[test]
    fn timestamp_collision_is_an_error_not_silent_truncation() {
        struct Collisions(Vec<Event>);
        impl Relay for Collisions {
            fn query(&mut self, _: &str, filter: Value) -> Result<Vec<Event>> {
                assert_eq!(filter["limit"], 100);
                Ok(self.0.clone())
            }
            fn send(&mut self, _: &str, _: &Event) -> Result<Outcome> {
                panic!("discovery must never send")
            }
        }
        let keys = Keys::generate();
        let events = (0..100)
            .map(|i| {
                EventBuilder::new(Kind::Custom(30402), "Body")
                    .tag(Tag::parse(["d", &i.to_string()]).unwrap())
                    .custom_created_at(Timestamp::from(10))
                    .sign_with_keys(&keys)
                    .unwrap()
            })
            .collect();
        assert!(inventory(
            &mut Collisions(events),
            "ignored",
            &keys.public_key().to_hex()
        )
        .unwrap_err()
        .to_string()
        .contains("collision"));
    }
    fn server(
        task: impl FnOnce(WebSocket<TcpStream>) + Send + 'static,
    ) -> (TcpStream, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let thread = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            task(tungstenite::accept(stream).unwrap());
        });
        (stream, thread)
    }
    #[test]
    fn address_fallback_includes_websocket_upgrade_and_preserves_headers() {
        use tungstenite::handshake::server::{ErrorResponse, Request, Response};
        let failed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let healthy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addresses = [failed.local_addr().unwrap(), healthy.local_addr().unwrap()];
        let first = std::thread::spawn(move || {
            let (stream, _) = failed.accept().unwrap();
            let result = tungstenite::accept_hdr(stream, |_: &Request, _: Response| {
                let mut response = ErrorResponse::new(None);
                *response.status_mut() = tungstenite::http::StatusCode::SERVICE_UNAVAILABLE;
                Err(response)
            });
            assert!(result.is_err());
        });
        let second = std::thread::spawn(move || {
            let (stream, _) = healthy.accept().unwrap();
            let mut socket = tungstenite::accept_hdr(stream, |req: &Request, res: Response| {
                assert_eq!(req.headers()["Host"], "relay.localhost");
                assert_eq!(req.headers()["Cache-Control"], "no-cache");
                assert_eq!(req.headers()["Pragma"], "no-cache");
                assert_eq!(req.headers()["Accept"], "*/*");
                assert_eq!(req.headers()["User-Agent"], crate::net::USER_AGENT);
                Ok(res)
            })
            .unwrap();
            assert!(matches!(socket.read().unwrap(), Message::Close(_)));
        });
        let mut socket = connect_addresses(
            &Url::parse("ws://relay.localhost/").unwrap(),
            &addresses,
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap();
        socket.close(None).unwrap();
        first.join().unwrap();
        second.join().unwrap();
    }
    #[test]
    fn handshake_deadline_bounds_stalled_tls_and_websocket_across_all_addresses() {
        for scheme in ["ws", "wss"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let (release, wait) = std::sync::mpsc::channel::<()>();
            let thread = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                // Keep TCP alive but never complete TLS or HTTP upgrade.
                let _ = wait.recv_timeout(Duration::from_secs(2));
                drop(stream);
            });
            let start = Instant::now();
            let error = connect_addresses(
                &Url::parse(&format!("{scheme}://relay.localhost/")).unwrap(),
                &[address; 32],
                start + Duration::from_millis(100),
            )
            .unwrap_err();
            assert!(error.transient, "{error:?}");
            assert!(
                start.elapsed() < Duration::from_secs(1),
                "one deadline, not 32 timeouts"
            );
            release.send(()).unwrap();
            thread.join().unwrap();
        }
    }
    #[test]
    fn tls_disconnect_falls_back_but_tls_validation_failure_stops_address_fallback() {
        let disconnected = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let invalid = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let untouched = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        untouched.set_nonblocking(true).unwrap();
        let addresses = [
            disconnected.local_addr().unwrap(),
            invalid.local_addr().unwrap(),
            untouched.local_addr().unwrap(),
        ];
        let first = std::thread::spawn(move || {
            let (mut stream, _) = disconnected.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut hello = [0; 4096];
            assert!(stream.read(&mut hello).unwrap() > 0);
            assert_eq!(hello[0], 22, "TLS handshake, not plaintext WS");
            stream.shutdown(std::net::Shutdown::Both).unwrap();
        });
        let second = std::thread::spawn(move || {
            let (mut stream, _) = invalid.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut hello = [0; 4096];
            assert!(stream.read(&mut hello).unwrap() > 0);
            assert_eq!(hello[0], 22);
            // A fatal bad_certificate TLS alert is a validation failure, not a
            // transient transport disconnect. No trusted test certificates needed.
            stream.write_all(&[21, 3, 3, 0, 2, 2, 42]).unwrap();
            let _ = stream.read(&mut hello);
        });
        let error = connect_addresses(
            &Url::parse("wss://relay.localhost/").unwrap(),
            &addresses,
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(!error.transient, "{error:?}");
        assert_eq!(
            untouched.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        first.join().unwrap();
        second.join().unwrap();
    }
    #[test]
    fn only_narrow_transport_failures_are_retried_and_only_once() {
        use tungstenite::{
            error::{ProtocolError, TlsError},
            Error,
        };
        for (failure, expected) in [
            (
                Error::Io(io::Error::new(io::ErrorKind::ConnectionReset, "reset")),
                2,
            ),
            (
                Error::Io(io::Error::new(io::ErrorKind::TimedOut, "timeout")),
                2,
            ),
            (
                Error::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid certificate",
                )),
                1,
            ),
            (Error::Tls(TlsError::InvalidDnsName), 1),
            (
                Error::Protocol(ProtocolError::ResetWithoutClosingHandshake),
                2,
            ),
            (Error::Protocol(ProtocolError::HandshakeIncomplete), 1),
            (
                Error::Protocol(ProtocolError::SecWebSocketAcceptKeyMismatch),
                1,
            ),
            (
                Error::Http(
                    tungstenite::http::Response::builder()
                        .status(401)
                        .body(None)
                        .unwrap(),
                ),
                1,
            ),
            (
                Error::Http(
                    tungstenite::http::Response::builder()
                        .status(403)
                        .body(None)
                        .unwrap(),
                ),
                1,
            ),
        ] {
            let failure = TransportFailure::from(failure);
            let mut failure = Some(failure);
            let mut calls = 0;
            let result: TransportResult<()> = retry_transient(|| {
                calls += 1;
                Err(failure
                    .take()
                    .unwrap_or_else(|| TransportFailure::from(Error::ConnectionClosed)))
            });
            assert!(result.is_err());
            assert_eq!(calls, expected);
        }
    }
    #[test]
    fn read_only_retry_discards_partial_events_and_requires_fresh_matching_eose() {
        for abrupt in [false, true] {
            let partial = event(&Keys::generate());
            let expected = event(&Keys::generate());
            let complete = expected.clone();
            let filter = json!({"kinds":[30402],"limit":100});
            let first_filter = filter.clone();
            let (old_id, previous_id) = std::sync::mpsc::channel();
            let (first, first_thread) = server(move |mut ws| {
                let req = read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap();
                assert_eq!(req[2], first_filter);
                old_id.send(req[1].clone()).unwrap();
                ws.send(Message::Text(
                    json!(["EVENT", req[1], partial]).to_string().into(),
                ))
                .unwrap();
                if abrupt {
                    drop(ws);
                } else {
                    ws.close(None).unwrap();
                }
            });
            let second_filter = filter.clone();
            let (second, second_thread) = server(move |mut ws| {
                let req = read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap();
                assert_eq!(req[2], second_filter);
                let old_id = previous_id.recv_timeout(Duration::from_secs(2)).unwrap();
                assert_ne!(req[1], old_id);
                ws.send(Message::Text(json!(["EOSE", old_id]).to_string().into()))
                    .unwrap();
                ws.send(Message::Text(
                    json!(["EVENT", req[1], complete]).to_string().into(),
                ))
                .unwrap();
                ws.send(Message::Text(json!(["EOSE", req[1]]).to_string().into()))
                    .unwrap();
                assert_eq!(
                    read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap()[0],
                    "CLOSE"
                );
            });
            let mut streams = vec![second, first];
            let mut calls = 0;
            let events = query_with(
                || {
                    calls += 1;
                    Ok(
                        tungstenite::client("ws://localhost", streams.pop().unwrap())
                            .unwrap()
                            .0,
                    )
                },
                filter,
            )
            .unwrap();
            assert_eq!(calls, 2);
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].as_json(), expected.as_json());
            first_thread.join().unwrap();
            second_thread.join().unwrap();
        }
    }
    #[test]
    fn unsolicited_auth_challenge_does_not_prevent_public_query_eose() {
        let (stream, thread) = server(move |mut ws| {
            let req = read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap();
            ws.send(Message::Text(
                json!(["AUTH", "challenge"]).to_string().into(),
            ))
            .unwrap();
            ws.send(Message::Text(json!(["EOSE", req[1]]).to_string().into()))
                .unwrap();
            assert_eq!(
                read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap(),
                json!(["CLOSE", req[1]])
            );
        });
        let mut stream = Some(stream);
        let mut calls = 0;
        let events = query_with(
            || {
                calls += 1;
                Ok(tungstenite::client(
                    "ws://localhost",
                    stream.take().expect("public query must not reconnect"),
                )
                .unwrap()
                .0)
            },
            json!({"kinds":[0]}),
        )
        .unwrap();
        assert!(events.is_empty());
        assert_eq!(calls, 1);
        thread.join().unwrap();
    }
    #[test]
    fn invalid_signature_protocol_and_auth_queries_never_retry() {
        for mode in ["signature", "json", "shape", "eose", "closed", "policy"] {
            let mode = mode.to_owned();
            let (stream, thread) = server(move |mut ws| {
                let req = read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap();
                let message = match mode.as_str() {
                    "signature" => {
                        let signed = event(&Keys::generate());
                        let mut invalid: Value = serde_json::from_str(&signed.as_json()).unwrap();
                        invalid["content"] = json!("tampered");
                        json!(["EVENT", req[1], invalid]).to_string()
                    }
                    "json" => "not json".into(),
                    "shape" => "{}".into(),
                    "eose" => json!(["EOSE", req[1], "extra"]).to_string(),
                    "policy" => {
                        ws.close(Some(tungstenite::protocol::CloseFrame {
                            code: tungstenite::protocol::frame::coding::CloseCode::Policy,
                            reason: "authentication required".into(),
                        }))
                        .unwrap();
                        return;
                    }
                    _ => json!(["CLOSED", req[1], "auth-required: denied"]).to_string(),
                };
                ws.send(Message::Text(message.into())).unwrap();
            });
            let mut stream = Some(stream);
            let mut calls = 0;
            let error = query_with(
                || {
                    calls += 1;
                    Ok(tungstenite::client(
                        "ws://localhost",
                        stream.take().expect("must not reconnect"),
                    )
                    .unwrap()
                    .0)
                },
                json!({"kinds":[0]}),
            )
            .unwrap_err();
            assert!(!error.transient);
            assert_eq!(calls, 1);
            thread.join().unwrap();
        }
    }
    #[test]
    fn publication_retries_connect_only_never_uncertain_send_or_rejection() {
        for mode in ["accepted", "uncertain", "abrupt", "rejected"] {
            let signed = event(&Keys::generate());
            let expected = signed.clone();
            let (stream, thread) = server(move |mut ws| {
                let message = read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap();
                assert_eq!(message[0], "EVENT");
                assert_eq!(
                    message[1],
                    serde_json::from_str::<Value>(&expected.as_json()).unwrap()
                );
                if mode == "abrupt" {
                    drop(ws);
                } else if mode == "uncertain" {
                    ws.close(None).unwrap();
                } else {
                    ws.send(Message::Text(
                        json!(["OK", expected.id.to_hex(), mode == "accepted", "blocked"])
                            .to_string()
                            .into(),
                    ))
                    .unwrap();
                }
            });
            let mut stream = Some(stream);
            let mut calls = 0;
            let result = send_with(
                || {
                    calls += 1;
                    if calls == 1 {
                        return Err(tungstenite::Error::Io(io::Error::new(
                            io::ErrorKind::ConnectionRefused,
                            "temporary connect failure",
                        ))
                        .into());
                    }
                    Ok(tungstenite::client(
                        "ws://localhost",
                        stream.take().expect("never reconnect after EVENT"),
                    )
                    .unwrap()
                    .0)
                },
                &signed,
            );
            assert_eq!(calls, 2);
            match mode {
                "accepted" => assert_eq!(result.unwrap(), Outcome::Accepted),
                "rejected" => assert_eq!(result.unwrap(), Outcome::Rejected("blocked".into())),
                _ => assert!(result
                    .unwrap_err()
                    .to_string()
                    .contains("delivery uncertain")),
            }
            thread.join().unwrap();
        }
    }
    #[test]
    fn invalid_publication_never_connects_and_partial_event_write_never_reconnects() {
        struct PartialWrite(bool);
        impl Read for PartialWrite {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                panic!("a partial send must fail before reading an acknowledgement")
            }
        }
        impl Write for PartialWrite {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.0 {
                    self.0 = false;
                    Ok(bytes.len().min(3))
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "partial EVENT write",
                    ))
                }
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let signed = event(&Keys::generate());
        let mut invalid: Value = serde_json::from_str(&signed.as_json()).unwrap();
        invalid["content"] = json!("tampered");
        let invalid = Event::from_json(invalid.to_string()).unwrap();
        let error =
            send_with::<PartialWrite>(|| panic!("invalid signature must not connect"), &invalid)
                .unwrap_err();
        assert!(error.to_string().contains("Invalid stored signature"));
        let mut calls = 0;
        let error = send_with(
            || {
                calls += 1;
                Ok(WebSocket::from_raw_socket(
                    PartialWrite(true),
                    tungstenite::protocol::Role::Client,
                    None,
                ))
            },
            &signed,
        )
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(error.to_string().contains("delivery uncertain"));
    }
    #[test]
    fn websocket_upgrade_includes_relay_frontend_headers_without_sending_events() {
        use tungstenite::handshake::server::{ErrorResponse, Request, Response};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            // Both the original request and cache headers alone failed against Damus.
            for expected in [false, false, true] {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let result =
                    tungstenite::accept_hdr(stream, |request: &Request, response: Response| {
                        let no_cache = request
                            .headers()
                            .get("Cache-Control")
                            .is_some_and(|v| v == "no-cache")
                            && request
                                .headers()
                                .get("Pragma")
                                .is_some_and(|v| v == "no-cache");
                        let compatible =
                            no_cache && request.headers().get("Accept").is_some_and(|v| v == "*/*");
                        assert_eq!(compatible, expected);
                        if compatible {
                            assert_eq!(request.uri().path(), "/");
                            assert_eq!(request.headers()["User-Agent"], crate::net::USER_AGENT);
                            Ok(response)
                        } else {
                            let mut response = ErrorResponse::new(None);
                            *response.status_mut() =
                                tungstenite::http::StatusCode::SERVICE_UNAVAILABLE;
                            Err(response)
                        }
                    });
                if expected {
                    let mut socket = result.unwrap();
                    assert!(matches!(socket.read().unwrap(), Message::Close(_)));
                } else {
                    assert!(result.is_err());
                }
            }
        });
        let stream = TcpStream::connect(address).unwrap();
        let error = tungstenite::client("ws://localhost", stream).unwrap_err();
        assert!(error.to_string().contains("503 Service Unavailable"));
        let mut partial = handshake_request(&Url::parse("ws://localhost").unwrap()).unwrap();
        partial.headers_mut().remove("Accept");
        let error = tungstenite::client(partial, TcpStream::connect(address).unwrap()).unwrap_err();
        assert!(error.to_string().contains("503 Service Unavailable"));
        let request = handshake_request(&Url::parse("ws://localhost").unwrap()).unwrap();
        let (mut client, _) =
            tungstenite::client(request, TcpStream::connect(address).unwrap()).unwrap();
        client.close(None).unwrap();
        thread.join().unwrap();
    }

    #[test]
    #[ignore = "requires public network; only reads using a throwaway public key, never publishes"]
    fn live_relay_websocket_handshakes() {
        let public = Keys::generate().public_key().to_hex();
        for (relay, kind) in [
            ("wss://relay.damus.io", 0),
            ("wss://relay.vastgoed.net", 30402),
            ("wss://nos.lol", 0),
        ] {
            println!("Read-only WebSocket handshake: {relay}");
            let mut socket = connect(relay, Instant::now() + Duration::from_secs(45)).unwrap();
            let events = query_socket(
                &mut socket,
                json!({"authors":[public],"kinds":[kind],"limit":1}),
            )
            .unwrap();
            assert!(events.is_empty());
            socket.close(None).unwrap();
        }
    }

    #[test]
    fn native_websocket_matching_ok_positive_rejected_and_uncertain() {
        for outcome in ["accepted", "rejected", "uncertain"] {
            let event = event(&Keys::generate());
            let expected = event.clone();
            let (stream, thread) = server(move |mut ws| {
                let message = read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap();
                assert_eq!(message[0], "EVENT");
                let got = Event::from_json(message[1].to_string()).unwrap();
                assert_eq!(got.id, expected.id);
                ws.send(Message::Text(
                    json!(["OK", "unrelated-id", true, ""]).to_string().into(),
                ))
                .unwrap();
                if outcome != "uncertain" {
                    ws.send(Message::Text(
                        json!([
                            "OK",
                            expected.id.to_hex(),
                            outcome == "accepted",
                            "blocked: review"
                        ])
                        .to_string()
                        .into(),
                    ))
                    .unwrap();
                } else {
                    ws.close(None).unwrap();
                }
            });
            let (mut client, _) = tungstenite::client("ws://localhost", stream).unwrap();
            let result = send_socket(&mut client, &event);
            match outcome {
                "accepted" => assert_eq!(result.unwrap(), Outcome::Accepted),
                "rejected" => assert!(matches!(result.unwrap(), Outcome::Rejected(_))),
                _ => assert!(result.is_err()),
            }
            thread.join().unwrap();
        }
    }
    #[test]
    fn native_read_subscription_waits_for_matching_eose_and_verifies_original_event() {
        let event = event(&Keys::generate());
        let expected = event.clone();
        let (stream, thread) = server(move |mut ws| {
            let req = read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap();
            assert_eq!(req[0], "REQ");
            ws.send(Message::Text(json!(["EOSE", "other"]).to_string().into()))
                .unwrap();
            ws.send(Message::Text(
                format!("[\"EVENT\",{},{}]", req[1], expected.as_json()).into(),
            ))
            .unwrap();
            ws.send(Message::Text(json!(["EOSE", req[1]]).to_string().into()))
                .unwrap();
            let closed = read(&mut ws, Instant::now() + Duration::from_secs(2)).unwrap();
            assert_eq!(closed[0], "CLOSE");
        });
        let (mut client, _) = tungstenite::client("ws://localhost", stream).unwrap();
        let got = query_socket(&mut client, json!({"kinds":[30402],"limit":100})).unwrap();
        assert_eq!(got[0].as_json(), event.as_json());
        thread.join().unwrap();
    }
}
