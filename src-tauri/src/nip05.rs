//! Explicit NIP-05 setup and bounded, read-only domain checks.
use crate::{fail, net, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::Read,
    time::{Duration, Instant},
};
use url::Url;

pub(crate) const MAX_AGE: u64 = 24 * 60 * 60;
const JSON_LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Nip05Setup {
    #[default]
    NotStarted,
    Skipped,
    Configured,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Nip05Status {
    #[default]
    Unchecked,
    Match,
    Mismatch,
    Unavailable,
    Invalid,
    Stale,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Nip05State {
    pub setup: Nip05Setup,
    pub identifier: Option<String>,
    pub checked_at: Option<u64>,
    pub status: Nip05Status,
    pub message: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Nip05Document {
    pub identifier: String,
    pub url: String,
    pub json: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Saved {
    pub skipped: bool,
    pub revision: u64,
    pub evidence: Option<Evidence>,
}
impl Saved {
    pub(crate) fn state(&self, public: &str, claim: Option<&str>, now: u64) -> Nip05State {
        let mut state = Nip05State {
            setup: if claim.is_some() {
                Nip05Setup::Configured
            } else if self.skipped {
                Nip05Setup::Skipped
            } else {
                Nip05Setup::NotStarted
            },
            identifier: claim.map(str::to_owned),
            ..Nip05State::default()
        };
        if let Some(evidence) = self.evidence.as_ref().filter(|e| e.public == public) {
            state.identifier = Some(evidence.identifier.clone());
            state.checked_at = evidence.checked_at;
            state.status = evidence.status;
            state.message = evidence.message.clone();
            if evidence.checked_at.is_some() && !evidence.fresh(now) {
                state.status = Nip05Status::Stale;
                state.message =
                    Some("This check has expired; check the domain again before publishing".into());
            }
        }
        state
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Evidence {
    pub public: String,
    pub identifier: String,
    pub checked_at: Option<u64>,
    pub status: Nip05Status,
    pub message: Option<String>,
}
impl Evidence {
    pub(crate) fn fresh(&self, now: u64) -> bool {
        self.checked_at
            .is_some_and(|at| at <= now && now - at <= MAX_AGE)
    }
}

pub(crate) fn identifier(value: &str) -> Result<(String, Url)> {
    if value.len() > 320 || !value.is_ascii() {
        return Err(fail("Use a handle@public-domain NIP-05 identifier"));
    }
    let value = value.trim().to_ascii_lowercase();
    let (handle, domain) = value
        .split_once('@')
        .ok_or_else(|| fail("Use a handle@public-domain NIP-05 identifier"))?;
    if handle.is_empty()
        || handle.len() > 64
        || !handle
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
        || domain.is_empty()
        || !domain
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b".-".contains(&c))
    {
        return Err(fail(
            "Use a lowercase handle (a-z, 0-9, ., _, -) and a public DNS domain",
        ));
    }
    let url = net::https_url(&format!("https://{domain}/.well-known/nostr.json"))?;
    if url.host_str() != Some(domain) {
        return Err(fail("Use the exact public DNS domain for NIP-05"));
    }
    Ok((value, url))
}

pub(crate) fn document(value: &str, public: &str) -> Result<Nip05Document> {
    if public.len() != 64
        || !public.bytes().all(|c| c.is_ascii_hexdigit())
        || ::nostr::PublicKey::from_hex(public).is_err()
    {
        return Err(fail("NIP-05 requires the active hexadecimal public key"));
    }
    let (identifier, url) = identifier(value)?;
    let handle = identifier.split_once('@').expect("validated identifier").0;
    let json =
        serde_json::to_string_pretty(&json!({"names": {handle: public.to_ascii_lowercase()}}))?;
    Ok(Nip05Document {
        identifier,
        url: url.to_string(),
        json,
    })
}

pub(crate) struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub(crate) fn fetch(url: &Url) -> Result<Response> {
    let deadline = Instant::now() + Duration::from_secs(12);
    let client = net::pinned_client(url)?;
    let timeout = deadline.saturating_duration_since(Instant::now());
    if timeout.is_zero() {
        return Err(fail("NIP-05 request deadline exceeded"));
    }
    let mut response = client
        .get(url.clone())
        .timeout(timeout)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .map_err(|_| fail("NIP-05 HTTPS read unavailable"))?;
    let status = response.status().as_u16();
    // The pinned client never follows redirects, including same-host redirects.
    if status != 200 {
        return Ok(Response {
            status,
            body: Vec::new(),
        });
    }
    if response
        .content_length()
        .is_some_and(|n| n > JSON_LIMIT as u64)
    {
        return Err(fail("NIP-05 JSON exceeds 64 KB"));
    }
    let mut body = Vec::new();
    response
        .by_ref()
        .take(JSON_LIMIT as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|_| fail("NIP-05 response incomplete"))?;
    if body.len() > JSON_LIMIT || Instant::now() >= deadline {
        return Err(fail("NIP-05 response exceeded its size or time limit"));
    }
    Ok(Response { status, body })
}

struct UniqueKeys;
impl<'de> Deserialize<'de> for UniqueKeys {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueKeys;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("JSON without duplicate object keys")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<UniqueKeys, M::Error> {
                let mut keys = HashSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !keys.insert(key) {
                        return Err(serde::de::Error::custom("Duplicate JSON object key"));
                    }
                    map.next_value::<UniqueKeys>()?;
                }
                Ok(UniqueKeys)
            }
            fn visit_seq<S: serde::de::SeqAccess<'de>>(
                self,
                mut seq: S,
            ) -> std::result::Result<UniqueKeys, S::Error> {
                while seq.next_element::<UniqueKeys>()?.is_some() {}
                Ok(UniqueKeys)
            }
            fn visit_bool<E: serde::de::Error>(
                self,
                _: bool,
            ) -> std::result::Result<UniqueKeys, E> {
                Ok(UniqueKeys)
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> std::result::Result<UniqueKeys, E> {
                Ok(UniqueKeys)
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> std::result::Result<UniqueKeys, E> {
                Ok(UniqueKeys)
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> std::result::Result<UniqueKeys, E> {
                Ok(UniqueKeys)
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> std::result::Result<UniqueKeys, E> {
                Ok(UniqueKeys)
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<UniqueKeys, E> {
                Ok(UniqueKeys)
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

pub(crate) fn outcome(
    public: &str,
    identifier: &str,
    response: Result<Response>,
) -> (Nip05Status, String) {
    let response = match response {
        Ok(response) => response,
        Err(_) => {
            return (
                Nip05Status::Unavailable,
                "The domain could not be checked; retry later".into(),
            )
        }
    };
    if (300..400).contains(&response.status) {
        return (
            Nip05Status::Unavailable,
            "Redirects are not allowed; serve nostr.json at the exact domain URL".into(),
        );
    }
    if response.status != 200 {
        return (
            Nip05Status::Unavailable,
            "The domain did not return HTTP 200 for nostr.json".into(),
        );
    }
    let invalid = || {
        (
            Nip05Status::Invalid,
            "The domain returned an invalid NIP-05 JSON document".into(),
        )
    };
    if response.body.len() > JSON_LIMIT {
        return invalid();
    }
    // Validate recursively before Value can discard duplicate keys, including in
    // unknown fields. Both passes retain serde_json's depth limit and the byte cap.
    if serde_json::from_slice::<UniqueKeys>(&response.body).is_err() {
        return invalid();
    }
    let value: Value = match serde_json::from_slice(&response.body) {
        Ok(value) => value,
        Err(_) => return invalid(),
    };
    let Some(names) = value.get("names").and_then(Value::as_object) else {
        return invalid();
    };
    let handle = identifier.split_once('@').expect("validated identifier").0;
    let Some(key) = names.get(handle) else {
        return (
            Nip05Status::Mismatch,
            "The domain has no mapping for this handle".into(),
        );
    };
    let Some(key) = key
        .as_str()
        .filter(|key| key.len() == 64 && key.bytes().all(|c| c.is_ascii_hexdigit()))
    else {
        return invalid();
    };
    if ::nostr::PublicKey::from_hex(key).is_err() {
        return invalid();
    }
    if !key.eq_ignore_ascii_case(public) {
        return (
            Nip05Status::Mismatch,
            "The handle maps to a different public key".into(),
        );
    }
    (
        Nip05Status::Match,
        "The domain maps this handle to the active public key; valid for 24 hours".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_contains_only_canonical_identifier_and_hex_public_key() {
        let keys = ::nostr::Keys::generate();
        let public = keys.public_key().to_hex();
        let doc = document(" Agent_1@WWW.Agency.be ", &public).unwrap();
        assert_eq!(doc.identifier, "agent_1@www.agency.be");
        assert_eq!(doc.url, "https://www.agency.be/.well-known/nostr.json");
        assert_eq!(
            serde_json::from_str::<Value>(&doc.json).unwrap(),
            json!({"names":{"agent_1":public}})
        );
        assert!(!doc.json.contains("npub"));
        assert!(!doc.json.contains(&keys.secret_key().to_secret_hex()));
        assert!(document("a@agency.be", "npub1invalid").is_err());
    }

    #[test]
    fn identifiers_reject_local_hosts_urls_ports_and_unsafe_handles() {
        for value in [
            "",
            "agency.be",
            "a@@agency.be",
            "a@localhost",
            "a@agency.local",
            "a@127.0.0.1",
            "a@[::1]",
            "a@agency.be:443",
            "a@agency.be/path",
            "a@agency.be?x=1",
            "a@agency.be#x",
            "a@agency.be.",
            "a@-agency.be",
            "a+b@agency.be",
            "a b@agency.be",
            "\u{e9}@agency.be",
            "a@internal",
            "a@agency.test",
        ] {
            assert!(identifier(value).is_err(), "{value}");
        }
        assert_ne!(
            identifier("a@agency.be").unwrap().1,
            identifier("a@www.agency.be").unwrap().1
        );
    }

    #[test]
    fn duplicate_keys_are_invalid_at_every_depth_including_escaped_keys() {
        let public = ::nostr::Keys::generate().public_key().to_hex();
        let names = json!({"a": public}).to_string();
        for body in [
            format!(r#"{{"names":{names},"names":{names}}}"#),
            format!(r#"{{"names":{names},"\u006eames":{names}}}"#),
            format!(r#"{{"names":{{"a":"{public}","a":"{public}"}}}}"#),
            format!(r#"{{"names":{{"a":"wrong","a":"{public}"}}}}"#),
            format!(r#"{{"names":{{"a":"{public}","\u0061":"{public}"}}}}"#),
            format!(r#"{{"names":{names},"unknown":{{"nested":{{"x":1,"x":2}}}}}}"#),
            format!(r#"{{"names":{names},"unknown":[{{"x":1,"x":2}}]}}"#),
            format!(r#"{{"names":{names},"unknown":null,"unknown":false}}"#),
        ] {
            assert_eq!(
                outcome(
                    &public,
                    "a@agency.be",
                    Ok(Response {
                        status: 200,
                        body: body.into_bytes()
                    })
                )
                .0,
                Nip05Status::Invalid
            );
        }
        let body = format!(
            r#"{{"names":{names},"unknown":[{{"x":1}},{{"x":2}}],"values":[true,false,null,-1,1.5,1e400,"text"]}}"#
        );
        assert_eq!(
            outcome(
                &public,
                "a@agency.be",
                Ok(Response {
                    status: 200,
                    body: body.into_bytes()
                })
            )
            .0,
            Nip05Status::Match
        );
    }

    #[test]
    fn duplicate_validation_retains_byte_depth_and_complete_document_bounds() {
        let public = ::nostr::Keys::generate().public_key().to_hex();
        let mut body = json!({"names":{"a":public}}).to_string().into_bytes();
        body.resize(JSON_LIMIT, b' ');
        assert_eq!(
            outcome(
                &public,
                "a@agency.be",
                Ok(Response {
                    status: 200,
                    body: body.clone()
                })
            )
            .0,
            Nip05Status::Match
        );
        body.push(b' ');
        assert_eq!(
            outcome(&public, "a@agency.be", Ok(Response { status: 200, body })).0,
            Nip05Status::Invalid
        );
        let deep = format!(
            r#"{{"names":{{"a":"{public}"}},"extra":{}0{}}}"#,
            "[".repeat(128),
            "]".repeat(128)
        );
        let trailing = format!(r#"{{"names":{{"a":"{public}"}}}} {{}}"#);
        for body in [deep, trailing] {
            assert_eq!(
                outcome(
                    &public,
                    "a@agency.be",
                    Ok(Response {
                        status: 200,
                        body: body.into_bytes()
                    })
                )
                .0,
                Nip05Status::Invalid
            );
        }
    }

    #[test]
    fn checks_distinguish_mapping_errors_invalid_json_network_and_redirects() {
        let public = ::nostr::Keys::generate().public_key().to_hex();
        let other = ::nostr::Keys::generate().public_key().to_hex();
        for (body, expected) in [
            (
                json!({"names":{"a":public},"relays":{"ignored":["wss://untrusted.be"]}})
                    .to_string(),
                Nip05Status::Match,
            ),
            (
                json!({"names":{"a":other}}).to_string(),
                Nip05Status::Mismatch,
            ),
            ("{\"names\":{}}".into(), Nip05Status::Mismatch),
            (
                "{\"names\":{\"a\":\"npub1invalid\"}}".into(),
                Nip05Status::Invalid,
            ),
            ("[]".into(), Nip05Status::Invalid),
            ("not JSON".into(), Nip05Status::Invalid),
        ] {
            assert_eq!(
                outcome(
                    &public,
                    "a@agency.be",
                    Ok(Response {
                        status: 200,
                        body: body.into_bytes()
                    })
                )
                .0,
                expected
            );
        }
        for status in [301, 302, 307, 308, 404, 500] {
            assert_eq!(
                outcome(
                    &public,
                    "a@agency.be",
                    Ok(Response {
                        status,
                        body: Vec::new()
                    })
                )
                .0,
                Nip05Status::Unavailable
            );
        }
        assert_eq!(
            outcome(&public, "a@agency.be", Err(fail("offline"))).0,
            Nip05Status::Unavailable
        );
        assert_eq!(
            outcome(
                &public,
                "a@agency.be",
                Ok(Response {
                    status: 200,
                    body: vec![b' '; JSON_LIMIT + 1]
                })
            )
            .0,
            Nip05Status::Invalid
        );
    }
}
