use crate::{
    fail,
    media::hash,
    net::{Fetch, BODY_LIMIT},
    Fact, Listing, Price, Result, ScanError, ScanPhase, ScanProgress, ScanReport,
};
use quick_xml::{events::Event as XmlEvent, Reader};
use scraper::{ElementRef, Html, Selector};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    io::Read,
};
use url::Url;

const MAX_PAGES: usize = 4096;
const MAX_SITEMAPS: usize = 512;
const MAX_GRAPH_NODES: usize = 4096;
const MAX_GRAPH_DEPTH: usize = 32;
const MAX_GRAPH_CANDIDATES: usize = 128;
const MAX_EVIDENCE: usize = 12_000;
#[derive(Default)]
pub(crate) struct Scan {
    pub demo: bool,
    pub listings: Vec<Listing>,
    pub report: ScanReport,
    pub translations: BTreeMap<String, Vec<Vec<String>>>,
    pub evidence: BTreeMap<String, String>,
    pub preview_sources: BTreeMap<String, String>,
    pub source_aliases: BTreeMap<String, Vec<String>>,
}
#[derive(Default)]
struct ParsedPage {
    listing: Option<Listing>,
    links: Vec<String>,
    issue: Option<&'static str>,
    evidence: String,
    // Property URL, original photo URL, exact public rendition URL.
    previews: Vec<(String, String, String)>,
}
#[derive(Default, Debug)]
struct Sitemap {
    indexes: Vec<String>,
    pages: Vec<String>,
}
fn sitemap(bytes: &[u8]) -> Result<Sitemap> {
    if bytes.len() > BODY_LIMIT {
        return Err(fail("Sitemap exceeds 8 MiB; scan is incomplete"));
    }
    let mut expanded = Vec::new();
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        flate2::read::MultiGzDecoder::new(bytes)
            .take(BODY_LIMIT as u64 + 1)
            .read_to_end(&mut expanded)
            .map_err(|_| fail("Invalid gzip sitemap"))?;
        if expanded.len() > BODY_LIMIT {
            return Err(fail("Expanded sitemap exceeds 8 MiB; scan is incomplete"));
        }
        expanded.as_slice()
    } else {
        bytes
    };
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut result = Sitemap::default();
    let mut stack: Vec<Vec<u8>> = Vec::new();
    let mut root = false;
    let mut loc = String::new();
    loop {
        match reader
            .read_event()
            .map_err(|_| fail("Malformed or truncated XML sitemap"))?
        {
            XmlEvent::DocType(_) => {
                return Err(fail("XML DTDs and external entities are forbidden"))
            }
            XmlEvent::Empty(e)
                if stack.is_empty()
                    && [b"urlset".as_slice(), b"sitemapindex".as_slice()]
                        .contains(&e.local_name().as_ref()) =>
            {
                if root {
                    return Err(fail("Multiple XML sitemap roots"));
                }
                root = true;
            }
            XmlEvent::Start(e) => {
                let name = e.local_name().as_ref().to_vec();
                if stack.is_empty() {
                    if root {
                        return Err(fail("Multiple XML sitemap roots"));
                    }
                    if name != b"sitemapindex" && name != b"urlset" {
                        return Err(fail("Not an XML sitemap"));
                    }
                    root = true;
                }
                if name == b"loc" {
                    loc.clear();
                }
                if name == b"link" {
                    alternate(&e, &reader, &mut result)?;
                }
                stack.push(name);
                if stack.len() > 128 {
                    return Err(fail(
                        "XML sitemap nesting limit reached; scan is incomplete",
                    ));
                }
            }
            XmlEvent::Empty(e) if e.local_name().as_ref() == b"link" => {
                alternate(&e, &reader, &mut result)?
            }
            XmlEvent::Text(e) if stack.last().is_some_and(|s| s == b"loc") => {
                let text = e.decode().map_err(|_| fail("Invalid sitemap encoding"))?;
                loc.push_str(
                    &quick_xml::escape::unescape(&text).map_err(|_| fail("Unknown XML entity"))?,
                );
            }
            XmlEvent::CData(e) if stack.last().is_some_and(|s| s == b"loc") => {
                loc.push_str(&e.decode().map_err(|_| fail("Invalid sitemap encoding"))?)
            }
            XmlEvent::GeneralRef(e) if stack.last().is_some_and(|s| s == b"loc") => {
                let entity = format!(
                    "&{};",
                    e.decode().map_err(|_| fail("Invalid XML reference"))?
                );
                loc.push_str(
                    &quick_xml::escape::unescape(&entity)
                        .map_err(|_| fail("Unknown XML entity"))?,
                );
            }
            XmlEvent::End(e) => {
                if e.local_name().as_ref() == b"loc" && !loc.trim().is_empty() {
                    if stack.iter().any(|s| s == b"sitemap") {
                        result.indexes.push(loc.trim().to_owned());
                    } else {
                        result.pages.push(loc.trim().to_owned());
                    }
                }
                stack.pop();
            }
            XmlEvent::Eof => break,
            _ => (),
        }
    }
    if !root || !stack.is_empty() {
        return Err(fail("Empty or truncated sitemap"));
    }
    Ok(result)
}
fn alternate(
    e: &quick_xml::events::BytesStart<'_>,
    reader: &Reader<&[u8]>,
    result: &mut Sitemap,
) -> Result<()> {
    let mut href = None;
    let mut rel = None;
    for attr in e.attributes() {
        let attr = attr.map_err(|_| fail("Invalid sitemap link attribute"))?;
        let value = attr
            .decode_and_unescape_value(reader.decoder())
            .map_err(|_| fail("Invalid sitemap link"))?
            .into_owned();
        if attr.key.local_name().as_ref() == b"href" {
            href = Some(value.clone());
        }
        if attr.key.local_name().as_ref() == b"rel" {
            rel = Some(value);
        }
    }
    if rel.as_deref() == Some("alternate") {
        if let Some(href) = href {
            result.pages.push(href);
        }
    }
    Ok(())
}
fn error(scan: &mut Scan, url: &str, message: impl Into<String>) {
    scan.report.complete = false;
    scan.report.errors.push(ScanError {
        url: url.into(),
        message: message.into(),
    });
}
fn same_origin(base: &Url, value: &str) -> Result<Url> {
    if value.trim().to_ascii_lowercase().starts_with("www.") {
        return Err(fail("Bare www URL is not a local route"));
    }
    let mut url = base
        .join(value)
        .map_err(|_| fail("Invalid discovered URL"))?;
    url.set_fragment(None);
    crate::net::https_url(url.as_str())?;
    if url.origin() != base.origin() {
        return Err(fail("Discovered page is outside the approved HTTPS origin"));
    }
    Ok(url)
}
#[cfg(test)]
pub(crate) fn scan(fetch: &mut dyn Fetch, source: &Url, preferred: &str) -> Result<Scan> {
    scan_with_progress(
        fetch,
        source,
        preferred,
        &mut ScanProgress::default(),
        &mut |_| {},
    )
}

pub(crate) fn scan_with_progress(
    fetch: &mut dyn Fetch,
    source: &Url,
    preferred: &str,
    progress: &mut ScanProgress,
    callback: &mut dyn FnMut(ScanProgress),
) -> Result<Scan> {
    let mut scan = Scan {
        demo: is_demo_url(source.as_str()),
        report: ScanReport {
            complete: true,
            pages_discovered: 1,
            ..ScanReport::default()
        },
        ..Scan::default()
    };
    let mut indexes = VecDeque::new();
    let robots_url = source.join("/robots.txt").expect("HTTPS origin");
    progress.source(
        &scan.report,
        ScanPhase::Robots,
        Some(robots_url.as_str()),
        "Reading robots rules",
        callback,
    );
    match fetch.robots(source) {
        Ok(robots) => {
            progress.source(
                &scan.report,
                ScanPhase::Robots,
                Some(robots_url.as_str()),
                "Robots rules received; discovering sitemaps",
                callback,
            );
            for line in robots.lines() {
                if let Some((key, value)) = line.split_once(':') {
                    if key.trim().eq_ignore_ascii_case("sitemap") {
                        indexes.push_back((value.trim().to_owned(), true));
                    }
                }
            }
        }
        Err(e) => {
            error(&mut scan, source.as_str(), e.to_string());
            progress.complete = Some(false);
            progress.source(
                &scan.report,
                ScanPhase::Robots,
                Some(robots_url.as_str()),
                "Robots rules could not be read",
                callback,
            );
            return Ok(scan);
        }
    }
    for path in ["/sitemap.xml", "/sitemap_index.xml"] {
        indexes.push_back((source.join(path).unwrap().to_string(), false));
    }
    progress.source(
        &scan.report,
        ScanPhase::Robots,
        Some(robots_url.as_str()),
        "Sitemap discovery finished",
        callback,
    );
    let mut sitemap_seen = HashSet::new();
    let mut pages = VecDeque::from([source.clone()]);
    let mut discovered = HashSet::from([source.to_string()]);
    let mut found_sitemap = false;
    while let Some((value, required)) = indexes.pop_front() {
        let url = match same_origin(source, &value) {
            Ok(u) => u,
            Err(e) => {
                error(&mut scan, &value, e.to_string());
                progress.source(
                    &scan.report,
                    ScanPhase::Sitemap,
                    Some(&value),
                    "Discovered sitemap URL was refused",
                    callback,
                );
                continue;
            }
        };
        if !sitemap_seen.insert(url.to_string()) {
            continue;
        }
        if sitemap_seen.len() > MAX_SITEMAPS {
            error(&mut scan, &value, "Sitemap recursion limit reached");
            progress.source(
                &scan.report,
                ScanPhase::Sitemap,
                Some(&value),
                "Sitemap discovery limit reached",
                callback,
            );
            break;
        }
        progress.source(
            &scan.report,
            ScanPhase::Sitemap,
            Some(url.as_str()),
            "Reading sitemap",
            callback,
        );
        match fetch.get(&url, BODY_LIMIT) {
            Ok(reply) => {
                progress.sitemaps_read += 1;
                progress.source(
                    &scan.report,
                    ScanPhase::Sitemap,
                    Some(url.as_str()),
                    "Sitemap body received; discovering pages",
                    callback,
                );
                let map = match sitemap(&reply.body) {
                    Ok(map) => map,
                    Err(e) => {
                        error(&mut scan, &value, e.to_string());
                        progress.source(
                            &scan.report,
                            ScanPhase::Sitemap,
                            Some(url.as_str()),
                            "Sitemap could not be parsed",
                            callback,
                        );
                        continue;
                    }
                };
                found_sitemap = true;
                indexes.extend(map.indexes.into_iter().map(|u| (u, true)));
                for page in map.pages {
                    match same_origin(source, &page) {
                        Ok(url) => {
                            if discovered.insert(url.to_string()) {
                                pages.push_back(url);
                            }
                        }
                        Err(e) => {
                            error(&mut scan, &page, e.to_string());
                            progress.source(
                                &scan.report,
                                ScanPhase::Sitemap,
                                Some(&page),
                                "Discovered page URL was refused",
                                callback,
                            );
                        }
                    }
                    scan.report.pages_discovered = discovered.len();
                }
            }
            Err(e) => {
                if required || !(e.to_string().contains("404") || e.to_string().contains("410")) {
                    error(&mut scan, &value, e.to_string());
                }
                progress.source(
                    &scan.report,
                    ScanPhase::Sitemap,
                    Some(url.as_str()),
                    "Sitemap could not be read; continuing discovery",
                    callback,
                );
                continue;
            }
        }
        progress.source(
            &scan.report,
            ScanPhase::Sitemap,
            Some(url.as_str()),
            "Sitemap attempt finished",
            callback,
        );
    }
    if !found_sitemap {
        error(
            &mut scan,
            source.as_str(),
            "No readable sitemap found; linked static pages are a partial discovery only",
        );
        progress.source(
            &scan.report,
            ScanPhase::Sitemap,
            Some(source.as_str()),
            "No readable sitemap found; discovery is partial",
            callback,
        );
    }
    let mut candidates = Vec::new();
    let mut previews = Vec::new();
    while let Some(url) = pages.pop_front() {
        if scan.report.pages_scanned >= MAX_PAGES {
            error(
                &mut scan,
                url.as_str(),
                "Page limit reached; remaining discovered pages were not scanned",
            );
            progress.source(
                &scan.report,
                ScanPhase::Page,
                Some(url.as_str()),
                "Page scan limit reached",
                callback,
            );
            break;
        }
        progress.source(
            &scan.report,
            ScanPhase::Page,
            Some(url.as_str()),
            "Reading page",
            callback,
        );
        match fetch.get(&url, BODY_LIMIT) {
            Ok(reply) => {
                scan.report.pages_scanned += 1;
                progress.source(
                    &scan.report,
                    ScanPhase::Page,
                    Some(url.as_str()),
                    "Page body received; parsing listing and links",
                    callback,
                );
                match page(&reply.body, &reply.url, preferred) {
                    Ok(page) => {
                        previews.extend(page.previews);
                        if let Some(issue) = page.issue {
                            error(&mut scan, url.as_str(), issue);
                        }
                        if let Some(listing) = page.listing {
                            let evidence = scan.evidence.entry(listing.id.clone()).or_default();
                            if evidence.len() < MAX_EVIDENCE && !evidence.contains(&page.evidence) {
                                evidence.push_str(&page.evidence);
                                *evidence = bounded(evidence, MAX_EVIDENCE);
                            }
                            let aliases =
                                scan.source_aliases.entry(listing.id.clone()).or_default();
                            for previous in [&url, &reply.url] {
                                let id = source_id(previous, None);
                                if id != listing.id && !aliases.contains(&id) {
                                    aliases.push(id);
                                }
                            }
                            scan.report.listing_pages += 1;
                            candidates.push(listing);
                        }
                        discover(
                            &reply.url,
                            page.links,
                            &mut discovered,
                            &mut pages,
                            &mut scan,
                        );
                    }
                    Err(e) => {
                        error(&mut scan, url.as_str(), e.to_string());
                        progress.source(
                            &scan.report,
                            ScanPhase::Page,
                            Some(url.as_str()),
                            "Page could not be parsed; continuing scan",
                            callback,
                        );
                    }
                }
            }
            Err(e) => {
                scan.report.pages_scanned += 1;
                error(&mut scan, url.as_str(), e.to_string());
                progress.source(
                    &scan.report,
                    ScanPhase::Page,
                    Some(url.as_str()),
                    "Page could not be read; continuing scan",
                    callback,
                );
            }
        }
        scan.report.pages_discovered = discovered.len();
        progress.source(
            &scan.report,
            ScanPhase::Page,
            Some(url.as_str()),
            "Page attempt and link discovery finished",
            callback,
        );
    }
    scan.report.pages_discovered = discovered.len();
    if scan.report.listing_pages == 0 {
        error(&mut scan, source.as_str(), "No static listing detail pages could be resolved; JavaScript-only sites need manual input");
    }
    progress.source(
        &scan.report,
        ScanPhase::Page,
        None,
        "Merging listing language variants",
        callback,
    );
    merge(candidates, preferred, &mut scan);
    match_cover_previews(&mut scan, &previews);
    progress.unique_listings = scan.listings.len();
    progress.complete = Some(scan.report.complete);
    progress.source(
        &scan.report,
        ScanPhase::Page,
        None,
        "Listing language variants merged",
        callback,
    );
    Ok(scan)
}
pub(crate) fn is_demo_url(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("demo.screenestate.com")
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
            && !value.split_once("://").is_some_and(|(_, rest)| {
                rest.split(['/', '?', '#'])
                    .next()
                    .unwrap_or("")
                    .contains('@')
            })
    })
}
fn match_cover_previews(scan: &mut Scan, previews: &[(String, String, String)]) {
    for listing in &scan.listings {
        let Some(cover) = listing.images.first() else {
            continue;
        };
        for (property, original, rendition) in previews {
            let belongs = listing.source_url.as_ref() == Some(property)
                || scan.source_aliases.get(&listing.id).is_some_and(|aliases| {
                    Url::parse(property)
                        .ok()
                        .is_some_and(|url| aliases.contains(&source_id(&url, None)))
                });
            if belongs && same_photo(cover, original) && rendition != cover {
                scan.preview_sources
                    .entry(cover.clone())
                    .or_insert_with(|| rendition.clone());
            }
        }
    }
}
fn discover(
    source: &Url,
    links: Vec<String>,
    seen: &mut HashSet<String>,
    pages: &mut VecDeque<Url>,
    scan: &mut Scan,
) {
    for link in links {
        if let Ok(url) = same_origin(source, &link) {
            if seen.insert(url.to_string()) {
                if seen.len() <= MAX_PAGES * 4 {
                    pages.push_back(url);
                } else {
                    error(
                        scan,
                        url.as_str(),
                        "Discovered URL limit reached; scan is incomplete",
                    );
                }
            }
        }
    }
}
fn select(value: &str) -> Selector {
    Selector::parse(value).expect("constant selector")
}
fn unrelated_heading(value: &str) -> bool {
    let value = value.trim().to_lowercase();
    [
        "related",
        "similar properties",
        "other properties",
        "you may also",
        "aanbevolen",
        "vergelijkbare",
        "andere panden",
        "biens similaires",
        "autres biens",
        "ähnliche",
        "contact",
        "our office",
        "ons kantoor",
        "notre agence",
    ]
    .iter()
    .any(|word| value.starts_with(word))
}
fn property_element(element: ElementRef<'_>) -> bool {
    property_element_except(
        element,
        if sidebar_property_fields(element) {
            "aside"
        } else {
            ""
        },
    )
}
fn property_element_except(element: ElementRef<'_>, allowed_container: &str) -> bool {
    !element
        .ancestors()
        .filter_map(ElementRef::wrap)
        .chain(std::iter::once(element))
        .any(|parent| {
            let e = parent.value();
            if [
                "script", "style", "noscript", "template", "nav", "footer", "form", "aside",
                "button", "select", "textarea",
            ]
            .contains(&e.name())
                && e.name() != allowed_container
                || e.attr("hidden").is_some()
                || e.attr("aria-hidden") == Some("true")
                || e.attr("role")
                    .is_some_and(|r| ["navigation", "form", "banner", "contentinfo"].contains(&r))
                || e.attr("itemtype").is_some_and(|t| {
                    ["RealEstateAgent", "Organization", "ItemList"]
                        .iter()
                        .any(|kind| t.ends_with(kind))
                })
            {
                return true;
            }
            if e.classes().any(|class| {
                class.split(['-', '_']).any(|word| {
                    [
                        "related",
                        "similar",
                        "recommended",
                        "recommendations",
                        "mortgage",
                        "calculator",
                    ]
                    .contains(&word)
                        || (["agent", "broker", "contact"].contains(&word)
                            && !(allowed_container == "aside"
                                && std::iter::once(element)
                                    .chain(element.ancestors().filter_map(ElementRef::wrap))
                                    .take_while(|ancestor| ancestor.id() != parent.id())
                                    .any(|ancestor| {
                                        ["dl", "table"].contains(&ancestor.value().name())
                                    })))
                })
            }) || e.attr("aria-label").is_some_and(|label| {
                let label = label.to_lowercase();
                label.contains("mortgage") || label.contains("calculator")
            }) {
                return true;
            }
            if e.name() == "header"
                && !parent
                    .ancestors()
                    .filter_map(ElementRef::wrap)
                    .any(|p| ["main", "article"].contains(&p.value().name()))
            {
                return true;
            }
            if e.attr("itemprop")
                .is_some_and(|p| ["isRelatedTo", "relatedLink", "suggestedAnswer"].contains(&p))
            {
                return true;
            }
            if e.attr("aria-label").is_some_and(unrelated_heading) {
                return true;
            }
            if e.name() == "table" {
                let labels: Vec<_> = parent
                    .select(&select("tr"))
                    .take(64)
                    .filter_map(|row| {
                        row.children()
                            .filter_map(ElementRef::wrap)
                            .find(|e| ["th", "td"].contains(&e.value().name()))
                            .map(text)
                    })
                    .map(|s| s.trim().trim_end_matches(['.', ':']).to_lowercase())
                    .collect();
                if labels.iter().any(|label| {
                    ["email", "e-mail", "courriel", "e mail"].contains(&label.as_str())
                }) || labels
                    .iter()
                    .filter(|label| {
                        ["naam", "name", "nom", "tel", "phone", "gsm", "mobile"]
                            .contains(&label.as_str())
                    })
                    .count()
                    >= 2
                {
                    return true;
                }
            }
            if ["section", "div", "article", "aside"].contains(&e.name()) {
                return parent
                    .children()
                    .filter_map(ElementRef::wrap)
                    .filter(|child| ["h2", "h3", "h4", "h5", "h6"].contains(&child.value().name()))
                    .any(|heading| unrelated_heading(&text(heading)));
            }
            false
        })
}
fn sidebar_property_fields(element: ElementRef<'_>) -> bool {
    if !element
        .ancestors()
        .filter_map(ElementRef::wrap)
        .any(|e| e.value().name() == "aside")
    {
        return false;
    }
    let visible_text = |element: ElementRef<'_>| {
        element
            .descendants()
            .filter_map(|node| {
                let value = node.value().as_text()?;
                let parent = node.parent().and_then(ElementRef::wrap)?;
                property_element_except(parent, "aside").then_some(value.as_ref())
            })
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let pair = |row: ElementRef<'_>| -> Option<(String, String)> {
        if !property_element_except(row, "aside") {
            return None;
        }
        let cells = if row.value().name() == "dt" {
            let dd = row.next_siblings().filter_map(ElementRef::wrap).next()?;
            if dd.value().name() != "dd" {
                return None;
            }
            vec![row, dd]
        } else {
            if row
                .select(&select("a[href], dl, table, section, article"))
                .next()
                .is_some()
            {
                return None;
            }
            row.children()
                .filter_map(ElementRef::wrap)
                .collect::<Vec<_>>()
        };
        if cells.len() == 2
            && cells
                .iter()
                .all(|cell| property_element_except(*cell, "aside"))
            && (row.value().name() == "dt"
                || (cells.iter().all(|cell| {
                    if row.value().name() == "tr" {
                        ["th", "td"].contains(&cell.value().name())
                    } else {
                        ["span", "strong", "b", "em", "small", "label", "div", "p"]
                            .contains(&cell.value().name())
                    }
                }) && !row.children().any(|child| {
                    child
                        .value()
                        .as_text()
                        .is_some_and(|text| !text.trim().is_empty() && text.trim() != ":")
                })))
        {
            Some((field_name(&visible_text(cells[0])), visible_text(cells[1])))
        } else if ["p", "li", "div"].contains(&row.value().name()) {
            let content = row
                .children()
                .filter_map(|child| {
                    if let Some(text) = child.value().as_text() {
                        return Some(text.to_string());
                    }
                    let child = ElementRef::wrap(child)?;
                    (["span", "b", "strong", "em", "i", "small", "label"]
                        .contains(&child.value().name())
                        && property_element_except(child, "aside"))
                    .then(|| visible_text(child))
                })
                .collect::<Vec<_>>()
                .join(" ");
            content
                .split_once(':')
                .map(|(name, value)| (field_name(name), value.trim().to_owned()))
        } else {
            None
        }
    };
    let ancestors: Vec<_> = std::iter::once(element)
        .chain(element.ancestors().filter_map(ElementRef::wrap))
        .collect();
    let group = ancestors
        .iter()
        .copied()
        .find(|e| ["dl", "table"].contains(&e.value().name()))
        .or_else(|| {
            ancestors.iter().copied().find(|e| {
                if !["div", "section", "ul", "aside"].contains(&e.value().name()) {
                    return false;
                }
                let rows: Vec<_> = e
                    .children()
                    .filter_map(ElementRef::wrap)
                    .take(129)
                    .collect();
                !rows.is_empty()
                    && rows.len() <= 128
                    && !e.children().any(|child| {
                        child
                            .value()
                            .as_text()
                            .is_some_and(|text| !text.trim().is_empty())
                    })
                    && rows.iter().all(|row| {
                        ["div", "p", "li"].contains(&row.value().name()) && pair(*row).is_some()
                    })
            })
        });
    let Some(group) = group else { return false };
    let mut explicit_reference = false;
    let mut reference = false;
    let mut property_type = false;
    // Only a bounded, explicitly identified property field group can cross a
    // sidebar boundary. The surrounding agent card remains out of scope.
    let rows: Vec<_> = if ["dl", "table"].contains(&group.value().name()) {
        group.select(&select("dt, tr")).take(128).collect()
    } else {
        group
            .children()
            .filter_map(ElementRef::wrap)
            .take(128)
            .collect()
    };
    for row in rows {
        let Some((name, value)) = pair(row) else {
            continue;
        };
        if [
            "email",
            "e-mail",
            "e mail",
            "phone",
            "telephone",
            "agent",
            "broker",
            "courriel",
        ]
        .contains(&name.as_str())
        {
            return false;
        }
        if value.is_empty() || value.len() > 120 || value.split_whitespace().count() > 6 {
            continue;
        }
        match name.as_str() {
            "property reference" | "listing reference" | "property id" | "listing id" => {
                explicit_reference = true
            }
            "reference" | "referentie" | "référence" | "referenz" | "ref" => reference = true,
            "listing type" | "property type" | "type of property" | "vastgoedtype"
            | "woningtype" | "type de bien" | "immobilientyp" => property_type = true,
            _ => (),
        }
    }
    explicit_reference || (reference && property_type)
}
fn semantic_class(element: ElementRef<'_>, names: &[&str]) -> bool {
    element.value().classes().any(|class| {
        class
            .rsplit(['-', '_'])
            .next()
            .is_some_and(|word| names.contains(&word))
    })
}
fn gallery_container(element: ElementRef<'_>) -> bool {
    element.value().classes().any(|class| {
        class
            .split(['-', '_'])
            .any(|word| ["gallery", "carousel", "slider", "photos", "photographs"].contains(&word))
    }) || element.value().attr("aria-label").is_some_and(|label| {
        label
            .to_lowercase()
            .split_whitespace()
            .any(|word| ["gallery", "photos", "photographs"].contains(&word))
    })
}
fn property_text(element: ElementRef<'_>) -> String {
    element
        .descendants()
        .filter_map(|node| {
            let text = node.value().as_text()?;
            let parent = node.parent().and_then(ElementRef::wrap)?;
            property_element(parent).then_some(text.as_ref())
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn inline_label_text(element: ElementRef<'_>) -> String {
    element
        .children()
        .filter_map(|child| {
            if let Some(text) = child.value().as_text() {
                return Some(text.to_string());
            }
            let child = ElementRef::wrap(child)?;
            (["span", "b", "strong", "em", "i", "small", "label"].contains(&child.value().name())
                && property_element(child))
            .then(|| property_text(child))
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn media_url(url: &Url, href: &str) -> Option<String> {
    let url = crate::net::resolve_url(url, href).ok()?;
    let path = url.path().to_ascii_lowercase();
    if [
        ".mp4", ".webm", ".mov", ".m4v", ".m3u8", ".avi", ".pdf", ".html",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
    {
        return None;
    }
    Some(url.to_string())
}
fn image_href(href: &str) -> bool {
    let path = href
        .split(['?', '#'])
        .next()
        .unwrap_or(href)
        .to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".avif", ".gif"]
        .iter()
        .any(|ext| path.ends_with(ext))
}
fn photo_identifier(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    let mut identifiers = url.path_segments()?.filter(|segment| {
        if !image_href(segment) {
            return false;
        }
        let stem = segment
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or_default();
        let hex: String = stem.chars().filter(|c| *c != '-').collect();
        (32..=128).contains(&hex.len()) && hex.bytes().all(|c| c.is_ascii_hexdigit())
    });
    let identifier = identifiers.next()?.to_owned();
    identifiers.next().is_none().then_some(identifier)
}
fn same_photo(original: &str, candidate: &str) -> bool {
    original == candidate
        || photo_identifier(original)
            .is_some_and(|id| photo_identifier(candidate).as_ref() == Some(&id))
}
fn lazy_source(element: ElementRef<'_>) -> Option<&str> {
    ["data-src", "data-lazy-src", "data-original", "data-lazy"]
        .iter()
        .find_map(|attr| element.value().attr(attr))
}
fn responsive(element: ElementRef<'_>) -> Vec<String> {
    let mut result = Vec::new();
    let elements: Vec<_> = if element.value().name() == "picture" {
        element.select(&select("source, img")).collect()
    } else {
        vec![element]
    };
    for element in elements {
        if let Some(srcset) = element
            .value()
            .attr("data-srcset")
            .or_else(|| element.value().attr("data-lazy-srcset"))
            .or_else(|| element.value().attr("srcset"))
        {
            let mut candidates: Vec<_> = srcset
                .split(',')
                .filter_map(|part| {
                    let mut parts = part.split_whitespace();
                    let url = parts.next()?;
                    let size = parts
                        .next()
                        .and_then(|part| part.trim_end_matches(['w', 'x']).parse::<f64>().ok())
                        .unwrap_or(1.0);
                    Some((url.to_owned(), size))
                })
                .collect();
            candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
            result.extend(candidates.into_iter().map(|(url, _)| url));
        }
    }
    result
}
fn preview_pairs(document: &Html, url: &Url) -> Vec<(String, String, String)> {
    let mut pairs = Vec::new();
    for image in document
        .select(&select("img"))
        .filter(|e| property_element(*e))
        .take(256)
    {
        if image
            .ancestors()
            .filter_map(ElementRef::wrap)
            .any(|e| e.value().attr("data-type") == Some("video"))
        {
            continue;
        }
        let anchor = image
            .ancestors()
            .filter_map(ElementRef::wrap)
            .find(|e| e.value().name() == "a");
        let href = anchor.and_then(|e| e.value().attr("href"));
        let property = match href.filter(|href| !image_href(href)) {
            Some(href) => match same_origin(url, href) {
                Ok(url) => url.to_string(),
                Err(_) => continue,
            },
            None => url.to_string(),
        };
        let picture = image
            .parent()
            .and_then(ElementRef::wrap)
            .filter(|e| e.value().name() == "picture");
        let responsive = responsive(picture.unwrap_or(image));
        let original = image
            .value()
            .attr("data-full")
            .or_else(|| image.value().attr("data-large"))
            .or_else(|| href.filter(|href| image_href(href)))
            .or_else(|| lazy_source(image))
            .or_else(|| responsive.last().map(String::as_str))
            .or_else(|| image.value().attr("src"));
        let Some(original) = original.and_then(|v| media_url(url, v)) else {
            continue;
        };
        // The same element/picture explicitly binds the original to its rendition.
        // Never synthesize a CDN transform, strip signatures or guess filenames.
        let renditions: Vec<_> = responsive
            .iter()
            .map(String::as_str)
            .chain(lazy_source(image))
            .chain(
                image
                    .value()
                    .attr("src")
                    .filter(|_| lazy_source(image).is_none()),
            )
            .filter_map(|v| media_url(url, v))
            .collect();
        let mut originals = vec![original];
        if lazy_source(image).is_none()
            && image.value().attr("data-full").is_none()
            && image.value().attr("data-large").is_none()
        {
            if let Some(src) = image.value().attr("src").and_then(|v| media_url(url, v)) {
                if !originals.contains(&src) {
                    originals.push(src);
                }
            }
        }
        for original in originals {
            for rendition in &renditions {
                if rendition != &original
                    && !pairs
                        .iter()
                        .any(|(p, o, _)| p == &property && o == &original)
                {
                    pairs.push((property.clone(), original.clone(), rendition.clone()));
                }
            }
            // A standalone overview image may expose only the rendition. Keep
            // the exact URL for a later strong photo-ID + property-link match.
            if href.is_some_and(|href| !image_href(href))
                && photo_identifier(&original).is_some()
                && !pairs
                    .iter()
                    .any(|(p, o, _)| p == &property && o == &original)
            {
                pairs.push((property.clone(), original.clone(), original));
            }
        }
    }
    pairs
}
fn graph_previews(
    node: &Value,
    url: &Url,
    property: &str,
    pairs: &mut Vec<(String, String, String)>,
) {
    let mut all = Vec::new();
    nodes(node, &mut all);
    for node in all.iter().take(256) {
        if !types(node).iter().any(|t| t == "imageobject") {
            continue;
        }
        let original = node["contentUrl"]
            .as_str()
            .or_else(|| node["url"].as_str())
            .and_then(|v| media_url(url, v));
        let rendition = node["thumbnailUrl"]
            .as_str()
            .or_else(|| node["thumbnail"]["contentUrl"].as_str())
            .or_else(|| node["thumbnail"]["url"].as_str())
            .and_then(|v| media_url(url, v));
        if let (Some(original), Some(rendition)) = (original, rendition) {
            if original != rendition {
                pairs.push((property.into(), original, rendition));
            }
        }
    }
}
fn evidence_block(blocks: &mut Vec<String>, block: String) {
    let remaining = MAX_EVIDENCE.saturating_sub(blocks.iter().map(|b| b.len() + 1).sum());
    if remaining > 0 && !blocks.contains(&block) {
        blocks.push(bounded(&block, remaining));
    }
}
fn text(element: ElementRef<'_>) -> String {
    element
        .text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn plain(value: &str) -> String {
    let html = Html::parse_fragment(value);
    property_text(html.root_element())
}
fn bounded(value: &str, limit: usize) -> String {
    let mut end = value.len().min(limit);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}
fn source_id(url: &Url, reference: Option<&str>) -> String {
    format!(
        "web-{}",
        &hash(
            format!(
                "{}:{}",
                url.origin().ascii_serialization(),
                reference.unwrap_or(url.as_str())
            )
            .as_bytes()
        )[..32]
    )
}
fn value(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Object(o) => o
            .get("value")
            .or_else(|| o.get("@value"))
            .and_then(self::value),
        _ => None,
    }
}
fn types(node: &Value) -> Vec<String> {
    match &node["@type"] {
        Value::String(s) => vec![s.rsplit(['/', '#']).next().unwrap_or(s).to_lowercase()],
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.rsplit(['/', '#']).next().unwrap_or(s).to_lowercase())
            .collect(),
        _ => vec![],
    }
}
fn nodes<'a>(v: &'a Value, out: &mut Vec<&'a Value>) -> bool {
    let mut pending = vec![(v, 0)];
    while let Some((v, depth)) = pending.pop() {
        if out.len() >= MAX_GRAPH_NODES || depth > MAX_GRAPH_DEPTH {
            return false;
        }
        match v {
            Value::Object(o) => {
                out.push(v);
                pending.extend(o.values().rev().map(|v| (v, depth + 1)));
            }
            Value::Array(a) => pending.extend(a.iter().rev().map(|v| (v, depth + 1))),
            _ => (),
        }
    }
    true
}
// Only definitions present in this document are used. @context is never fetched.
struct Graph<'a> {
    base: &'a Url,
    ids: BTreeMap<String, &'a Value>,
    conflicts: HashSet<String>,
}
impl<'a> Graph<'a> {
    fn new(base: &'a Url, all: &[&'a Value]) -> Self {
        let mut graph = Self {
            base,
            ids: BTreeMap::new(),
            conflicts: HashSet::new(),
        };
        for node in all {
            let Some(id) = node["@id"].as_str().and_then(|id| graph.id(id)) else {
                continue;
            };
            if node.as_object().is_none_or(|o| o.len() <= 1) {
                continue;
            }
            if let Some(old) = graph.ids.insert(id.clone(), node) {
                if old != *node {
                    graph.conflicts.insert(id);
                }
            }
        }
        graph
    }
    fn id(&self, id: &str) -> Option<String> {
        if id.starts_with("_:") {
            Some(id.into())
        } else {
            self.base.join(id).ok().map(|u| u.to_string())
        }
    }
    fn resolve(&self, node: &Value, warnings: &mut Vec<String>) -> Value {
        let mut budget = MAX_GRAPH_NODES;
        self.expand(node, &mut HashSet::new(), 0, &mut budget, warnings)
    }
    fn expand(
        &self,
        node: &Value,
        path: &mut HashSet<String>,
        depth: usize,
        budget: &mut usize,
        warnings: &mut Vec<String>,
    ) -> Value {
        if depth > MAX_GRAPH_DEPTH || *budget == 0 {
            warnings.push("JSON-LD graph resolution limit reached; source needs review".into());
            return Value::Null;
        }
        *budget -= 1;
        if let Some(a) = node.as_array() {
            return Value::Array(
                a.iter()
                    .take(MAX_GRAPH_NODES)
                    .map(|v| self.expand(v, path, depth + 1, budget, warnings))
                    .collect(),
            );
        }
        let Some(object) = node.as_object() else {
            return node.clone();
        };
        let id = object
            .get("@id")
            .and_then(Value::as_str)
            .and_then(|id| self.id(id));
        let mut definition = node;
        if let Some(id) = &id {
            if self.conflicts.contains(id) {
                warnings.push("Conflicting JSON-LD @id definitions; source needs review".into());
                return Value::Null;
            }
            if !path.insert(id.clone()) {
                warnings.push("Cyclic JSON-LD reference omitted; source needs review".into());
                return Value::Null;
            }
            if let Some(found) = self.ids.get(id) {
                definition = found;
            } else if object.len() == 1 {
                warnings.push(
                    "Unresolved same-document JSON-LD reference; no external lookup attempted"
                        .into(),
                );
                path.remove(id);
                return Value::Null;
            }
        }
        let mut result = serde_json::Map::new();
        for (key, v) in definition.as_object().expect("graph definition").iter() {
            if [
                "mainEntity",
                "itemOffered",
                "about",
                "offers",
                "address",
                "addressCountry",
                "priceSpecification",
                "additionalProperty",
                "image",
                "thumbnail",
                "identifier",
                "floorSize",
                "livingArea",
                "plotArea",
                "landSize",
                "numberOfBedrooms",
                "numberOfBathroomsTotal",
                "numberOfBathrooms",
                "numberOfRooms",
                "yearBuilt",
                "value",
            ]
            .contains(&key.as_str())
            {
                result.insert(
                    key.clone(),
                    self.expand(v, path, depth + 1, budget, warnings),
                );
            } else if key != "@context" && (!v.is_object() && !v.is_array() || key == "@type") {
                result.insert(key.clone(), v.clone());
            }
        }
        if let Some(id) = id {
            path.remove(&id);
        }
        Value::Object(result)
    }
}
// Related properties, agency offices and list cards are not detail candidates.
fn candidate_nodes<'a>(node: &'a Value, out: &mut Vec<&'a Value>, depth: usize) {
    if depth > MAX_GRAPH_DEPTH || out.len() >= MAX_GRAPH_NODES {
        return;
    }
    match node {
        Value::Array(a) => {
            for v in a.iter().take(MAX_GRAPH_NODES) {
                candidate_nodes(v, out, depth + 1);
            }
        }
        Value::Object(o) => {
            out.push(node);
            for key in ["@graph", "mainEntity", "itemOffered", "about", "offers"] {
                if let Some(v) = o.get(key) {
                    candidate_nodes(v, out, depth + 1);
                }
            }
        }
        _ => (),
    }
}
fn property_type(node: &Value) -> bool {
    types(node).iter().any(|t| {
        [
            "house",
            "apartment",
            "singlefamilyresidence",
            "residence",
            "accommodation",
            "landform",
            "place",
            "commercialproperty",
            "office",
            "store",
            "warehouse",
            "industrialproperty",
            "land",
            "plot",
        ]
        .contains(&t.as_str())
    })
}
fn fact(listing: &mut Listing, key: &str, v: impl Into<String>) {
    let v = v.into();
    if v.trim().is_empty() {
        return;
    }
    match listing.facts.get_mut(key) {
        None => {
            listing.facts.insert(key.into(), Fact::One(v));
        }
        Some(Fact::One(old)) if old != &v => {
            let old = old.clone();
            listing.facts.insert(key.into(), Fact::Many(vec![old, v]));
            listing
                .warnings
                .push(format!("Conflicting source values: {key}"));
        }
        Some(Fact::Many(old)) if !old.contains(&v) => {
            old.push(v);
        }
        _ => (),
    }
}
pub(crate) fn amount(input: &str, lang: &str) -> Option<String> {
    let input = input.replace(['\u{00a0}', '\u{202f}'], " ");
    let first_digit = input.find(|c: char| c.is_ascii_digit())?;
    if input[..first_digit].trim_end().ends_with('-') {
        return None;
    }
    if input.as_bytes().windows(3).any(|w| {
        w[0].is_ascii_digit()
            && b"eE".contains(&w[1])
            && (w[2].is_ascii_digit() || b"+-".contains(&w[2]))
    }) {
        return None;
    }
    let token = input
        .trim()
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .split(|c: char| !c.is_ascii_digit() && !['.', ',', ' ', '\''].contains(&c))
        .next()?;
    let token = token.trim().replace([' ', '\''], "");
    if token.is_empty() {
        return None;
    }
    let comma = token.rfind(',');
    let dot = token.rfind('.');
    let decimal_separator = match (comma, dot) {
        (Some(c), Some(d)) => Some(if c > d { ',' } else { '.' }),
        (Some(c), None) => {
            if lang.starts_with("en") && token.len() - c - 1 == 3 {
                None
            } else {
                Some(',')
            }
        }
        (None, Some(d)) => {
            if !lang.starts_with("en") && token.len() - d - 1 == 3 {
                None
            } else {
                Some('.')
            }
        }
        _ => None,
    };
    let mut result = String::new();
    for c in token.chars() {
        if c.is_ascii_digit() {
            result.push(c);
        } else if Some(c) == decimal_separator {
            result.push('.');
        }
    }
    let (a, b) = result.split_once('.').unwrap_or((&result, ""));
    let a = a.trim_start_matches('0');
    let a = if a.is_empty() { "0" } else { a };
    let b = b.trim_end_matches('0');
    let normalized = if b.is_empty() {
        a.into()
    } else {
        format!("{a}.{b}")
    };
    crate::nostr::decimal(&normalized).then_some(normalized)
}
fn frequency(input: &str) -> Option<String> {
    let v = input.to_lowercase();
    for (period, words) in [
        (
            "month",
            &[
                "month",
                "months",
                "monthly",
                "maand",
                "maanden",
                "maandelijks",
                "mois",
                "monat",
                "monatlich",
                "/mnd",
                "/mo",
                "mon",
            ][..],
        ),
        (
            "year",
            &[
                "year",
                "yearly",
                "annually",
                "jaar",
                "/an",
                "jährlich",
                "jahr",
                "ann",
            ][..],
        ),
        ("week", &["week", "weekly", "semaine", "woche", "wee"][..]),
        ("day", &["day", "daily", "dag", "jour", "tag"][..]),
        (
            "hour",
            &["hour", "hourly", "uur", "heure", "stunde", "hur"][..],
        ),
    ] {
        if words.iter().any(|word| {
            v.match_indices(word).any(|(start, _)| {
                (start == 0
                    || !v[..start]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_alphabetic))
                    && !v[start + word.len()..]
                        .chars()
                        .next()
                        .is_some_and(char::is_alphabetic)
            })
        }) {
            return Some(period.into());
        }
    }
    None
}
fn price(listing: &mut Listing, input: &str, currency: Option<&str>, period: Option<&str>) {
    let lower = input.to_lowercase();
    let units = format!("{lower} {}", period.unwrap_or_default().to_lowercase());
    if ["/m2", "/m²", "per m2", "per m²", "/sqm", "per sqm"]
        .iter()
        .any(|s| units.contains(s))
        || period.is_some_and(area_unit)
    {
        fact(listing, "source_price_terms", input);
        listing.warnings.push("Unresolved asking price: an area rate is not the total; confirm the offered scope and total".into());
        return;
    }
    if ["vanaf", "à partir", "starting from", "from ", "ab "]
        .iter()
        .any(|s| lower.contains(s))
    {
        fact(listing, "source_price_terms", input);
        listing.warnings.push(
            "Unresolved asking price: confirm from-price limitations and offered scope".into(),
        );
        return;
    }
    if input.split_once('-').is_some_and(|(a, b)| {
        a.bytes().any(|c| c.is_ascii_digit()) && b.bytes().any(|c| c.is_ascii_digit())
    }) {
        fact(listing, "source_price_terms", input);
        listing
            .warnings
            .push("Unresolved asking price: a price range is not one asking total".into());
        return;
    }
    if ["op aanvraag", "sur demande", "on request", "auf anfrage"]
        .iter()
        .any(|s| lower.contains(s))
    {
        fact(listing, "price_mode", "on-request");
        return;
    }
    let Some(amount) = amount(input, &listing.language) else {
        listing.warnings.push("Unresolved asking price".into());
        return;
    };
    let currency = currency
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            if input.contains('€') || lower.contains("eur") {
                Some("EUR".into())
            } else {
                None
            }
        });
    let Some(currency) = currency else {
        listing
            .warnings
            .push("Price currency needs review; not inferred from country".into());
        return;
    };
    let mut p = Price {
        amount,
        currency,
        frequency: period.and_then(frequency).or_else(|| frequency(input)),
    };
    if listing.price.as_ref().is_some_and(|old| {
        old.amount != p.amount
            || old.currency != p.currency
            || old
                .frequency
                .as_ref()
                .zip(p.frequency.as_ref())
                .is_some_and(|(a, b)| a != b)
    }) {
        listing
            .warnings
            .push("Conflicting asking prices require review".into());
    } else {
        if p.frequency.is_none() {
            p.frequency = listing.price.as_ref().and_then(|old| old.frequency.clone());
        }
        listing.price = Some(p);
        fact(listing, "price_basis", "total");
    }
}
fn availability(listing: &mut Listing, input: &str) {
    fact(listing, "source_availability", input);
    let normalized = input
        .rsplit(['/', '#'])
        .next()
        .unwrap_or(input)
        .trim()
        .to_lowercase();
    let mapped = match normalized.as_str() {
        "available" | "beschikbaar" | "disponible" | "verfügbar" | "instock" => "available",
        "under-offer" | "under offer" | "onder bod" | "sous offre" => "under-offer",
        "reserved" | "gereserveerd" | "réservé" | "reserviert" => "reserved",
        "sold" | "verkocht" | "vendu" | "verkauft" => "sold",
        "let" | "rented" | "verhuurd" | "loué" | "vermietet" => "let",
        "withdrawn" | "ingetrokken" | "retiré" | "zurückgezogen" => "withdrawn",
        _ => {
            listing
                .warnings
                .push("Unresolved availability: confirm the explicit source status".into());
            return;
        }
    };
    fact(listing, "availability", mapped);
    let status = crate::nostr::availability_status(mapped).map(str::to_owned);
    if listing.status.is_some() && listing.status != status {
        listing
            .warnings
            .push("Conflicting source values: availability".into());
    } else {
        listing.status = status;
    }
}
fn field_name(name: &str) -> String {
    let name = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace("opp.", "oppervlakte")
        .replace('-', " ");
    let name = name.trim().trim_end_matches([':', '.', ' ']);
    name.split(" (").next().unwrap_or(name).trim().to_owned()
}
fn price_period(name: &str) -> Option<&'static str> {
    match name {
        "price" | "prijs" | "prix" | "preis" | "asking price" | "huurprijs" | "loyer" | "miete" => {
            Some("")
        }
        "monthly rental" | "monthly rent" | "rent per month" => Some("month"),
        "weekly rental" | "weekly rent" | "rent per week" => Some("week"),
        "yearly rental" | "annual rent" | "rent per year" => Some("year"),
        _ => None,
    }
}
fn standalone_price(input: &str) -> bool {
    let lower = input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let has_currency = input.contains(['€', '£', '$'])
        || lower
            .split_whitespace()
            .any(|word| ["eur", "gbp", "usd", "zar", "chf", "cad", "aud"].contains(&word));
    has_currency
        && input.chars().any(|c| c.is_ascii_digit())
        && lower
            .split(['€', '£', '$', '/', ' '])
            .filter(|word| !word.is_empty())
            .all(|word| {
                word.chars().all(|c| {
                    c.is_ascii_digit() || ['.', ',', '\'', '\u{00a0}', '\u{202f}'].contains(&c)
                }) || [
                    "eur", "gbp", "usd", "zar", "chf", "cad", "aud", "per", "month", "monthly",
                    "week", "weekly", "year", "yearly", "annually", "day", "daily",
                ]
                .contains(&word)
            })
}
fn label(listing: &mut Listing, name: &str, input: &str) {
    let units = format!("{} {input}", name.to_lowercase());
    let name = field_name(name);
    let name = name.as_str();
    let v = plain(input);
    if v.is_empty() {
        return;
    }
    let key = match name {
        "listing type" => {
            let lower = v.to_lowercase();
            for (suffix, transaction) in [
                (" for sale", "sale"),
                (" for rent", "rent"),
                (" to rent", "rent"),
            ] {
                if let Some(kind) = lower.strip_suffix(suffix) {
                    if property_kind(kind).is_some() {
                        label(listing, "property type", kind);
                        fact(listing, "transaction", transaction);
                        return;
                    }
                }
            }
            label(listing, "property type", &v);
            return;
        }
        "summary" | "samenvatting" | "résumé" | "zusammenfassung" => {
            listing.summary = Some(v);
            return;
        }
        "transaction" | "transactie" | "transaction type" | "transaktionsart" => {
            let transaction = match v.to_lowercase().as_str() {
                "sale" | "for sale" | "te koop" | "vente" | "à vendre" | "verkauf" => "sale",
                "rent" | "for rent" | "te huur" | "location" | "à louer" | "miete" => "rent",
                _ => {
                    listing
                        .warnings
                        .push("Unresolved transaction: confirm the explicit source value".into());
                    return;
                }
            };
            fact(listing, "transaction", transaction);
            return;
        }
        "reference" | "referentie" | "référence" | "referenz" | "ref" | "ref."
        | "property reference" | "listing reference" | "property id" | "listing id" => {
            if v.is_empty() || v.len() > 120 || v.split_whitespace().count() > 6 {
                return;
            }
            if listing.reference.as_ref().is_some_and(|old| old != &v) {
                listing
                    .warnings
                    .push("Conflicting public listing references require review".into());
            } else {
                listing.reference = Some(v.clone());
            }
            "reference"
        }
        "category" | "categorie" | "catégorie" | "kategorie" | "property category" => {
            let category = match v.to_lowercase().as_str() {
                "residential" | "residentieel" | "résidentiel" | "wohnen" => "residential",
                "commercial" | "commercieel" | "gewerbe" => "commercial",
                "industrial" | "industrieel" | "industriel" | "industrie" => "industrial",
                "land" | "grond" | "terrain" | "grundstück" => "land",
                _ => return,
            };
            fact(listing, "category", category);
            return;
        }
        "property type" | "type of property" | "vastgoedtype" | "woningtype" | "type de bien"
        | "immobilientyp" | "type" => {
            if let Some((category, subtype)) = property_kind(&v) {
                fact(listing, "category", category);
                fact(listing, "subtype", subtype);
                fact(listing, "source_property_type", v);
            }
            return;
        }
        "has_building"
        | "has building"
        | "existing building"
        | "bestaand gebouw"
        | "gebouw aanwezig"
        | "bâtiment existant"
        | "bestehendes gebäude" => {
            let answer = match v.to_lowercase().as_str() {
                "true" | "yes" | "ja" | "oui" => "true",
                "false" | "no" | "nee" | "non" | "nein" => "false",
                _ => {
                    listing
                        .warnings
                        .push(format!("Unresolved has_building: {v}"));
                    return;
                }
            };
            fact(listing, "has_building", answer);
            return;
        }
        "construction_stage"
        | "construction stage"
        | "construction status"
        | "bouwfase"
        | "bouwstatus"
        | "phase de construction"
        | "bauphase"
        | "baustatus" => {
            let stage = match v.to_lowercase().as_str() {
                "existing" | "bestaand" | "existant" | "bestand" => "existing",
                "new-build" | "new build" | "nieuwbouw" | "construction neuve" | "neubau" => {
                    "new-build"
                }
                "off-plan" | "off plan" | "op plan" | "sur plan" | "geplant" => "off-plan",
                "under-construction" | "under construction" | "in aanbouw" | "en construction"
                | "im bau" => "under-construction",
                _ => {
                    listing
                        .warnings
                        .push(format!("Unresolved construction_stage: {v}"));
                    return;
                }
            };
            fact(listing, "construction_stage", stage);
            return;
        }
        "bedrooms" | "bedroom" | "number of bedrooms" | "slaapkamers" | "slaapkamer"
        | "aantal slaapkamers" | "chambres" | "chambre" | "nombre de chambres" | "schlafzimmer" => {
            "bedrooms"
        }
        "bathrooms" | "bathroom" | "badkamers" | "badkamer" | "salles de bains"
        | "salle de bains" | "salle de bain" | "badezimmer" => "bathrooms",
        "rooms" | "number of rooms" | "kamers" | "aantal kamers" | "pièces"
        | "nombre de pièces" | "zimmer" | "anzahl zimmer" => "rooms",
        "living area"
        | "woonoppervlakte"
        | "bewoonbare oppervlakte"
        | "woonopp"
        | "surface de vie"
        | "superficie habitable"
        | "surface habitable"
        | "wohnfläche" => "living_area",
        "plot area"
        | "land area"
        | "perceeloppervlakte"
        | "grondoppervlakte"
        | "totale oppervlakte grond"
        | "surface du terrain"
        | "superficie du terrain"
        | "terrain"
        | "grundstücksfläche" => "plot_area",
        "usable area" | "gebruiksoppervlakte" | "surface utile" | "nutzfläche" => "usable_area",
        "gross area" | "bruto oppervlakte" | "surface brute" | "bruttofläche" => "gross_area",
        "year built" | "bouwjaar" | "année de construction" | "baujahr" => "construction_year",
        "epc"
        | "epb"
        | "peb"
        | "energy score"
        | "epc score"
        | "epc-score"
        | "epc waarde"
        | "energiescore"
        | "consommation énergétique"
        | "energiekennwert" => "energy_score",
        "energy label" | "energielabel" | "epc label" | "classe énergétique" | "energieklasse" => {
            "energy_label"
        }
        "charges" | "kosten" | "servicekosten" | "charges communes" | "nebenkosten" => {
            fact(listing, "charges_description", &v);
            if let Some(p) = frequency(&v) {
                fact(listing, "charges_frequency", p);
            }
            return;
        }
        _ if price_period(name).is_some() => {
            let period = format!("{} {units}", price_period(name).unwrap_or_default());
            price(listing, &v, None, Some(&period));
            return;
        }
        "country" | "land" | "pays" => "country",
        "jurisdiction" | "jurisdictie" => "jurisdiction",
        "address" | "adres" | "adresse" | "location" | "ligging" | "localisation" | "standort" => {
            if listing.location.is_empty() {
                listing.location = v;
            }
            return;
        }
        "availability" | "status" | "beschikbaarheid" | "disponibilité" | "verfügbarkeit" => {
            availability(listing, &v);
            return;
        }
        _ => return,
    };
    if ["rooms", "bedrooms", "bathrooms"].contains(&key) && area_unit(&units) {
        listing
            .warnings
            .push(format!("Room area is not a room count: {name}: {v}"));
        return;
    }
    if ["living_area", "plot_area", "usable_area", "gross_area"].contains(&key)
        && (["ft²", "ft2", "sq ft", "sqft", "sq. ft", "acre", "hectare"]
            .iter()
            .any(|unit| units.contains(unit))
            || units
                .split(|c: char| !c.is_alphabetic())
                .any(|unit| unit == "ha"))
    {
        fact(listing, &format!("source_{key}"), &units);
        listing.warnings.push(format!(
            "Unresolved {key}: source area unit is not square metres"
        ));
        return;
    }
    if ["rooms", "bedrooms", "bathrooms"].contains(&key) {
        let numbers = v
            .split(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
            .filter(|s| s.bytes().any(|c| c.is_ascii_digit()))
            .count();
        if numbers != 1 {
            listing.warnings.push(format!("Unresolved {key}: {v}"));
            return;
        }
    }
    if [
        "living_area",
        "plot_area",
        "usable_area",
        "gross_area",
        "construction_year",
        "energy_score",
    ]
    .contains(&key)
        && v.split_once(['-', '\u{2013}', '\u{2014}'])
            .is_some_and(|(a, b)| {
                a.bytes().any(|c| c.is_ascii_digit()) && b.bytes().any(|c| c.is_ascii_digit())
            })
    {
        listing.warnings.push(format!(
            "Unresolved {key}: source gives a range, not one value: {v}"
        ));
        return;
    }
    let v = if [
        "rooms",
        "bedrooms",
        "bathrooms",
        "living_area",
        "plot_area",
        "usable_area",
        "gross_area",
        "construction_year",
        "energy_score",
    ]
    .contains(&key)
    {
        let first = v.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
        let negative = key == "energy_score" && v[..first].trim_end().ends_with(['-', '\u{2212}']);
        let numeric = if negative {
            amount(&v[first..], &listing.language)
                .map(|s| if s == "0" { s } else { format!("-{s}") })
        } else {
            amount(&v, &listing.language)
        };
        match numeric {
            Some(v) => v,
            None => {
                listing.warnings.push(format!("Unresolved {key}: {v}"));
                return;
            }
        }
    } else {
        v
    };
    if key == "energy_score" && v.starts_with('-') {
        listing.warnings.push(
            "Signed source energy score retained; confirm the publishing schema's registered range"
                .into(),
        );
    }
    let v = if key == "country" { country(&v) } else { v };
    fact(listing, key, v);
}
fn property_kind(input: &str) -> Option<(&'static str, &'static str)> {
    Some(match input.trim().to_lowercase().as_str() {
        "house" | "townhouse" | "huis" | "woning" | "maison" | "haus" => ("residential", "house"),
        "apartment" | "appartement" | "wohnung" => ("residential", "apartment"),
        "villa" => ("residential", "villa"),
        "land" | "plot" | "grond" | "terrain" | "grundstück" => ("land", "other"),
        "building land" | "building plot" | "bouwgrond" | "terrain à bâtir" | "baugrundstück" => {
            ("land", "building-land")
        }
        "woodland" | "forest land" | "bosgrond" | "terrain boisé" | "waldgrundstück" => {
            ("land", "woodland")
        }
        "agricultural land" | "landbouwgrond" | "terrain agricole" | "ackerland" => {
            ("land", "agricultural")
        }
        "office" | "kantoor" | "bureau" | "büro" => ("commercial", "office"),
        "retail" | "shop" | "handelspand" | "commerce" | "laden" => ("commercial", "retail"),
        "warehouse" | "loods" | "entrepôt" | "lagerhalle" => ("industrial", "warehouse"),
        "industrial" => ("industrial", "other"),
        _ => return None,
    })
}
fn country(input: &str) -> String {
    let input = input.trim();
    match input.to_lowercase().as_str() {
        "belgium" | "belgië" | "belgique" | "belgien" => "BE".into(),
        "netherlands" | "nederland" | "pays-bas" | "niederlande" => "NL".into(),
        "france" | "frankrijk" | "frankreich" => "FR".into(),
        "germany" | "duitsland" | "allemagne" | "deutschland" => "DE".into(),
        "luxembourg" | "luxemburg" => "LU".into(),
        "united kingdom" | "royaume-uni" | "verenigd koninkrijk" => "GB".into(),
        "united states" | "united states of america" => "US".into(),
        _ if input.len() == 2 && input.bytes().all(|c| c.is_ascii_alphabetic()) => {
            input.to_ascii_uppercase()
        }
        _ => input.to_owned(),
    }
}
fn area_unit(value: &str) -> bool {
    let value = value.to_lowercase();
    ["m²", "m2", "sqm", "sq m", "ft²", "ft2", "sq ft", "hectare"]
        .iter()
        .any(|unit| value.contains(unit))
}
fn html_label(listing: &mut Listing, name: &str, value: &str) -> bool {
    let before = (
        listing.facts.clone(),
        listing.reference.clone(),
        listing.price.clone(),
        listing.summary.clone(),
        listing.location.clone(),
    );
    label(listing, name, value);
    before
        != (
            listing.facts.clone(),
            listing.reference.clone(),
            listing.price.clone(),
            listing.summary.clone(),
            listing.location.clone(),
        )
}
fn structured_label(listing: &mut Listing, name: &str, node: &Value) {
    let Some(v) = value(node) else { return };
    let unit = node
        .get("unitText")
        .or_else(|| node.get("unitCode"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let unit = match unit {
        "MTK" => "m²",
        "FTK" => "ft²",
        "HAR" => "hectare",
        "ACR" => "acre",
        _ => unit,
    };
    let language = listing.language.clone();
    if node.is_number() || node["value"].is_number() {
        listing.language = "en".into();
    }
    label(listing, name, &format!("{v} {unit}"));
    listing.language = language;
}
fn images(node: &Value, out: &mut Vec<String>) {
    match node {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => {
            for v in a {
                images(v, out);
            }
        }
        Value::Object(o) => {
            if types(node).iter().any(|t| t == "videoobject") {
                return;
            }
            if let Some(v) = o.get("contentUrl").or_else(|| o.get("url")) {
                images(v, out);
            }
        }
        _ => (),
    }
}
fn subject_chain(mut node: &Value) -> Vec<&Value> {
    let mut chain = vec![node];
    for _ in 0..MAX_GRAPH_DEPTH {
        if property_type(node) {
            break;
        }
        let next = ["mainEntity", "itemOffered", "about"]
            .iter()
            .find_map(|key| {
                let v = node.get(key)?;
                if v.is_object() {
                    Some(v)
                } else {
                    v.as_array()
                        .filter(|a| a.len() == 1)
                        .and_then(|a| a.first())
                }
            })
            .or_else(|| {
                node.get("offers").and_then(|v| {
                    let offer = v
                        .as_array()
                        .filter(|a| a.len() == 1)
                        .map(|a| &a[0])
                        .unwrap_or(v);
                    offer.get("itemOffered")
                })
            });
        match next {
            Some(next) => {
                node = next;
                chain.push(node);
            }
            None => break,
        }
    }
    chain
}
fn property_node(node: &Value) -> &Value {
    subject_chain(node).last().copied().unwrap_or(node)
}
fn structured(listing: &mut Listing, node: &Value) -> Option<String> {
    let chain = subject_chain(node);
    let property = property_node(node);
    let t = types(property);
    if t.iter().any(|t| {
        [
            "house",
            "apartment",
            "singlefamilyresidence",
            "residence",
            "accommodation",
        ]
        .contains(&t.as_str())
    }) {
        fact(listing, "category", "residential");
        if let Some(t) = t.iter().find(|t| {
            [
                "house",
                "apartment",
                "singlefamilyresidence",
                "residence",
                "accommodation",
            ]
            .contains(&t.as_str())
        }) {
            fact(listing, "subtype", t);
        }
    }
    for (source, category, subtype) in [
        ("landform", "land", "landform"),
        ("land", "land", "land"),
        ("plot", "land", "plot"),
        ("commercialproperty", "commercial", "commercialproperty"),
        ("office", "commercial", "office"),
        ("store", "commercial", "retail"),
        ("warehouse", "industrial", "warehouse"),
        ("industrialproperty", "industrial", "industrialproperty"),
    ] {
        if t.iter().any(|t| t == source) {
            fact(listing, "category", category);
            fact(listing, "subtype", subtype);
        }
    }
    if let Some(category) = property
        .get("category")
        .and_then(value)
        .or_else(|| node.get("category").and_then(value))
    {
        label(listing, "category", &category);
    }
    if let Some(answer) = property
        .get("hasBuilding")
        .or_else(|| property.get("has_building"))
    {
        if let Some(answer) = answer.as_bool() {
            fact(
                listing,
                "has_building",
                if answer { "true" } else { "false" },
            );
        } else if let Some(answer) = answer.as_str() {
            label(listing, "has_building", answer);
        }
    }
    if let Some(title) = chain.iter().find_map(|n| n.get("name").and_then(value)) {
        listing.title = plain(&title);
    }
    if let Some(description) = chain
        .iter()
        .find_map(|n| n.get("description").and_then(value))
    {
        listing.description = plain(&description);
    }
    if let Some(summary) = node
        .get("summary")
        .or_else(|| node.get("abstract"))
        .or_else(|| property.get("summary"))
        .or_else(|| property.get("abstract"))
        .and_then(value)
    {
        listing.summary = Some(plain(&summary));
    }
    if let Some(state) = node
        .get("availability")
        .or_else(|| property.get("availability"))
        .and_then(Value::as_str)
    {
        availability(listing, state);
    }
    if let Some(state) = node
        .get("status")
        .or_else(|| property.get("status"))
        .and_then(Value::as_str)
    {
        listing.status = Some(state.into());
    }
    for key in ["sku", "productID", "identifier"] {
        if let Some(reference) = chain.iter().find_map(|n| n.get(key).and_then(value)) {
            label(listing, "reference", &reference);
            break;
        }
    }
    if let Some(lang) = node
        .get("inLanguage")
        .or_else(|| property.get("inLanguage"))
        .and_then(value)
    {
        listing.language = lang;
    }
    let address = &property["address"];
    if let Some(s) = address.as_str() {
        listing.location = s.into();
    } else if address.is_object() {
        listing.location = [
            "streetAddress",
            "postalCode",
            "addressLocality",
            "addressRegion",
        ]
        .iter()
        .filter_map(|k| address.get(k).and_then(value))
        .collect::<Vec<_>>()
        .join(", ");
        if let Some(country) = address
            .get("addressCountry")
            .and_then(|v| value(v).or_else(|| v.get("name").and_then(value)))
        {
            label(listing, "country", &country);
        }
        for (src, key) in [
            ("postalCode", "postal_code"),
            ("addressLocality", "municipality"),
            ("streetAddress", "street"),
        ] {
            if let Some(v) = address.get(src).and_then(value) {
                fact(listing, key, v);
            }
        }
    }
    for (src, key) in [
        ("numberOfBedrooms", "bedrooms"),
        ("numberOfBathroomsTotal", "bathrooms"),
        ("numberOfBathrooms", "bathrooms"),
        ("numberOfRooms", "rooms"),
        ("yearBuilt", "construction_year"),
    ] {
        if let Some(v) = property.get(src) {
            structured_label(
                listing,
                match key {
                    "construction_year" => "year built",
                    _ => key,
                },
                v,
            );
        }
    }
    if let Some(area) = property.get("floorSize").and_then(value) {
        // Schema.org floorSize does not say living/usable/gross; do not merge definitions.
        if let Some(name) = property["floorSize"]["name"].as_str().filter(|n| {
            [
                "living area",
                "woonoppervlakte",
                "surface habitable",
                "wohnfläche",
                "usable area",
                "gross area",
            ]
            .contains(&n.to_lowercase().as_str())
        }) {
            structured_label(listing, name, &property["floorSize"]);
        } else {
            listing.warnings.push(format!(
                "Unscoped floorSize {area}: confirm the area definition"
            ));
        }
    }
    for (source, name) in [
        ("livingArea", "living area"),
        ("plotArea", "plot area"),
        ("landSize", "plot area"),
        ("constructionStage", "construction stage"),
        ("constructionStatus", "construction stage"),
    ] {
        if let Some(v) = property.get(source) {
            structured_label(listing, name, v);
        }
    }
    let mut offers = Vec::new();
    if let Some(offer) = chain.iter().find(|n| types(n).iter().any(|t| t == "offer")) {
        offers.push(*offer);
    } else {
        match chain
            .iter()
            .find_map(|n| n.get("offers"))
            .unwrap_or(&Value::Null)
        {
            Value::Array(a) => offers.extend(a.iter()),
            v @ Value::Object(_) => offers.push(v),
            _ => (),
        }
    }
    for offer in offers {
        let function = offer["businessFunction"]
            .as_str()
            .unwrap_or("")
            .to_lowercase();
        let function = function.rsplit(['/', '#']).next().unwrap_or(&function);
        if ["lease", "leaseout", "rent"].contains(&function) {
            fact(listing, "transaction", "rent");
        } else if function == "sell" {
            fact(listing, "transaction", "sale");
        }
        let specification = &offer["priceSpecification"];
        if let Some(p) = offer
            .get("price")
            .or_else(|| specification.get("price"))
            .and_then(value)
        {
            let currency = offer
                .get("priceCurrency")
                .or_else(|| specification.get("priceCurrency"))
                .and_then(Value::as_str);
            let period = specification
                .get("unitText")
                .or_else(|| specification.get("unitCode"))
                .or_else(|| offer.get("unitText"))
                .and_then(Value::as_str);
            // JSON numbers are already canonical decimal strings, independent of page locale.
            let raw_price = offer.get("price").or_else(|| specification.get("price"));
            let lang = listing.language.clone();
            if raw_price.is_some_and(|p| p.is_number()) {
                listing.language = "en".into();
            }
            price(listing, &p, currency, period);
            listing.language = lang;
        }
        if let Some(state) = offer["availability"].as_str() {
            availability(listing, state);
        }
    }
    for source in &chain {
        images(&source["image"], &mut listing.images);
    }
    if let Some(props) = property.get("additionalProperty") {
        let props = props
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![props.clone()]);
        for property in &props {
            if let (Some(name), Some(_)) = (
                property.get("name").and_then(value),
                property.get("value").and_then(value),
            ) {
                structured_label(listing, &name, property);
            }
        }
    }
    let floor_size = property.get("floorSize")?;
    let raw = value(floor_size)?;
    if !raw
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ' '))
    {
        return None;
    }
    amount(
        &raw,
        if floor_size.is_number() || floor_size["value"].is_number() {
            "en"
        } else {
            &listing.language
        },
    )
}
fn page(bytes: &[u8], url: &Url, _preferred: &str) -> Result<ParsedPage> {
    let html = std::str::from_utf8(bytes)
        .map_err(|_| fail("Page is not UTF-8; static parser cannot safely interpret it"))?;
    let document = Html::parse_document(html);
    let lang = document
        .select(&select("html[lang]"))
        .next()
        .and_then(|e| e.value().attr("lang"))
        .unwrap_or_default();
    let mut listing = Listing {
        source_url: Some(url.to_string()),
        language: lang.into(),
        ..Listing::default()
    };
    let mut metadata = BTreeMap::new();
    for e in document.select(&select("meta[property], meta[name]")) {
        if let (Some(key), Some(content)) = (
            e.value()
                .attr("property")
                .or_else(|| e.value().attr("name")),
            e.value().attr("content"),
        ) {
            metadata.insert(key.to_lowercase(), content.to_owned());
        }
    }
    listing.title = metadata
        .get("og:title")
        .cloned()
        .or_else(|| {
            document
                .select(&select("h1"))
                .find(|e| property_element(*e))
                .map(property_text)
        })
        .unwrap_or_default();
    listing.description = metadata
        .get("og:description")
        .or_else(|| metadata.get("description"))
        .cloned()
        .unwrap_or_default();
    listing.summary = metadata
        .get("og:description")
        .or_else(|| metadata.get("description"))
        .filter(|s| !s.trim().is_empty())
        .cloned();
    let mut structured_data = Vec::new();
    for e in document.select(&select("script[type='application/ld+json']")) {
        match serde_json::from_str::<Value>(&e.inner_html()) {
            Ok(v) => structured_data.push(v),
            Err(_) => listing
                .warnings
                .push("Malformed JSON-LD needs review".into()),
        }
    }
    let mut all = Vec::new();
    let mut graph_limited = false;
    for v in &structured_data {
        graph_limited |= !nodes(v, &mut all);
    }
    let graph = Graph::new(url, &all);
    let mut eligible = Vec::new();
    for v in &structured_data {
        candidate_nodes(v, &mut eligible, 0);
    }
    if graph_limited || all.len() >= MAX_GRAPH_NODES {
        listing
            .warnings
            .push("JSON-LD node limit reached; source needs review".into());
    }
    let eligible: Vec<_> = eligible
        .into_iter()
        .filter(|n| {
            types(n)
                .iter()
                .any(|t| ["webpage", "realestatelisting", "product", "offer"].contains(&t.as_str()))
                || property_type(n)
        })
        .collect();
    if eligible.len() > MAX_GRAPH_CANDIDATES {
        listing
            .warnings
            .push("JSON-LD candidate limit reached; source needs review".into());
    }
    let resolved: Vec<_> = eligible
        .iter()
        .take(MAX_GRAPH_CANDIDATES)
        .map(|n| graph.resolve(n, &mut listing.warnings))
        .collect();
    let mut candidates: Vec<_> = resolved
        .iter()
        .filter(|n| types(n).iter().any(|t| t == "realestatelisting"))
        .collect();
    // An explicit WebPage mainEntity/about takes precedence over unrelated graph roots.
    let primary: Vec<_> = resolved
        .iter()
        .filter(|n| types(n).iter().any(|t| t == "webpage"))
        .filter(|n| {
            n.get("url")
                .and_then(Value::as_str)
                .is_none_or(|href| same_origin(url, href).ok().as_ref() == Some(url))
        })
        .filter_map(|n| n.get("mainEntity").or_else(|| n.get("about")))
        .map(|n| {
            n.as_array()
                .filter(|a| a.len() == 1)
                .map(|a| &a[0])
                .unwrap_or(n)
        })
        .filter(|n| {
            property_type(property_node(n)) || types(n).iter().any(|t| t == "realestatelisting")
        })
        .collect();
    if !primary.is_empty() {
        candidates = primary;
    }
    if candidates.is_empty() {
        candidates = resolved
            .iter()
            .filter(|n| types(n).iter().any(|t| t == "product") && property_type(property_node(n)))
            .collect();
    }
    if candidates.is_empty() {
        candidates = resolved
            .iter()
            .filter(|n| types(n).iter().any(|t| t == "offer") && property_type(&n["itemOffered"]))
            .collect();
    }
    if candidates.is_empty() {
        candidates = resolved
            .iter()
            .filter(|n| property_type(n) && n.get("offers").is_some())
            .collect();
    }
    let mut unique = Vec::new();
    for candidate in candidates {
        if !unique.contains(&candidate) {
            unique.push(candidate);
        }
    }
    let mut candidates = unique;
    // A detail's own URL wins over separately declared recommendations.
    if candidates.len() > 1 {
        let own: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|n| {
                n["url"]
                    .as_str()
                    .and_then(|href| same_origin(url, href).ok())
                    .as_ref()
                    == Some(url)
            })
            .collect();
        if own.len() == 1 {
            candidates = own;
        }
    }
    let mut links = Vec::new();
    for e in document.select(&select(
        "a[href], link[rel='alternate'][href], link[rel='next'][href]",
    )) {
        let Some(href) = e.value().attr("href") else {
            continue;
        };
        let rel = e.value().attr("rel").unwrap_or("");
        let class = e.value().attr("class").unwrap_or("");
        if rel.contains("next")
            || rel.contains("alternate")
            || class.contains("pagin")
            || candidates.is_empty()
        {
            links.push(href.into());
        }
    }
    for node in &all {
        if types(node).iter().any(|t| t == "listitem") {
            let item = graph.resolve(&node["item"], &mut listing.warnings);
            if let Some(url) = node["url"].as_str().or_else(|| item["url"].as_str()) {
                links.push(url.into());
            }
        }
    }
    let mut previews = preview_pairs(&document, url);
    for node in &candidates {
        let property = node["url"]
            .as_str()
            .and_then(|href| same_origin(url, href).ok())
            .unwrap_or_else(|| url.clone());
        graph_previews(node, url, property.as_str(), &mut previews);
    }
    for node in &all {
        if types(node).iter().any(|t| t == "listitem") {
            let item = graph.resolve(&node["item"], &mut listing.warnings);
            if let Some(property) = item["url"]
                .as_str()
                .and_then(|href| same_origin(url, href).ok())
            {
                graph_previews(&item, url, property.as_str(), &mut previews);
            }
        }
    }
    if !candidates.is_empty() {
        let detail_urls: Vec<_> = candidates
            .iter()
            .filter_map(|node| node["url"].as_str())
            .filter_map(|href| same_origin(url, href).ok())
            .filter(|detail| detail != url)
            .collect();
        if detail_urls.len() == candidates.len() {
            links.extend(detail_urls.into_iter().map(|u| u.to_string()));
            links.extend(
                document
                    .select(&select("a[href]"))
                    .filter_map(|e| e.value().attr("href").map(str::to_owned)),
            );
            return Ok(ParsedPage {
                links,
                previews,
                ..Default::default()
            });
        }
    }
    if candidates.len() > 1 {
        return Ok(ParsedPage {
            links,
            previews,
            issue: Some("Multiple listing objects on one page; ambiguous source requires review"),
            ..Default::default()
        });
    }
    let mut floor_size = None;
    if let Some(node) = candidates.first() {
        if subject_chain(node).iter().any(|n| {
            ["mainEntity", "itemOffered", "about"]
                .iter()
                .any(|key| n[*key].as_array().is_some_and(|a| a.len() > 1))
        }) {
            return Ok(ParsedPage {
                links,
                previews,
                issue: Some("Multiple property subjects in JSON-LD; source needs review"),
                ..Default::default()
            });
        }
        floor_size = structured(&mut listing, node);
    }
    let mut labels_found = 0;
    let mut blocks = Vec::new();
    for row in document
        .select(&select("tr"))
        .filter(|e| property_element(*e))
        .take(MAX_GRAPH_NODES)
    {
        let cells = row
            .children()
            .filter_map(ElementRef::wrap)
            .filter(|e| ["th", "td"].contains(&e.value().name()))
            .map(property_text)
            .collect::<Vec<_>>();
        if cells.len() == 2 {
            labels_found += usize::from(html_label(&mut listing, &cells[0], &cells[1]));
            evidence_block(&mut blocks, format!("{}: {}", cells[0], cells[1]));
        }
    }
    for dt in document
        .select(&select("dl dt"))
        .filter(|e| property_element(*e))
        .take(MAX_GRAPH_NODES)
    {
        if let Some(dd) = dt
            .next_siblings()
            .filter_map(ElementRef::wrap)
            .next()
            .filter(|e| e.value().name() == "dd" && property_element(*e))
        {
            let (name, value) = (property_text(dt), property_text(dd));
            labels_found += usize::from(html_label(&mut listing, &name, &value));
            evidence_block(&mut blocks, format!("{name}: {value}"));
        }
    }
    for row in document
        .select(&select("div, li, p"))
        .filter(|e| property_element(*e))
        .take(MAX_GRAPH_NODES)
    {
        let children: Vec<_> = row.children().filter_map(ElementRef::wrap).collect();
        if children.len() == 2
            && !row.children().any(|child| {
                child
                    .value()
                    .as_text()
                    .is_some_and(|s| !s.trim().is_empty() && s.trim() != ":")
            })
            && children.iter().all(|e| {
                ["span", "strong", "b", "em", "small", "label", "div", "p"]
                    .contains(&e.value().name())
                    && e.select(&select("table, dl, section, article, a[href]"))
                        .next()
                        .is_none()
            })
        {
            let (name, value) = (property_text(children[0]), property_text(children[1]));
            if name.len() <= 100 && !value.is_empty() && value.len() <= 2000 {
                labels_found += usize::from(html_label(&mut listing, &name, &value));
                evidence_block(&mut blocks, format!("{name}: {value}"));
            }
        }
    }
    // Public references need no site-specific class and may be plain inline text.
    for element in document
        .select(&select("p, span, li, div"))
        .filter(|e| property_element(*e))
        .take(MAX_GRAPH_NODES)
    {
        let content = inline_label_text(element);
        if content.len() > 200 {
            continue;
        }
        let pair = content
            .split_once(':')
            .or_else(|| content.split_once(char::is_whitespace));
        if let Some((name, v)) = pair {
            if content.contains(':')
                || [
                    "ref",
                    "ref.",
                    "reference",
                    "referentie",
                    "référence",
                    "referenz",
                ]
                .contains(&name.trim().to_lowercase().as_str())
            {
                labels_found += usize::from(html_label(&mut listing, name, v.trim()));
            }
        }
    }
    // Price captions may precede or follow a standalone amount rather than
    // sharing a table row. Do not infer the rental period from transaction type.
    for caption in document
        .select(&select("p, span, label, div"))
        .filter(|e| property_element(*e))
        .take(MAX_GRAPH_NODES)
    {
        let name = inline_label_text(caption);
        if price_period(&field_name(&name)).is_none() {
            continue;
        }
        let before = caption.prev_siblings().filter_map(ElementRef::wrap).next();
        let after = caption.next_siblings().filter_map(ElementRef::wrap).next();
        let values: Vec<_> = [before, after]
            .into_iter()
            .flatten()
            .filter(|e| {
                ["p", "span", "strong", "b", "div"].contains(&e.value().name())
                    && property_element(*e)
            })
            .map(inline_label_text)
            .filter(|value| value.len() <= 120 && standalone_price(value))
            .collect();
        if values.len() == 1 {
            labels_found += usize::from(html_label(&mut listing, &name, &values[0]));
            evidence_block(&mut blocks, format!("{name}: {}", values[0]));
        }
    }
    for element in document
        .select(&select(
            "main [class], article [class], [itemprop='address'], main address, article address",
        ))
        .filter(|e| property_element(*e))
        .take(MAX_GRAPH_NODES)
    {
        if semantic_class(element, &["address"])
            || element.value().name() == "address"
            || element.value().attr("itemprop") == Some("address")
        {
            let address = property_text(element);
            labels_found += usize::from(html_label(&mut listing, "address", &address));
            evidence_block(&mut blocks, format!("Address: {address}"));
        }
    }
    if listing
        .facts
        .get("reference")
        .is_some_and(|reference| reference.scalar().is_none())
    {
        return Ok(ParsedPage {
            links,
            previews,
            issue: Some(
                "Conflicting public listing references; ambiguous property scope requires review",
            ),
            ..Default::default()
        });
    }
    // Some sites expose a standalone type-and-price heading rather than a
    // category in JSON-LD. Require an exact vocabulary term and the same price;
    // never classify a free-form marketing title or infer a transaction.
    if let Some(asking) = listing.price.clone() {
        for heading in document
            .select(&select("h2"))
            .filter(|e| property_element(*e))
            .take(128)
        {
            let heading = property_text(heading);
            let lower = heading.to_lowercase();
            for separator in [" for ", " voor ", " pour ", " für "] {
                if let Some((kind, total)) = lower.split_once(separator) {
                    let currency_matches = total.contains(&asking.currency.to_lowercase())
                        || match asking.currency.as_str() {
                            "EUR" => total.contains('€'),
                            "GBP" => total.contains('£'),
                            "USD" => total.contains("us$"),
                            _ => false,
                        };
                    if property_kind(kind).is_some()
                        && currency_matches
                        && amount(total, &listing.language).as_ref() == Some(&asking.amount)
                    {
                        label(&mut listing, "property type", kind);
                    }
                }
            }
        }
    }
    let body = document
        .select(&select("body"))
        .next()
        .map(|body| {
            body.descendants()
                .filter_map(|node| {
                    let value = node.value().as_text()?;
                    if node.ancestors().any(|parent| {
                        parent.value().as_element().is_some_and(|e| {
                            ["script", "style", "noscript", "template"].contains(&e.name())
                        })
                    }) {
                        return None;
                    }
                    Some(value.to_string())
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let lower = format!("{} {}", listing.title, url.path()).to_lowercase();
    for (key, needles, val) in [
        (
            "transaction",
            &[
                "te koop",
                "for sale",
                "à vendre",
                "a-vendre",
                "zu verkaufen",
            ][..],
            "sale",
        ),
        (
            "transaction",
            &["te huur", "for rent", "à louer", "a-louer", "zu vermieten"][..],
            "rent",
        ),
    ] {
        if needles.iter().any(|s| lower.contains(s)) && !listing.facts.contains_key(key) {
            listing.warnings.push(format!(
                "Inferred transaction {val} from title/URL; confirm transaction explicitly"
            ));
        }
    }
    if candidates.is_empty()
        && (labels_found < 2
            || (listing.reference.is_none() && !listing.facts.contains_key("transaction")))
    {
        let empty_mount = document
            .select(&select(
                "#app, #root, #__next, #__nuxt, #___gatsby, [ng-app]",
            ))
            .any(|e| {
                let content = text(e).to_lowercase();
                content.is_empty()
                    || [
                        "loading",
                        "loading...",
                        "laden",
                        "laden...",
                        "chargement",
                        "chargement...",
                    ]
                    .contains(&content.trim())
            });
        let scripts = document
            .select(&select("script[src], script[type='module']"))
            .next()
            .is_some();
        let noscript = document
            .select(&select("noscript"))
            .map(text)
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let requires_js = [
            "enable javascript",
            "javascript is required",
            "javascript required",
            "javascript in",
            "activez javascript",
            "javascript aktivieren",
        ]
        .iter()
        .any(|s| noscript.contains(s) || body.to_lowercase().contains(s));
        if requires_js || (scripts && (empty_mount || body.trim().is_empty())) {
            return Ok(ParsedPage { links, previews, issue:Some("Unresolved JavaScript-rendered page; static discovery cannot establish listing completeness"), ..Default::default() });
        }
        if listing.reference.is_some()
            || listing.facts.contains_key("transaction")
            || !listing.warnings.is_empty()
        {
            return Ok(ParsedPage { links, previews, issue:Some("Unresolved possible listing page; static extraction is insufficient and needs review"), ..Default::default() });
        }
        return Ok(ParsedPage {
            links,
            previews,
            ..Default::default()
        });
    }
    if candidates.is_empty() {
        listing
            .warnings
            .push("HTML fallback extraction: confirm listing facts and completeness".into());
    }
    let description = document
        .select(&select(
            "[itemprop='description'], .property-description, .listing-description, #description",
        ))
        .find(|e| property_element(*e))
        .or_else(|| {
            document
                .select(&select("main [class], article [class]"))
                .find(|e| {
                    property_element(*e)
                        && semantic_class(*e, &["description"])
                        && !e
                            .ancestors()
                            .filter_map(ElementRef::wrap)
                            .any(gallery_container)
                })
        });
    if let Some(description) = description {
        listing.description = property_text(description);
    }
    if listing.description.is_empty() && !body.is_empty() {
        listing
            .warnings
            .push("Description was not found; static rendering may be unsupported".into());
    }
    let gallery_selector = select("img, a[href], [itemprop='image'], [data-fancybox][href]");
    for e in document.select(&gallery_selector).filter(|e| {
        let gallery = e
            .ancestors()
            .filter_map(ElementRef::wrap)
            .any(gallery_container);
        let explicit = e.value().attr("itemprop") == Some("image")
            || e.value().attr("data-fancybox").is_some();
        (gallery || explicit)
            && (property_element(*e)
                || (e.value().name() == "img"
                    && property_element_except(*e, "button")
                    && e.ancestors()
                        .filter_map(ElementRef::wrap)
                        .find(|parent| parent.value().name() == "button")
                        .is_some_and(|button| {
                            let label = button
                                .value()
                                .attr("aria-label")
                                .unwrap_or_default()
                                .to_lowercase();
                            !["next", "prev", "previous", "close", "zoom", "play", "pause"]
                                .iter()
                                .any(|word| label.starts_with(word))
                                && !button.value().classes().any(|class| {
                                    class.split(['-', '_']).any(|word| {
                                        [
                                            "next", "prev", "previous", "arrow", "close", "zoom",
                                            "play", "pause",
                                        ]
                                        .contains(&word)
                                    })
                                })
                                && button
                                    .ancestors()
                                    .filter_map(ElementRef::wrap)
                                    .any(gallery_container)
                        })))
    }) {
        if e.value().name() == "video"
            || e.ancestors()
                .filter_map(ElementRef::wrap)
                .chain(std::iter::once(e))
                .any(|parent| {
                    parent
                        .value()
                        .attr("data-type")
                        .is_some_and(|v| v.eq_ignore_ascii_case("video"))
                })
        {
            continue;
        }
        if e.value().name() == "img"
            && e.value().attr("data-full").is_none()
            && e.value().attr("data-large").is_none()
        {
            if let Some(full) = e
                .ancestors()
                .filter_map(ElementRef::wrap)
                .filter(|e| e.value().name() == "a")
                .find_map(|e| e.value().attr("href").filter(|href| image_href(href)))
            {
                listing.images.push(full.into());
                continue;
            }
        }
        let responsive = responsive(e);
        if let Some(source) = e
            .value()
            .attr("data-full")
            .or_else(|| e.value().attr("data-large"))
            .or_else(|| lazy_source(e))
            .or_else(|| e.value().attr("href").filter(|href| image_href(href)))
            .or_else(|| e.value().attr("src"))
            .or_else(|| responsive.last().map(String::as_str))
        {
            listing.images.push(source.to_owned());
        }
    }
    // Structured/explicit gallery order is authoritative; an extra OG cover is last.
    if let Some(image) = metadata.get("og:image") {
        listing.images.push(image.clone());
    }
    let mut gallery = Vec::new();
    for image in &listing.images {
        match media_url(url, image) {
            Some(image) => {
                if !gallery.contains(&image) {
                    gallery.push(image);
                }
            }
            None => listing.warnings.push(format!(
                "Unsafe/unsupported gallery URL omitted: {}",
                image.chars().take(160).collect::<String>()
            )),
        }
    }
    listing.images = gallery;
    if listing.images.is_empty() {
        listing
            .warnings
            .push("No public gallery images found".into());
    }
    listing.id = source_id(url, listing.reference.as_deref());
    for element in document
        .select(&select("main p, article p, [itemprop='description']"))
        .filter(|e| property_element(*e))
        .take(128)
    {
        if element.select(&select("a[href]")).next().is_none() {
            let block = property_text(element);
            if !block.is_empty() {
                evidence_block(&mut blocks, block);
            }
        }
    }
    listing.infer_building_presence(
        floor_size.as_deref().is_some_and(|area| {
            crate::nostr::decimal(area) && !area.starts_with('-') && area != "0"
        }),
        &blocks.join("\n"),
    );
    let evidence = bounded(
        &format!(
            "Title: {}\nFacts: {}\nPrice: {}\nDescription: {}\n{}\n",
            bounded(&listing.title, 1000),
            serde_json::to_string(&listing.facts).unwrap_or_default(),
            serde_json::to_string(&listing.price).unwrap_or_default(),
            bounded(&listing.description, 6000),
            blocks.join("\n")
        ),
        MAX_EVIDENCE,
    );
    let issue = listing
        .warnings
        .iter()
        .any(|w| {
            w.contains("JSON-LD")
                && (w.contains("limit") || w.contains("Conflicting") || w.contains("Unresolved"))
        })
        .then_some("Unresolved or conflicting JSON-LD graph; extracted values need review");
    let mut seen_warnings = HashSet::new();
    listing.warnings.retain(|w| seen_warnings.insert(w.clone()));
    Ok(ParsedPage {
        listing: Some(listing),
        links,
        issue,
        evidence,
        previews,
    })
}
fn merge(candidates: Vec<Listing>, preferred: &str, scan: &mut Scan) {
    let mut groups = BTreeMap::<String, Vec<Listing>>::new();
    for listing in candidates {
        groups.entry(listing.id.clone()).or_default().push(listing);
    }
    for (id, mut variants) in groups {
        variants.sort_by_key(|l| {
            (
                !l.language.to_lowercase().starts_with(preferred),
                l.source_url.clone(),
            )
        });
        let mut listing = variants.remove(0);
        let mut languages = HashSet::from([listing.language.to_lowercase()]);
        let mut translations = Vec::new();
        for alternate in variants {
            for image in &alternate.images {
                if !listing.images.contains(image) {
                    listing.images.push(image.clone());
                }
            }
            if !languages.insert(alternate.language.to_lowercase()) {
                listing.warnings.push("Equivalent/duplicate source pages for the same reference and language require review".into());
                continue;
            }
            if listing.price != alternate.price || listing.facts != alternate.facts {
                listing.warnings.push(format!(
                    "Language variant {} disagrees on price or facts; confirm source values",
                    alternate.language
                ));
            }
            translations.push(vec![
                "vastgoed-i18n".into(),
                alternate.language,
                alternate.title,
                String::new(),
                alternate.description,
            ]);
        }
        if !listing.language.to_lowercase().starts_with(preferred) {
            listing.warnings.push(format!(
                "Preferred language unavailable; using {}",
                listing.language
            ));
        }
        if !translations.is_empty() {
            scan.translations.insert(id, translations);
        }
        scan.listings.push(listing);
    }
}

#[cfg(test)]
#[path = "scrape_layout_tests.rs"]
mod layout_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Reply;
    use std::io::Write;
    #[test]
    fn demo_origin_is_exact_and_applies_to_every_route() {
        for value in [
            "https://demo.screenestate.com",
            "https://demo.screenestate.com/",
            "https://demo.screenestate.com/nl/woningen/17?view=full",
            "https://demo.screenestate.com:443/fr/maison",
            "https://DEMO.SCREENESTATE.COM/en/",
        ] {
            assert!(is_demo_url(value), "{value}");
        }
        for value in [
            "http://demo.screenestate.com/",
            "https://demo.screenestate.com:444/",
            "https://sub.demo.screenestate.com/",
            "https://demo.screenestate.com.example.org/",
            "https://demo-screenestate.com/",
            "https://screenestate.com/demo.screenestate.com",
            "https://user@demo.screenestate.com/",
            "https://:password@demo.screenestate.com/",
            "https://@demo.screenestate.com/",
            "https://demo.screenestate.com@agency.example/",
            "https://demo.screenestate.com./",
            "demo.screenestate.com",
        ] {
            assert!(!is_demo_url(value), "{value}");
        }
    }
    #[test]
    fn public_reference_direct_text_ignores_nested_badges_and_area_abbreviations_are_scoped() {
        for (reference_markup, reference) in [
            ("<div>Ref: PUBLIC-17<div>New</div></div>", "PUBLIC-17"),
            (
                "<section><div>Referentie: PUBLIC-18<div>Beschikbaar</div></div></section>",
                "PUBLIC-18",
            ),
            (
                "<div><strong>Reference:</strong> PUBLIC-19<div>Featured</div></div>",
                "PUBLIC-19",
            ),
        ] {
            let html = format!(
                r##"<html lang="nl"><script type="application/ld+json">{{"@graph":[
              {{"@type":"RealEstateListing","mainEntity":{{"@id":"#home"}}}},
              {{"@id":"#home","@type":"House","numberOfBedrooms":3,"address":{{"addressCountry":"BE"}},"additionalProperty":[{{"name":"EPC-label","value":"A"}},{{"name":"EPC-waarde","value":-12.5}}]}}
            ]}}</script><main>{reference_markup}<table><tr><th>Bewoonbare opp.</th><td>126 m²</td></tr>
              <tr><th>Totale opp. grond</th><td>404 m²</td></tr><tr><th>Slaapkamer</th><td>7,5 m²</td></tr></table></main></html>"##
            );
            let parsed = page(
                html.as_bytes(),
                &Url::parse("https://badge.example.org/home").unwrap(),
                "nl",
            )
            .unwrap();
            let listing = parsed.listing.unwrap();
            assert_eq!(listing.reference.as_deref(), Some(reference));
            assert_eq!(listing.facts["living_area"].scalar(), Some("126"));
            assert_eq!(listing.facts["plot_area"].scalar(), Some("404"));
            assert_eq!(listing.facts["bedrooms"].scalar(), Some("3"));
            assert_eq!(listing.facts["energy_label"].scalar(), Some("A"));
            assert_eq!(listing.facts["energy_score"].scalar(), Some("-12.5"));
            assert!(!listing.facts.contains_key("jurisdiction"));
            assert_eq!(listing.facts["has_building"].scalar(), Some("true"));
            assert!(!parsed.evidence.contains("Featured"));
        }
    }
    #[test]
    fn overview_photo_identifiers_require_exact_strong_names_and_matching_property_links() {
        let cover =
            "https://assets.example.org/photos/8a14e7ab69c34f61a5db70d2e9c88f02.jpg?proof=original";
        let thumb = "https://pictures.example.org/signed-token/600x400/8a14e7ab69c34f61a5db70d2e9c88f02.jpg/end?proof=site";
        let overview = format!("<main><a href='/other'><img src='https://pictures.example.org/wrong/8a14e7ab69c34f61a5db70d2e9c88f02.jpg/end'/></a><a href='/home'><img loading='lazy' src='{thumb}'/></a></main>");
        let document = Html::parse_document(&overview);
        let previews = preview_pairs(
            &document,
            &Url::parse("https://catalog.example.org/").unwrap(),
        );
        let mut scan = Scan {
            listings: vec![Listing {
                id: "photo-id".into(),
                source_url: Some("https://catalog.example.org/home".into()),
                images: vec![cover.into()],
                ..Listing::default()
            }],
            ..Scan::default()
        };
        match_cover_previews(&mut scan, &previews);
        assert_eq!(
            scan.preview_sources,
            BTreeMap::from([(cover.into(), thumb.into())])
        );
        assert!(!same_photo(
            cover,
            "https://pictures.example.org/8a14e7ab69c34f61a5db70d2e9c88f02-small.jpg"
        ));
        assert!(!same_photo(
            "https://assets.example.org/cover.jpg",
            "https://pictures.example.org/cover.jpg"
        ));
        assert!(photo_identifier("https://pictures.example.org/8a14e7ab69c34f61a5db70d2e9c88f02.jpg/aa14e7ab69c34f61a5db70d2e9c88f02.jpg").is_none());
    }
    #[test]
    fn contact_tables_do_not_supply_property_address_country_or_llm_evidence() {
        let html = br#"<main><div>Ref: CONTACT-SAFE<div>Available</div></div>
          <table><tr><td>Name</td><td>Agent Example</td></tr><tr><td>E-mail</td><td>agent@example.org</td></tr>
          <tr><td>Country</td><td>BE</td></tr><tr><td>Address</td><td>Office address</td></tr></table>
          <dl><dt>Country</dt><dd>NL</dd><dt>Bedrooms</dt><dd>2</dd></dl></main>"#;
        let parsed = page(
            html,
            &Url::parse("https://contact.example.org/home").unwrap(),
            "en",
        )
        .unwrap();
        let listing = parsed.listing.unwrap();
        assert_eq!(listing.facts["country"].scalar(), Some("NL"));
        assert!(listing.location.is_empty());
        for excluded in ["Agent Example", "agent@example.org", "Office address"] {
            assert!(!parsed.evidence.contains(excluded));
        }
    }
    #[test]
    fn exact_type_and_matching_price_headings_are_explicit_but_marketing_titles_are_not() {
        for (lang, kind, separator, currency) in [
            ("en", "Woodland", "for", "EUR"),
            ("nl", "Bosgrond", "voor", "€"),
            ("fr", "Terrain boisé", "pour", "EUR"),
            ("de", "Waldgrundstück", "für", "EUR"),
        ] {
            let html = format!(
                r#"<html lang="{lang}"><script type="application/ld+json">{{"@type":"RealEstateListing","name":"House near a forest","itemOffered":{{"@type":"Place","address":{{"addressCountry":"DE"}}}},"offers":{{"price":82500,"priceCurrency":"EUR"}}}}</script><main><h1>House near a forest</h1><h2>{kind} {separator} {currency} 82500</h2></main></html>"#
            );
            let listing = page(
                html.as_bytes(),
                &Url::parse("https://types.example.org/item").unwrap(),
                lang,
            )
            .unwrap()
            .listing
            .unwrap();
            assert_eq!(listing.facts["category"].scalar(), Some("land"));
            assert_eq!(listing.facts["subtype"].scalar(), Some("woodland"));
            assert_eq!(
                listing.facts["source_property_type"].scalar(),
                Some(kind.to_lowercase().as_str())
            );
            for key in ["transaction", "has_building", "jurisdiction"] {
                assert!(!listing.facts.contains_key(key));
            }
        }
        for heading in [
            "<h1>Woodland for EUR 82500</h1>",
            "<h2>Woodland for EUR 70000</h2>",
            "<h2>Woodland for USD 82500</h2>",
            "<h2>House overlooking woodland for EUR 82500</h2>",
            "<section aria-label='Similar properties'><h2>Woodland for EUR 82500</h2></section>",
        ] {
            let html = format!(
                r#"<script type="application/ld+json">{{"@type":"RealEstateListing","itemOffered":{{"@type":"Place"}},"offers":{{"price":82500,"priceCurrency":"EUR"}}}}</script><main>{heading}</main>"#
            );
            let listing = page(
                html.as_bytes(),
                &Url::parse("https://types.example.org/item").unwrap(),
                "en",
            )
            .unwrap()
            .listing
            .unwrap();
            assert!(!listing.facts.contains_key("category"), "{heading}");
        }
    }
    #[test]
    #[ignore = "Opt-in public HTTPS diagnostic: robots-aware GETs only, no full scan or application writes"]
    fn live_public_property_extraction_read_only() {
        struct ReadOnly {
            network: crate::net::Network,
            requests: Vec<(&'static str, String)>,
        }
        impl Fetch for ReadOnly {
            fn get(&mut self, url: &Url, limit: usize) -> Result<Reply> {
                self.requests.push(("GET", url.to_string()));
                self.network.get(url, limit)
            }
        }
        let home = Url::parse("https://immosign-plus.be/").unwrap();
        let mut fetch = ReadOnly {
            network: crate::net::Network::for_url(&home).unwrap(),
            requests: Vec::new(),
        };
        let overview = fetch.get(&home, BODY_LIMIT).expect("public homepage read");
        let document = Html::parse_document(std::str::from_utf8(&overview.body).unwrap());
        let overview_previews = preview_pairs(&document, &overview.url);
        println!(
            "HOMEPAGE {}",
            serde_json::json!({"url": overview.url.as_str(), "bytes": overview.body.len(), "preview_pairs": overview_previews.len()})
        );
        let mut result = Scan::default();
        let mut previews = overview_previews;
        for (requested, reference, category, living_area) in [
            (
                "https://immosign-plus.be/nl/aanbod/4536276/huis-te-koop-in-3960-bree",
                "583-PEERDBN-45-NEW_2026",
                Some("residential"),
                Some("126"),
            ),
            (
                "https://immosign-plus.be/nl/aanbod/4528322",
                "H274-INK-1A",
                Some("residential"),
                Some("120"),
            ),
            (
                "https://immosign-plus.be/nl/aanbod/4261341",
                "461-ROZ-ZN-NIEUWC",
                Some("land"),
                None,
            ),
        ] {
            let requested = Url::parse(requested).unwrap();
            let reply = fetch
                .get(&requested, BODY_LIMIT)
                .expect("public detail read");
            let parsed = page(&reply.body, &reply.url, "nl").unwrap();
            let html = Html::parse_document(std::str::from_utf8(&reply.body).unwrap());
            let graph: Vec<_> = html
                .select(&select("script[type='application/ld+json']"))
                .filter_map(|e| serde_json::from_str::<Value>(&e.inner_html()).ok())
                .collect();
            let mut graph_nodes = Vec::new();
            for node in &graph {
                nodes(node, &mut graph_nodes);
            }
            let graph_summary: Vec<_> = graph_nodes.iter().filter(|n| property_type(n) || types(n).iter().any(|t| t == "realestatelisting")).take(10)
                .map(|n| serde_json::json!({"type": n["@type"], "id": n["@id"], "mainEntity": n["mainEntity"], "itemOffered": n["itemOffered"], "about": n["about"], "category": n["category"], "address": n["address"]})).collect();
            let Some(listing) = parsed.listing else {
                println!(
                    "UNRESOLVED {}",
                    serde_json::json!({"requested": requested.as_str(), "final_url": reply.url.as_str(), "issue": parsed.issue, "graph": graph_summary})
                );
                continue;
            };
            assert_eq!(listing.reference.as_deref(), Some(reference));
            assert_eq!(listing.facts["country"].scalar(), Some("BE"));
            assert_eq!(
                listing.facts.get("category").and_then(Fact::scalar),
                category
            );
            assert_eq!(
                listing.facts.get("living_area").and_then(Fact::scalar),
                living_area
            );
            assert!(parsed.evidence.len() <= MAX_EVIDENCE);
            let cover = listing.images.first();
            let matching: Vec<_> = previews
                .iter()
                .chain(&parsed.previews)
                .filter(|(property, original, _)| {
                    (property == reply.url.as_str() || property == requested.as_str())
                        && cover.is_some_and(|cover| same_photo(cover, original))
                })
                .collect();
            println!(
                "PROPERTY {}",
                serde_json::json!({
                    "requested": requested.as_str(), "final_url": reply.url.as_str(), "html_bytes": reply.body.len(),
                    "id": listing.id, "reference": listing.reference, "fact_keys": listing.facts.keys().collect::<Vec<_>>(),
                    "facts": listing.facts, "price": listing.price, "images": listing.images.len(), "cover": cover,
                    "evidence_bytes": parsed.evidence.len(), "evidence_excerpt": bounded(&parsed.evidence, 1000),
                    "detail_preview_pairs": parsed.previews.len(), "exact_cover_renditions": matching,
                    "warnings": listing.warnings, "issue": parsed.issue, "graph": graph_summary,
                    "has_building": listing.facts.get("has_building"), "jurisdiction": listing.facts.get("jurisdiction"),
                })
            );
            let aliases = result.source_aliases.entry(listing.id.clone()).or_default();
            for url in [&requested, &reply.url] {
                let previous = source_id(url, None);
                if previous != listing.id && !aliases.contains(&previous) {
                    aliases.push(previous);
                }
            }
            result.evidence.insert(listing.id.clone(), parsed.evidence);
            result.listings.push(listing);
            previews.extend(parsed.previews);
        }
        assert_eq!(
            result.listings.len(),
            3,
            "all three public details must resolve"
        );
        assert_eq!(
            fetch.requests.len(),
            4,
            "exactly homepage + three detail reads; no discovery crawl"
        );
        match_cover_previews(&mut result, &previews);
        println!(
            "INTEGRATION {}",
            serde_json::json!({"evidence_blocks": result.evidence.len(), "preview_sources": result.preview_sources, "source_aliases": result.source_aliases})
        );
        let (original, rendition) = result
            .preview_sources
            .iter()
            .find(|(cover, _)| result.listings[0].images.first() == Some(cover))
            .expect(
                "homepage must expose an exact matching rendition of the first property's cover",
            );
        assert!(previews.iter().any(|(_, _, exposed)| exposed == rendition));
        let rendition_url = crate::net::https_url(rendition).unwrap();
        let mut image_fetch = ReadOnly {
            network: crate::net::Network::for_url(&rendition_url).unwrap(),
            requests: Vec::new(),
        };
        match image_fetch.get(&rendition_url, crate::net::IMAGE_LIMIT) {
            Ok(reply) => {
                let thumbnail = crate::media::thumbnail(&reply.body)
                    .expect("public rendition must decode to an in-memory thumbnail");
                assert!(thumbnail.starts_with("data:image/jpeg;base64,"));
                println!(
                    "PREVIEW {}",
                    serde_json::json!({"original": original, "site_rendition": rendition, "fetched_url": reply.url.as_str(), "bytes": reply.body.len(), "in_memory_thumbnail_bytes": thumbnail.len(), "decoded": true})
                );
            }
            Err(error) => panic!("Exact site-exposed rendition refused without bypass: {error}"),
        }
        fetch.requests.extend(image_fetch.requests);
        assert_eq!(
            fetch.requests.len(),
            5,
            "four public page reads and one exact preview read only"
        );
        assert!(fetch.requests.iter().all(|(method, _)| *method == "GET"));
        println!("READ_ONLY_ASSERTION: 5 explicit robots-aware GETs (+ automatic robots/redirect reads); no database, relay, publication, cache or filesystem-write API used (Cargo build artifacts are outside this assertion)");
    }
    #[test]
    fn linked_document_graph_keeps_the_property_separate_from_offices_and_relateds() {
        let html = r##"<html lang="nl"><head><script type="application/ld+json">{
          "@context":"https://unreachable.example/context", "@graph":[
            {"@id":"#web","@type":"WebPage","url":"/homes/17","mainEntity":{"@id":"#listing"}},
            {"@id":"#listing","@type":"RealEstateListing","name":"Courtyard home","mainEntity":{"@id":"#offer"},"publisher":{"@id":"#agency"},"isRelatedTo":{"@id":"#other"}},
            {"@id":"#offer","@type":"Offer","identifier":{"@id":"#reference"},"businessFunction":"http://purl.org/goodrelations/v1#LeaseOut","priceSpecification":{"@id":"#price"},"itemOffered":{"@id":"#home"}},
            {"@id":"#home","@type":["https://schema.org/House","https://schema.org/Product"],"description":"A public property description","address":{"@id":"#address"},"numberOfBedrooms":3,"numberOfRooms":7,"floorSize":{"name":"Living area","value":125.75,"unitCode":"MTK"},"additionalProperty":[{"@id":"#land"}],"image":[{"@id":"#photo"}],"offers":{"@id":"#offer"}},
            {"@id":"#reference","@type":"PropertyValue","value":"HOME-17"},
            {"@id":"#address","@type":"PostalAddress","streetAddress":"Example Lane 17","addressLocality":"Exampleville","addressCountry":{"@id":"#country"}},
            {"@id":"#country","@type":"Country","name":"Nederland"},
            {"@id":"#price","@type":"UnitPriceSpecification","price":1499.125,"priceCurrency":"EUR","unitText":"month"},
            {"@id":"#land","@type":"PropertyValue","name":"Plot area","value":400,"unitCode":"MTK"},
            {"@id":"#photo","@type":"ImageObject","contentUrl":"/photos/home-17.jpg?signature=keep","thumbnailUrl":"/photos/home-17-small.webp?signature=also-keep"},
            {"@id":"#agency","@type":"RealEstateAgent","name":"Office not property","address":{"addressCountry":"BE","streetAddress":"Office address"}},
            {"@id":"#other","@type":"RealEstateListing","url":"/homes/other","identifier":"OTHER","itemOffered":{"@type":"Apartment","numberOfBedrooms":99,"address":{"addressCountry":"DE"}}}
          ]}</script></head><body><main><p>Property notes only.</p></main></body></html>"##;
        let url = Url::parse("https://courtyard.example.org/homes/17").unwrap();
        let parsed = page(html.as_bytes(), &url, "nl").unwrap();
        let listing = parsed.listing.unwrap();
        assert_eq!(listing.reference.as_deref(), Some("HOME-17"));
        assert_eq!(listing.facts["category"].scalar(), Some("residential"));
        assert_eq!(listing.facts["subtype"].scalar(), Some("house"));
        assert_eq!(listing.facts["country"].scalar(), Some("NL"));
        assert_eq!(listing.facts["bedrooms"].scalar(), Some("3"));
        assert_eq!(listing.facts["rooms"].scalar(), Some("7"));
        assert_eq!(listing.facts["living_area"].scalar(), Some("125.75"));
        assert_eq!(listing.facts["plot_area"].scalar(), Some("400"));
        assert_eq!(listing.price.as_ref().unwrap().amount, "1499.125");
        assert_eq!(
            listing.price.as_ref().unwrap().frequency.as_deref(),
            Some("month")
        );
        assert_eq!(listing.facts["transaction"].scalar(), Some("rent"));
        assert!(!listing.facts.contains_key("jurisdiction"));
        assert_eq!(listing.facts["has_building"].scalar(), Some("true"));
        assert!(listing.warnings.iter().any(|w| w.contains("Cyclic")));
        assert!(parsed.evidence.contains("Property notes only"));
        for unrelated in [
            "Office not property",
            "Office address",
            "OTHER",
            "99 bedrooms",
        ] {
            assert!(!parsed.evidence.contains(unrelated));
        }
        assert_eq!(
            parsed.previews,
            vec![(
                url.to_string(),
                "https://courtyard.example.org/photos/home-17.jpg?signature=keep".into(),
                "https://courtyard.example.org/photos/home-17-small.webp?signature=also-keep"
                    .into()
            )]
        );
    }
    #[test]
    fn graph_categories_and_countries_are_explicit_not_title_or_origin_guesses() {
        for (kind, category) in [
            ("Landform", "land"),
            ("Office", "commercial"),
            ("Warehouse", "industrial"),
        ] {
            let html = format!(
                r##"<html lang="fr"><script type="application/ld+json">{{"@graph":[
              {{"@type":"RealEstateListing","name":"House for rent in Belgium","about":{{"@id":"#property"}}}},
              {{"@id":"#property","@type":"{kind}","address":{{"addressCountry":"France"}},"offers":{{"price":1000,"priceCurrency":"EUR","businessFunction":"LeaseOut"}}}}
            ]}}</script></html>"##
            );
            let listing = page(
                html.as_bytes(),
                &Url::parse("https://nonbelgian.example/house").unwrap(),
                "fr",
            )
            .unwrap()
            .listing
            .unwrap();
            assert_eq!(listing.facts["category"].scalar(), Some(category));
            assert_eq!(listing.facts["country"].scalar(), Some("FR"));
            assert_eq!(listing.price.unwrap().frequency, None);
            assert!(!listing.facts.contains_key("jurisdiction"));
            assert!(!listing.facts.contains_key("has_building"));
        }
    }
    #[test]
    fn generic_localized_labels_and_public_references_need_no_site_classes() {
        for (lang, body, reference, living, plot, score) in [
            ("nl", "<p>Referentie: ZUID-12</p><table><tr><th> Bewoonbare   oppervlakte (m²): </th><td>145,5 m²</td></tr><tr><th>Grondoppervlakte</th><td>600 m²</td></tr><tr><th>EPC-score</th><td>-12,5 kWh/m²/jaar</td></tr></table>", "ZUID-12", "145.5", "600", "-12.5"),
            ("fr", "<p><b>Référence</b> : EST-34</p><dl><div><dt>Superficie habitable</dt><dd>87,25 m²</dd></div><div><dt>Superficie du terrain</dt><dd>250 m²</dd></div><div><dt>PEB</dt><dd>42,5 kWh/m²/an</dd></div></dl>", "EST-34", "87.25", "250", "42.5"),
            ("de", "<p>Ref. WEST-56</p><div><span>Wohnfläche</span><strong>102,5 m²</strong></div><div><b>Grundstücksfläche</b><span>700 m²</span></div><div><span>Energiekennwert</span><span>−8,25 kWh/m²/Jahr</span></div>", "WEST-56", "102.5", "700", "-8.25"),
            ("en", "<article><header><p>Reference NORTH-78</p></header><ul><li><b>Living area</b><span>1,250.5 m²</span></li><li><b>Plot area</b><span>2,000 m²</span></li><li><b>EPC score</b><span>0 kWh/m²/year</span></li></ul></article>", "NORTH-78", "1250.5", "2000", "0"),
        ] {
            let html = format!("<html lang='{lang}'><body><nav><p>Reference: NAV-IGNORE</p></nav><main><h1>Property</h1>{body}</main><footer><dl><dt>Country</dt><dd>BE</dd></dl></footer></body></html>");
            let parsed = page(html.as_bytes(), &Url::parse("https://labelled.example/detail").unwrap(), lang).unwrap();
            let listing = parsed.listing.unwrap();
            assert_eq!(listing.reference.as_deref(), Some(reference), "{lang}");
            assert_eq!(listing.facts["living_area"].scalar(), Some(living));
            assert_eq!(listing.facts["plot_area"].scalar(), Some(plot));
            assert_eq!(listing.facts["energy_score"].scalar(), Some(score));
            assert!(!listing.facts.contains_key("country"));
            assert!(!parsed.evidence.contains("NAV-IGNORE"));
        }
    }
    #[test]
    fn plain_inline_labels_and_nested_two_column_cells_are_deterministic() {
        let html = br#"<html lang="en"><main><h1>Home</h1><p>Ref: INLINE-1</p>
          <div><div><span>Living area</span></div><div><strong>120.5 m2</strong></div></div>
          <p>Bedrooms: 3</p><p>Bathrooms: 2</p><p>Country: DE</p>
          <section aria-label="Similar properties"><p>Ref: OTHER</p><p>Bedrooms: 90</p></section>
          <div><span>Plot area</span><span>300 - 400 m2</span></div></main></html>"#;
        let parsed = page(
            html,
            &Url::parse("https://inline.example.org/home").unwrap(),
            "en",
        )
        .unwrap();
        let listing = parsed.listing.unwrap();
        assert_eq!(listing.reference.as_deref(), Some("INLINE-1"));
        for (key, expected) in [
            ("living_area", "120.5"),
            ("bedrooms", "3"),
            ("bathrooms", "2"),
            ("country", "DE"),
        ] {
            assert_eq!(listing.facts[key].scalar(), Some(expected));
        }
        assert!(!listing.facts.contains_key("plot_area"));
        assert!(!parsed.evidence.contains("OTHER"));
    }
    #[test]
    fn conflicting_html_references_do_not_turn_an_overview_into_one_property() {
        let html = b"<main><article><a href='one'>Home one</a><p>Ref: ONE</p><p>Bedrooms: 2</p></article><article><a href='two'>Home two</a><p>Ref: TWO</p><p>Bedrooms: 3</p></article></main>";
        let parsed = page(
            html,
            &Url::parse("https://cards.example.org/region/").unwrap(),
            "en",
        )
        .unwrap();
        assert!(parsed.listing.is_none());
        assert!(parsed
            .issue
            .unwrap()
            .contains("Conflicting public listing references"));
        assert!(parsed.links.contains(&"one".into()));
        assert!(parsed.links.contains(&"two".into()));
    }
    #[test]
    fn rooms_are_not_areas_and_ambiguous_area_definitions_and_units_stay_unresolved() {
        let html = r#"<html lang="en"><script type="application/ld+json">{
          "@type":"RealEstateListing","itemOffered":{"@type":"House","numberOfRooms":8,"floorSize":{"value":200,"unitCode":"MTK"},
          "additionalProperty":[{"name":"Bedrooms","value":14,"unitCode":"MTK"},{"name":"Living area","value":1200,"unitCode":"FTK"}]}}
          </script><main><table>
          <tr><th>Bedroom</th><td>12 m²</td></tr><tr><th>Bathrooms (m²)</th><td>9</td></tr>
          <tr><th>Bedrooms</th><td>3 - 4</td></tr><tr><th>Surface</th><td>300 m²</td></tr>
          <tr><th>Plot area (ha)</th><td>2</td></tr></table></main></html>"#;
        let listing = page(
            html.as_bytes(),
            &Url::parse("https://measurements.example/a").unwrap(),
            "en",
        )
        .unwrap()
        .listing
        .unwrap();
        assert_eq!(listing.facts["rooms"].scalar(), Some("8"));
        for key in [
            "bedrooms",
            "bathrooms",
            "living_area",
            "plot_area",
            "usable_area",
            "gross_area",
        ] {
            assert!(!listing.facts.contains_key(key), "{key}");
        }
        assert!(listing
            .warnings
            .iter()
            .any(|w| w.contains("Unscoped floorSize")));
        assert!(listing.warnings.iter().any(|w| w.contains("Room area")));
        assert!(listing.facts.contains_key("source_living_area"));
        assert!(listing.facts.contains_key("source_plot_area"));
        assert_eq!(listing.facts["has_building"].scalar(), Some("true"));
    }
    #[test]
    fn floor_size_establishes_presence_only_for_this_existing_property() {
        for (property, description, body, expected) in [
            (
                r#""floorSize":{"value":120,"unitCode":"MTK"}"#,
                "A home",
                "",
                Some("true"),
            ),
            (
                r#""floorSize":{"value":120,"unitCode":"FTK"}"#,
                "A home",
                "",
                Some("true"),
            ),
            (
                r#""plotArea":{"value":400,"unitCode":"MTK"}"#,
                "A plot",
                "",
                None,
            ),
            (
                r#""floorSize":{"value":0,"unitCode":"MTK"}"#,
                "A home",
                "",
                None,
            ),
            (
                r#""floorSize":{"value":"100-200","unitCode":"MTK"}"#,
                "A home",
                "",
                None,
            ),
            (
                r#""floorSize":{"value":120,"unitCode":"MTK"}"#,
                "An off-plan home",
                "",
                None,
            ),
            (
                r#""floorSize":{"value":120,"unitCode":"MTK"},"hasBuilding":false"#,
                "A home",
                "",
                Some("false"),
            ),
            (
                r#""floorSize":{"value":120,"unitCode":"MTK"}"#,
                "A home",
                "<dl><dt>Existing building</dt><dd>No</dd></dl>",
                Some("false"),
            ),
            (
                r#""floorSize":{"value":120,"unitCode":"MTK"}"#,
                "A home",
                "<dl><dt>Existing building</dt><dd>Unknown</dd></dl>",
                None,
            ),
            (
                r#""floorSize":{"value":120,"unitCode":"MTK"}"#,
                "A home",
                "<dl><dt>Construction stage</dt><dd>Off-plan</dd></dl>",
                None,
            ),
            (
                r#""floorSize":{"value":120,"unitCode":"MTK"}"#,
                "There is no existing building.",
                "",
                None,
            ),
            (
                r#""floorSize":{"value":120,"unitCode":"MTK"}"#,
                "A home",
                "<p>This is an off-plan apartment.</p>",
                None,
            ),
        ] {
            let html = format!(
                r#"<html lang="en"><script type="application/ld+json">{{"@type":"RealEstateListing","name":"Property","description":"{description}","itemOffered":{{"@type":"House",{property}}}}}</script><main>{body}</main></html>"#
            );
            let listing = page(
                html.as_bytes(),
                &Url::parse("https://agency.example/home").unwrap(),
                "en",
            )
            .unwrap()
            .listing
            .unwrap();
            assert_eq!(
                listing.facts.get("has_building").and_then(Fact::scalar),
                expected,
                "{property}: {description}: {body}"
            );
            assert!(!listing.facts.contains_key("living_area"));
        }
        let html = br#"<html lang="en"><script type="application/ld+json">{"@type":"RealEstateListing","name":"Property","itemOffered":{"@type":"House"},"publisher":{"@type":"RealEstateAgent","floorSize":{"value":120,"unitCode":"MTK"}}}</script><main><aside class="related"><table><tr><th>Living area</th><td>200 m2</td></tr></table></aside></main></html>"#;
        let listing = page(
            html,
            &Url::parse("https://agency.example/home").unwrap(),
            "en",
        )
        .unwrap()
        .listing
        .unwrap();
        assert!(!listing.facts.contains_key("has_building"));
    }
    #[test]
    fn duplicate_graph_ids_cycles_missing_definitions_and_ambiguous_subjects_are_not_guessed() {
        let url = Url::parse("https://ambiguous.example/detail").unwrap();
        let conflict = r##"<script type="application/ld+json">{"@graph":[
          {"@type":"RealEstateListing","mainEntity":{"@id":"#home"}},
          {"@id":"#home","@type":"House","numberOfBedrooms":2},
          {"@id":"https://ambiguous.example/detail#home","@type":"House","numberOfBedrooms":9}
        ]}</script>"##;
        let parsed = page(conflict.as_bytes(), &url, "en").unwrap();
        assert!(parsed.issue.is_some());
        let listing = parsed.listing.unwrap();
        assert!(!listing.facts.contains_key("bedrooms"));
        assert!(listing
            .warnings
            .iter()
            .any(|w| w.contains("Conflicting JSON-LD @id")));
        let missing = br##"<script type="application/ld+json">{"@type":"RealEstateListing","about":{"@id":"https://external.example/property"}}</script>"##;
        let parsed = page(missing, &url, "en").unwrap();
        assert!(parsed.issue.is_some());
        assert!(parsed.listing.unwrap().facts.is_empty());
        let cycle = br##"<script type="application/ld+json">{"@graph":[{"@type":"RealEstateListing","about":{"@id":"#a"}},{"@id":"#a","mainEntity":{"@id":"#b"}},{"@id":"#b","mainEntity":{"@id":"#a"}}]}</script>"##;
        let parsed = page(cycle, &url, "en").unwrap();
        assert!(parsed
            .listing
            .unwrap()
            .warnings
            .iter()
            .any(|w| w.contains("Cyclic")));
        let multi = br#"<script type="application/ld+json">{"@type":"RealEstateListing","about":[{"@type":"House","numberOfBedrooms":2},{"@type":"House","numberOfBedrooms":4}]}</script>"#;
        let parsed = page(multi, &url, "en").unwrap();
        assert!(parsed.listing.is_none());
        assert!(parsed.issue.unwrap().contains("Multiple property subjects"));
    }
    #[test]
    fn single_result_index_and_linked_itemlist_discover_instead_of_importing_a_card() {
        let url = Url::parse("https://onecard.example.org/catalog/region/").unwrap();
        let html = br#"<script type="application/ld+json">{"@type":"RealEstateListing","url":"homes/one","name":"One card","identifier":"CARD"}</script>"#;
        let parsed = page(html, &url, "en").unwrap();
        assert!(parsed.listing.is_none());
        assert!(parsed
            .links
            .contains(&"https://onecard.example.org/catalog/region/homes/one".into()));
        let html = br##"<script type="application/ld+json">{"@graph":[
          {"@type":"ItemList","itemListElement":[{"@type":"ListItem","item":{"@id":"#card"}}]},
          {"@id":"#card","@type":"RealEstateListing","url":"homes/two","identifier":"TWO"}
        ]}</script>"##;
        let parsed = page(html, &url, "en").unwrap();
        assert!(parsed.listing.is_none());
        assert!(parsed.links.iter().any(|link| link.ends_with("homes/two")));
    }
    #[test]
    fn evidence_is_bounded_property_only_and_excludes_scripts_forms_navigation_and_relateds() {
        let html = format!(
            r#"<html><nav><p>Ref: NAV</p><p>NAVSECRET</p></nav><main>
          <h1>Garden property</h1><p>Ref: GARDEN</p><dl><dt>Bedrooms</dt><dd>2</dd></dl>
          <div itemprop="description">Property description<script>SCRIPTSECRET</script><form>FORMSECRET</form></div>
          <p>PUBLICNOTES</p><form><dl><dt>Country</dt><dd>FORMCOUNTRY</dd></dl></form>
          <section><h2>Similar properties</h2><p>RELATEDSECRET</p><dl><dt>Reference</dt><dd>OTHER</dd><dt>Bedrooms</dt><dd>99</dd></dl></section>
          <aside><p>ASIDESECRET</p></aside><p>{}</p></main><footer>FOOTERSECRET</footer></html>"#,
            "Public detail. ".repeat(2000)
        );
        let parsed = page(
            html.as_bytes(),
            &Url::parse("https://evidence.example/property").unwrap(),
            "en",
        )
        .unwrap();
        let listing = parsed.listing.unwrap();
        assert_eq!(listing.reference.as_deref(), Some("GARDEN"));
        assert_eq!(listing.facts["bedrooms"].scalar(), Some("2"));
        assert_eq!(listing.description, "Property description");
        assert!(!listing.facts.contains_key("country"));
        assert!(parsed.evidence.contains("PUBLICNOTES"));
        assert!(parsed.evidence.len() <= MAX_EVIDENCE);
        for excluded in [
            "NAVSECRET",
            "SCRIPTSECRET",
            "FORMSECRET",
            "FORMCOUNTRY",
            "RELATEDSECRET",
            "OTHER",
            "ASIDESECRET",
            "FOOTERSECRET",
        ] {
            assert!(!parsed.evidence.contains(excluded), "{excluded}");
        }
    }
    struct Offline {
        routes: BTreeMap<String, (String, Vec<u8>)>,
        requests: Vec<String>,
    }
    impl Fetch for Offline {
        fn robots(&mut self, _: &Url) -> Result<String> {
            Ok(String::new())
        }
        fn get(&mut self, url: &Url, _: usize) -> Result<Reply> {
            self.requests.push(url.to_string());
            if url.path() == "/sitemap.xml" {
                return Ok(Reply {
                    url: url.clone(),
                    body: b"<urlset/>".to_vec(),
                });
            }
            let (final_url, body) = self
                .routes
                .get(url.path())
                .ok_or_else(|| fail("HTTP 404"))?;
            Ok(Reply {
                url: Url::parse(final_url).unwrap(),
                body: body.clone(),
            })
        }
    }
    #[test]
    fn final_fetched_url_is_the_relative_discovery_base_and_bare_www_is_not_a_local_route() {
        let mut fetch = Offline { routes: BTreeMap::from([
            ("/start".into(), ("https://routes.example.org/catalog/nested/".into(), b"<a href='detail'>Property</a><a href='../next'>Next</a><a href='www.social.example/profile'>Bad social</a><a href='  WWW.social.example/another'>Also bad</a>".to_vec())),
            ("/catalog/nested/detail".into(), ("https://routes.example.org/catalog/nested/detail".into(), html_fixture("en", "ROUTE-1", "Price", "EUR 100").into_bytes())),
            ("/catalog/next".into(), ("https://routes.example.org/catalog/next".into(), b"<p>End</p>".to_vec())),
        ]), requests: Vec::new() };
        let result = scan(
            &mut fetch,
            &Url::parse("https://routes.example.org/start").unwrap(),
            "en",
        )
        .unwrap();
        assert!(result.report.complete, "{:?}", result.report.errors);
        assert_eq!(result.listings.len(), 1);
        assert!(fetch
            .requests
            .contains(&"https://routes.example.org/catalog/nested/detail".into()));
        assert!(fetch
            .requests
            .contains(&"https://routes.example.org/catalog/next".into()));
        assert!(fetch.requests.iter().all(|u| !u.contains("social")));
    }
    #[test]
    fn overview_renditions_require_the_exact_cover_and_the_same_property_and_keep_url_signatures() {
        let detail = r#"<html lang="en"><script type="application/ld+json">{"@type":"RealEstateListing","identifier":"COVER-1","image":["/media/first.jpg?token=original","/media/second.jpg"],"itemOffered":{"@type":"House"}}</script><div class="gallery"><a href="/movie.mp4">Video</a><a data-type="video" href="/video-player">Video</a><img src="/media/first.jpg?token=original"/></div></html>"#;
        let overview = br#"<main><a href="/other"><img data-full="/media/first.jpg?token=original" src="/wrong-property.webp"/></a>
          <a href="/detail"><picture><source srcset="/thumbs/first.webp?token=exact 320w, /thumbs/first-large.webp?token=large 900w"/><img data-full="/media/first.jpg?token=original" src="/fallback.webp"/></picture></a>
          <a href="/detail"><img data-full="/media/first.jpg?token=different" src="/wrong-photo.webp"/></a></main>"#;
        let mut fetch = Offline {
            routes: BTreeMap::from([
                (
                    "/".into(),
                    ("https://photos.example.org/".into(), overview.to_vec()),
                ),
                (
                    "/detail".into(),
                    (
                        "https://photos.example.org/detail".into(),
                        detail.as_bytes().to_vec(),
                    ),
                ),
                (
                    "/other".into(),
                    (
                        "https://photos.example.org/other".into(),
                        b"<p>No listing</p>".to_vec(),
                    ),
                ),
            ]),
            requests: Vec::new(),
        };
        let result = scan(
            &mut fetch,
            &Url::parse("https://photos.example.org/").unwrap(),
            "en",
        )
        .unwrap();
        let listing = &result.listings[0];
        assert_eq!(
            listing.images,
            [
                "https://photos.example.org/media/first.jpg?token=original",
                "https://photos.example.org/media/second.jpg"
            ]
        );
        assert_eq!(
            result.preview_sources,
            BTreeMap::from([(
                "https://photos.example.org/media/first.jpg?token=original".into(),
                "https://photos.example.org/thumbs/first.webp?token=exact".into()
            )])
        );
        assert!(fetch
            .requests
            .iter()
            .all(|u| !u.contains("/media/") && !u.contains("/thumbs/")));
        assert_eq!(result.evidence.len(), 1);
        assert!(result.evidence.contains_key(&listing.id));
        let expected_old = format!(
            "web-{}",
            &hash(b"https://photos.example.org:https://photos.example.org/detail")[..32]
        );
        assert_eq!(result.source_aliases[&listing.id], vec![expected_old]);
        assert_eq!(
            listing.id,
            format!("web-{}", &hash(b"https://photos.example.org:COVER-1")[..32])
        );
    }
    #[test]
    fn reference_aliases_include_requested_final_and_language_variant_url_hashes() {
        let primary = html_fixture("en", "SHARED", "Price", "EUR 100")
            .replace("<head>", "<head><link rel='alternate' href='/fr/home'/>");
        let mut fetch = Offline {
            routes: BTreeMap::from([
                (
                    "/old-home".into(),
                    (
                        "https://aliases.example.org/en/home".into(),
                        primary.into_bytes(),
                    ),
                ),
                (
                    "/fr/home".into(),
                    (
                        "https://aliases.example.org/fr/home".into(),
                        html_fixture("fr", "SHARED", "Prix", "EUR 100").into_bytes(),
                    ),
                ),
            ]),
            requests: Vec::new(),
        };
        let result = scan(
            &mut fetch,
            &Url::parse("https://aliases.example.org/old-home").unwrap(),
            "en",
        )
        .unwrap();
        assert_eq!(result.listings.len(), 1);
        let listing = &result.listings[0];
        let aliases = &result.source_aliases[&listing.id];
        for path in ["/old-home", "/en/home", "/fr/home"] {
            let expected = format!(
                "web-{}",
                &hash(
                    format!("https://aliases.example.org:https://aliases.example.org{path}")
                        .as_bytes()
                )[..32]
            );
            assert!(aliases.contains(&expected), "{path}");
        }
        assert_eq!(aliases.len(), 3);
        assert_eq!(result.translations[&listing.id].len(), 1);
        assert!(result.evidence[&listing.id].len() <= MAX_EVIDENCE);
    }
    #[test]
    fn detail_lazy_responsive_renditions_do_not_reorder_the_established_cover() {
        let html = br#"<script type="application/ld+json">{"@type":"RealEstateListing","image":["/first.jpg","/second.jpg"]}</script>
          <div class="gallery"><a href="/first.jpg"><img loading="lazy" data-src="/first-small.webp" src="data:image/gif;base64,blank"/></a><a href="/second.jpg"><img src="/second-small.webp"/></a><a href="/tour.webm">Tour</a></div>"#;
        let parsed = page(
            html,
            &Url::parse("https://lazy.example.org/detail").unwrap(),
            "en",
        )
        .unwrap();
        assert_eq!(
            parsed.listing.unwrap().images[0],
            "https://lazy.example.org/first.jpg"
        );
        assert!(parsed.previews.contains(&(
            "https://lazy.example.org/detail".into(),
            "https://lazy.example.org/first.jpg".into(),
            "https://lazy.example.org/first-small.webp".into()
        )));
    }
    #[test]
    fn lazy_placeholders_are_not_renditions_and_responsive_width_order_is_not_assumed() {
        let html = br#"<main><a href="/home"><img data-lazy-src="/original.jpg" src="/placeholder.svg"/></a>
          <a href="/home"><img src="/cover.jpg" srcset="/cover.jpg 1600w, /cover-small.webp 320w"/></a>
          <a href="/home"><img data-full="/lazy-cover.jpg" data-lazy-src="/lazy-small.webp" src="/another-placeholder.svg"/></a></main>"#;
        let url = Url::parse("https://responsive.example.org/overview").unwrap();
        let parsed = page(html, &url, "en").unwrap();
        assert!(parsed
            .previews
            .iter()
            .all(|(_, _, rendition)| !rendition.contains("placeholder")));
        for (original, rendition) in [
            ("cover.jpg", "cover-small.webp"),
            ("lazy-cover.jpg", "lazy-small.webp"),
        ] {
            assert!(parsed.previews.contains(&(
                "https://responsive.example.org/home".into(),
                format!("https://responsive.example.org/{original}"),
                format!("https://responsive.example.org/{rendition}")
            )));
        }
    }
    #[test]
    fn linked_quantities_single_offer_arrays_and_explicit_recurrence_codes_need_no_llm() {
        let html = br##"<html lang="nl"><script type="application/ld+json">{"@graph":[
          {"@type":"Product","sku":"QV-1","offers":[{"@type":"Offer","price":1250,"priceCurrency":"EUR","businessFunction":"LeaseOut","priceSpecification":{"unitCode":"MON"},"itemOffered":{"@id":"#home"}}]},
          {"@id":"#home","@type":"House","numberOfBedrooms":{"@id":"#bedrooms"}},
          {"@id":"#bedrooms","@type":"QuantitativeValue","value":3}
        ]}</script></html>"##;
        let listing = page(
            html,
            &Url::parse("https://quantities.example.org/home").unwrap(),
            "nl",
        )
        .unwrap()
        .listing
        .unwrap();
        assert_eq!(listing.reference.as_deref(), Some("QV-1"));
        assert_eq!(listing.facts["bedrooms"].scalar(), Some("3"));
        assert_eq!(listing.price.unwrap().frequency.as_deref(), Some("month"));
        for text in [
            "EUR 1200 /mortgage estimate",
            "EUR 1200 showroom",
            "EUR 1200 Montag",
        ] {
            let mut listing = Listing {
                language: "en".into(),
                ..Listing::default()
            };
            price(&mut listing, text, None, None);
            assert_eq!(listing.price.unwrap().frequency, None, "{text}");
        }
    }
    #[test]
    fn graph_resolution_depth_budget_and_duplicate_identical_definitions_are_bounded() {
        let url = Url::parse("https://bounded.example/property").unwrap();
        let mut definitions =
            vec![serde_json::json!({"@type":"RealEstateListing","mainEntity":{"@id":"#0"}})];
        for i in 0..MAX_GRAPH_DEPTH + 3 {
            definitions.push(serde_json::json!({"@id":format!("#{i}"),"mainEntity":{"@id":format!("#{}", i + 1)}}));
        }
        let html = format!(
            "<script type='application/ld+json'>{}</script>",
            serde_json::json!({"@graph": definitions})
        );
        let parsed = page(html.as_bytes(), &url, "en").unwrap();
        assert!(parsed.issue.is_some());
        assert!(parsed
            .listing
            .unwrap()
            .warnings
            .iter()
            .any(|w| w.contains("resolution limit")));
        let html = br##"<script type="application/ld+json">{"@graph":[{"@type":"RealEstateListing","about":{"@id":"#home"}},{"@id":"#home","@type":"House","numberOfBedrooms":2},{"@id":"#home","@type":"House","numberOfBedrooms":2}]}</script>"##;
        let parsed = page(html, &url, "en").unwrap();
        assert!(parsed.issue.is_none());
        assert_eq!(
            parsed.listing.unwrap().facts["bedrooms"].scalar(),
            Some("2")
        );
    }
    struct Mock(BTreeMap<String, Vec<u8>>);
    impl Fetch for Mock {
        fn get(&mut self, u: &Url, _: usize) -> Result<Reply> {
            self.0
                .get(u.path())
                .cloned()
                .map(|body| Reply {
                    url: u.clone(),
                    body,
                })
                .ok_or_else(|| fail("HTTP 404"))
        }
        fn robots(&mut self, _: &Url) -> Result<String> {
            Ok("Sitemap: https://agency.be/root.xml".into())
        }
    }
    #[test]
    fn nested_namespaced_gz_sitemaps_and_partial_errors() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(br#"<s:urlset xmlns:s="urn:sm" xmlns:xhtml="http://www.w3.org/1999/xhtml"><s:url><s:loc>https://agency.be/a</s:loc><xhtml:link rel="alternate" hreflang="fr" href="https://agency.be/fr/a"/></s:url></s:urlset>"#).unwrap();
        let mut fetch = Mock(BTreeMap::from([
            ("/root.xml".into(), br#"<sitemapindex><sitemap><loc>https://agency.be/nested.xml.gz</loc></sitemap></sitemapindex>"#.to_vec()),
            ("/nested.xml.gz".into(), gz.finish().unwrap()),
            ("/".into(), b"<html><body>Home</body></html>".to_vec()),
            ("/a".into(), html_fixture("nl", "REF", "Prijs", "EUR 1.250,50").into_bytes()),
        ]));
        let scan = scan(&mut fetch, &Url::parse("https://agency.be/").unwrap(), "nl").unwrap();
        assert_eq!(scan.report.pages_discovered, 3);
        assert_eq!(scan.report.pages_scanned, 3);
        assert!(!scan.report.complete);
        assert_eq!(scan.listings[0].price.as_ref().unwrap().amount, "1250.5");
    }
    fn html_fixture(lang: &str, reference: &str, label: &str, price: &str) -> String {
        format!("<html lang='{lang}'><head><meta property='og:title' content='House for sale'/></head><body><dl><dt>Reference</dt><dd>{reference}</dd><dt>{label}</dt><dd>{price}</dd><dt>Bedrooms</dt><dd>3</dd></dl><div class='listing-description'>Full description</div><div class='gallery'><img src='/1.jpg'/><img src='https://cdn.agency.be/2.webp'/></div></body></html>")
    }
    #[test]
    fn progress_precedes_fetches_tracks_dynamic_discovery_and_counts_only_merged_listings() {
        use std::{cell::RefCell, rc::Rc};
        struct CheckedFetch {
            inner: Mock,
            updates: Rc<RefCell<Vec<ScanProgress>>>,
        }
        impl Fetch for CheckedFetch {
            fn robots(&mut self, url: &Url) -> Result<String> {
                assert_eq!(
                    self.updates.borrow().last().unwrap().phase,
                    ScanPhase::Robots
                );
                self.inner.robots(url)
            }
            fn get(&mut self, url: &Url, limit: usize) -> Result<Reply> {
                let updates = self.updates.borrow();
                let before = updates.last().unwrap();
                assert_eq!(
                    before.current_url.as_deref(),
                    Some(format!("https://agency.be{}", url.path()).as_str())
                );
                assert_eq!(
                    before.phase,
                    if url.path().ends_with(".xml") {
                        ScanPhase::Sitemap
                    } else {
                        ScanPhase::Page
                    }
                );
                self.inner.get(url, limit)
            }
        }
        let updates = Rc::new(RefCell::new(Vec::new()));
        let mut fetch = CheckedFetch {
            inner: Mock(BTreeMap::from([
                ("/root.xml".into(), br#"<sitemapindex><sitemap><loc>https://agency.be/nested.xml?token=nsec1SITEMAP</loc></sitemap></sitemapindex>"#.to_vec()),
                ("/nested.xml".into(), br#"<urlset><url><loc>https://agency.be/a?token=nsec1PAGE</loc></url><url><loc>https://agency.be/fr/a</loc></url></urlset>"#.to_vec()),
                ("/".into(), b"<html><a href='/b?token=nsec1LINK'>Next listing</a></html>".to_vec()),
                ("/a".into(), html_fixture("nl", "REF", "Prijs", "EUR 100").into_bytes()),
                ("/fr/a".into(), html_fixture("fr", "REF", "Prix", "EUR 100").into_bytes()),
                ("/b".into(), html_fixture("nl", "OTHER", "Prijs", "EUR 200").into_bytes()),
            ])),
            updates: updates.clone(),
        };
        let mut progress = ScanProgress::default();
        let result = scan_with_progress(
            &mut fetch,
            &Url::parse("https://agency.be/?token=nsec1SOURCE").unwrap(),
            "nl",
            &mut progress,
            &mut |p| updates.borrow_mut().push(p),
        )
        .unwrap();
        let updates = updates.borrow();
        let last = updates.last().unwrap();
        assert_eq!(
            (
                last.sitemaps_read,
                last.pages_discovered,
                last.pages_scanned,
                last.listing_pages,
                last.unique_listings,
                last.errors
            ),
            (2, 4, 4, 3, 2, 0)
        );
        assert_eq!(last.complete, Some(true));
        assert_eq!(result.listings.len(), 2);
        assert_eq!(result.translations.len(), 1);
        assert!(updates.iter().any(|p| p.phase == ScanPhase::Page
            && p.pages_discovered == 3
            && p.pages_scanned == 0));
        assert!(updates.iter().any(|p| p.phase == ScanPhase::Page
            && p.pages_discovered == 4
            && p.pages_scanned == 1));
        assert!(updates
            .iter()
            .any(|p| p.listing_pages == 3 && p.unique_listings == 0));
        for pair in updates.windows(2) {
            assert!(pair[0].sitemaps_read <= pair[1].sitemaps_read);
            assert!(pair[0].pages_discovered <= pair[1].pages_discovered);
            assert!(pair[0].pages_scanned <= pair[1].pages_scanned);
        }
        assert!(!serde_json::to_string(&*updates).unwrap().contains("nsec"));
    }
    #[test]
    fn progress_reports_malformed_received_sitemaps_and_source_errors_without_raw_error_text() {
        struct UntrustedErrors(Mock);
        impl Fetch for UntrustedErrors {
            fn robots(&mut self, url: &Url) -> Result<String> {
                self.0.robots(url)
            }
            fn get(&mut self, url: &Url, limit: usize) -> Result<Reply> {
                if url.path() == "/missing" {
                    return Err(fail("HTTP failed https://user:password@agency.be/missing?secret=nsec1ERROR#private <html>raw description</html>"));
                }
                self.0.get(url, limit)
            }
        }
        let mut fetch = UntrustedErrors(Mock(BTreeMap::from([
            ("/root.xml".into(), b"<html>not a sitemap</html>".to_vec()),
            (
                "/".into(),
                b"<html><a href='/missing?secret=nsec1URL'>Missing</a></html>".to_vec(),
            ),
        ])));
        let mut progress = ScanProgress::default();
        let mut updates = Vec::new();
        let result = scan_with_progress(
            &mut fetch,
            &Url::parse("https://agency.be/").unwrap(),
            "nl",
            &mut progress,
            &mut |p| updates.push(p),
        )
        .unwrap();
        assert!(!result.report.complete);
        let last = updates.last().unwrap();
        assert_eq!(
            (
                last.sitemaps_read,
                last.pages_discovered,
                last.pages_scanned,
                last.listing_pages,
                last.unique_listings,
                last.errors
            ),
            (1, 2, 2, 0, 0, 4)
        );
        assert_eq!(last.complete, Some(false));
        for count in 1..=4 {
            assert!(updates
                .iter()
                .any(|p| p.errors == count && p.last_error.is_some()));
        }
        assert!(updates
            .iter()
            .all(|p| !matches!(p.phase, ScanPhase::Complete | ScanPhase::Failed)));
        let json = serde_json::to_string(&updates).unwrap();
        for secret in [
            "user",
            "password",
            "secret",
            "nsec",
            "<html>",
            "raw description",
        ] {
            assert!(!json.contains(secret));
        }
    }
    #[test]
    fn robots_failure_emits_the_actual_partial_snapshot_without_attempting_pages() {
        struct Refused;
        impl Fetch for Refused {
            fn robots(&mut self, _: &Url) -> Result<String> {
                Err(fail("nsec1PRIVATE robots denied"))
            }
            fn get(&mut self, _: &Url, _: usize) -> Result<Reply> {
                panic!("Robots failure must stop source reads")
            }
        }
        let mut progress = ScanProgress::default();
        let mut updates = Vec::new();
        let result = scan_with_progress(
            &mut Refused,
            &Url::parse("https://agency.be/").unwrap(),
            "nl",
            &mut progress,
            &mut |p| updates.push(p),
        )
        .unwrap();
        assert!(!result.report.complete);
        assert_eq!(updates.len(), 2);
        assert_eq!(progress.pages_discovered, 1);
        assert_eq!(progress.pages_scanned, 0);
        assert_eq!(progress.sitemaps_read, 0);
        assert_eq!(progress.errors, 1);
        assert_eq!(progress.complete, Some(false));
        assert!(progress.last_error.is_some());
        assert!(!serde_json::to_string(&updates).unwrap().contains("nsec"));
    }
    #[test]
    fn twelve_localized_jsonld_and_html_fixtures() {
        let url = Url::parse("https://agency.be/listing").unwrap();
        for (lang, label, amount) in [
            ("nl", "Prijs", "EUR 250.000,25"),
            ("fr", "Prix", "250 000,25 €"),
            ("de", "Preis", "250.000,25 EUR"),
            ("en", "Price", "EUR 250,000.25"),
        ] {
            let html = html_fixture(lang, "REF-1", label, amount);
            let listing = page(html.as_bytes(), &url, lang).unwrap().listing.unwrap();
            assert_eq!(listing.price.as_ref().unwrap().amount, "250000.25");
            assert_eq!(listing.images.len(), 2);
            assert_eq!(listing.description, "Full description");
            for kind in ["RealEstateListing", "Product"] {
                let html = format!(
                    r#"<html lang="{lang}"><script type="application/ld+json">{{"@type":"{kind}","name":"House","sku":"REF-1","description":"Description","image":["/1.jpg","/2.webp"],"offers":{{"@type":"Offer","price":"250000.25","priceCurrency":"EUR","businessFunction":"Sell"}},"itemOffered":{{"@type":"House","numberOfBedrooms":3,"address":{{"addressCountry":"BE","addressLocality":"Gent"}}}}}}</script></html>"#
                );
                let listing = page(html.as_bytes(), &url, lang).unwrap().listing.unwrap();
                assert_eq!(listing.price.unwrap().amount, "250000.25");
                assert_eq!(listing.images.len(), 2);
                assert_eq!(listing.facts["category"].scalar(), Some("residential"));
            }
        }
    }
    #[test]
    fn localized_jsonld_price_strings_keep_their_explicit_language_and_currency() {
        let url = Url::parse("https://agency.be/listing").unwrap();
        for (lang, amount) in [
            ("nl", "250.000,25"),
            ("fr", "250 000,25"),
            ("de", "250.000,25"),
            ("en", "250,000.25"),
        ] {
            let html = format!(
                r#"<html lang="{lang}"><script type="application/ld+json">{{"@type":"RealEstateListing","name":"House","offers":{{"price":"{amount}","priceCurrency":"EUR"}},"itemOffered":{{"@type":"House"}}}}</script></html>"#
            );
            let listing = page(html.as_bytes(), &url, "en").unwrap().listing.unwrap();
            assert_eq!(listing.price.as_ref().unwrap().amount, "250000.25");
            assert_eq!(listing.price.as_ref().unwrap().currency, "EUR");
            assert_eq!(listing.language, lang);
            assert_eq!(listing.facts["category"].scalar(), Some("residential"));
            assert_eq!(listing.facts["subtype"].scalar(), Some("house"));
        }
    }
    #[test]
    fn unknown_price_currency_language_summary_and_status_stay_missing() {
        let url = Url::parse("https://agency.be/for-sale/house").unwrap();
        let html = br#"<html><script type="application/ld+json">{"@type":"RealEstateListing","name":"House for sale","description":"Body","offers":{"price":"250000"},"itemOffered":{"@type":"House"}}</script></html>"#;
        let listing = page(html, &url, "nl").unwrap().listing.unwrap();
        assert!(listing.language.is_empty());
        assert!(listing.summary.is_none() && listing.status.is_none() && listing.price.is_none());
        assert!(!listing.facts.contains_key("transaction"));
        assert!(!listing.facts.contains_key("price_mode"));
        assert!(!listing.facts.contains_key("availability"));
        assert!(!listing.facts.contains_key("has_building"));
        assert!(listing
            .warnings
            .iter()
            .any(|w| w.starts_with("Price currency needs review")));
        assert!(listing
            .warnings
            .iter()
            .any(|w| w.starts_with("Inferred transaction")));
    }
    #[test]
    fn existing_building_requires_an_explicit_source_answer_not_a_property_type_guess() {
        let url = Url::parse("https://agency.be/listing").unwrap();
        for answer in [true, false] {
            let html = format!(
                r#"<html><script type="application/ld+json">{{"@type":"RealEstateListing","name":"House","itemOffered":{{"@type":"House","hasBuilding":{answer}}}}}</script></html>"#
            );
            let listing = page(html.as_bytes(), &url, "en").unwrap().listing.unwrap();
            assert_eq!(
                listing.facts["has_building"].scalar(),
                Some(if answer { "true" } else { "false" })
            );
        }
        for (caption, answer, expected) in [
            ("Bestaand gebouw", "Ja", "true"),
            ("Bâtiment existant", "Non", "false"),
            ("Bestehendes Gebäude", "Nein", "false"),
        ] {
            let mut listing = Listing::default();
            label(&mut listing, caption, answer);
            assert_eq!(listing.facts["has_building"].scalar(), Some(expected));
        }
    }

    #[test]
    fn explicit_public_summary_and_availability_match_web_statuses_without_deletion() {
        let url = Url::parse("https://agency.be/listing").unwrap();
        for (availability, status) in [
            ("available", "active"),
            ("under-offer", "active"),
            ("reserved", "active"),
            ("sold", "sold"),
            ("let", "rented"),
            ("withdrawn", "withdrawn"),
        ] {
            let html = format!(
                r#"<html lang="en"><script type="application/ld+json">{{"@type":"RealEstateListing","summary":"Explicit short summary","description":"Different complete description","availability":"{availability}","itemOffered":{{"@type":"House"}}}}</script></html>"#
            );
            let listing = page(html.as_bytes(), &url, "en").unwrap().listing.unwrap();
            assert_eq!(listing.summary.as_deref(), Some("Explicit short summary"));
            assert_eq!(listing.description, "Different complete description");
            assert_eq!(listing.status.as_deref(), Some(status));
            assert_eq!(listing.facts["availability"].scalar(), Some(availability));
            assert!(!listing
                .warnings
                .iter()
                .any(|w| w.contains("not currently offered")));
        }
        for (label, text, availability, status) in [
            ("Status", "Verkocht", "sold", "sold"),
            ("Disponibilité", "Loué", "let", "rented"),
            ("Verfügbarkeit", "Reserviert", "reserved", "active"),
        ] {
            let html = format!("<html lang='nl'><dl><dt>Reference</dt><dd>REF</dd><dt>{label}</dt><dd>{text}</dd><dt>Summary</dt><dd>Explicit summary</dd></dl></html>");
            let listing = page(html.as_bytes(), &url, "en").unwrap().listing.unwrap();
            assert_eq!(listing.facts["availability"].scalar(), Some(availability));
            assert_eq!(listing.status.as_deref(), Some(status));
            assert_eq!(listing.summary.as_deref(), Some("Explicit summary"));
        }
    }
    #[test]
    fn no_entities_truncated_or_zip_bombs() {
        assert_eq!(
            sitemap(br#"<urlset><url><loc>https://agency.be/a?x=1&amp;y=2</loc></url></urlset>"#)
                .unwrap()
                .pages,
            vec!["https://agency.be/a?x=1&y=2"]
        );
        assert!(sitemap(b"<urlset/>").unwrap().pages.is_empty());
        assert!(
            sitemap(br#"<!DOCTYPE x [<!ENTITY x SYSTEM "file:///etc/passwd">]><urlset/>"#).is_err()
        );
        assert!(sitemap(b"<urlset><url>").is_err());
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&vec![b'a'; BODY_LIMIT + 1]).unwrap();
        assert!(sitemap(&gz.finish().unwrap()).is_err());
    }
    #[test]
    fn duplicate_reference_held_not_merged_by_address() {
        let url = Url::parse("https://agency.be/a").unwrap();
        let listing = page(
            html_fixture("en", "same", "Price", "EUR 100").as_bytes(),
            &url,
            "en",
        )
        .unwrap()
        .listing
        .unwrap();
        let mut scan = Scan::default();
        merge(vec![listing.clone(), listing], "en", &mut scan);
        assert_eq!(scan.listings.len(), 1);
        assert!(scan.listings[0]
            .warnings
            .iter()
            .any(|s| s.contains("duplicate")));
    }
    #[test]
    fn rental_period_separate_charges_and_offer_with_house() {
        let html = br#"<html lang="en"><script type="application/ld+json">{"@type":"Offer","name":"Home for rent","description":"All description text","price":"1200.05","priceCurrency":"EUR","businessFunction":"LeaseOut","priceSpecification":{"unitText":"month"},"itemOffered":{"@type":"House","identifier":"REF-1","image":["/1.jpg","/2.png"],"numberOfBathroomsTotal":2}}</script><dl><dt>Charges</dt><dd>EUR 150 / month, separate from base rent</dd><dt>Year built</dt><dd>2001</dd><dt>EPC score</dt><dd>123.5 kWh/m2</dd></dl></html>"#;
        let listing = page(html, &Url::parse("https://agency.be/a").unwrap(), "en")
            .unwrap()
            .listing
            .unwrap();
        assert_eq!(listing.price.as_ref().unwrap().amount, "1200.05");
        assert_eq!(
            listing.price.as_ref().unwrap().frequency.as_deref(),
            Some("month")
        );
        assert_eq!(listing.facts["transaction"].scalar(), Some("rent"));
        assert_eq!(listing.facts["construction_year"].scalar(), Some("2001"));
        assert_eq!(listing.facts["energy_score"].scalar(), Some("123.5"));
        assert!(listing.facts["charges_description"]
            .scalar()
            .unwrap()
            .contains("150"));
        assert_eq!(listing.images.len(), 2);
    }
    #[test]
    fn area_rates_are_not_invented_as_total_prices_and_indexes_discover_details() {
        let mut listing = Listing {
            language: "en".into(),
            ..Default::default()
        };
        price(&mut listing, "EUR 10/m2/month", None, None);
        assert!(listing.price.is_none());
        assert!(listing.warnings.iter().any(|w| w.contains("area rate")));
        let html = br#"<html><script type="application/ld+json">[{"@type":"RealEstateListing","url":"https://agency.be/a","name":"A"},{"@type":"RealEstateListing","url":"https://agency.be/b","name":"B"}]</script><a rel="next" href="/index?page=2">Next</a></html>"#;
        let ParsedPage { listing, links, .. } =
            page(html, &Url::parse("https://agency.be/index").unwrap(), "en").unwrap();
        assert!(listing.is_none());
        assert!(links.contains(&"https://agency.be/a".into()));
        assert!(links.contains(&"https://agency.be/b".into()));
        assert!(links.contains(&"/index?page=2".into()));
    }
    #[test]
    fn optional_missing_sitemaps_do_not_hide_complete_nested_page_counts() {
        let mut fetch = Mock(BTreeMap::from([
            ("/root.xml".into(), br#"<sitemapindex><sitemap><loc>https://agency.be/one.xml</loc></sitemap><sitemap><loc>https://agency.be/two.xml</loc></sitemap></sitemapindex>"#.to_vec()),
            ("/one.xml".into(), br#"<urlset><url><loc>https://agency.be/listing</loc></url><url><loc>https://agency.be/about</loc></url></urlset>"#.to_vec()),
            ("/two.xml".into(), br#"<urlset><url><loc>https://agency.be/contact</loc></url><url><loc>https://agency.be/terms</loc></url></urlset>"#.to_vec()),
            ("/".into(), b"<html><body>Static home</body></html>".to_vec()),
            ("/listing".into(), html_fixture("en", "REF", "Price", "EUR 100").into_bytes()),
            ("/about".into(), b"<html><body>About this agency</body></html>".to_vec()),
            ("/contact".into(), b"<html><body>Agency contact</body></html>".to_vec()),
            ("/terms".into(), b"<html><body>Agency terms</body></html>".to_vec()),
        ]));
        let result = scan(&mut fetch, &Url::parse("https://agency.be/").unwrap(), "en").unwrap();
        assert!(result.report.complete);
        assert_eq!(result.report.pages_discovered, 5);
        assert_eq!(result.report.pages_scanned, 5);
        assert_eq!(result.report.listing_pages, 1);
        assert!(result.report.errors.is_empty());
    }
    #[test]
    fn mixed_static_and_javascript_pages_cannot_claim_a_complete_inventory() {
        for shell in [
            "<html><body><div id='app'></div><script src='/app.js'></script></body></html>",
            "<html><body><div id='root'>Loading...</div><script type='module'>load()</script></body></html>",
            "<html><body><noscript>Enable JavaScript to view properties</noscript></body></html>",
        ] {
            let mut fetch = Mock(BTreeMap::from([
                ("/root.xml".into(), br#"<urlset><url><loc>https://agency.be/listing</loc></url><url><loc>https://agency.be/hidden</loc></url></urlset>"#.to_vec()),
                ("/".into(), b"<html><body>Home</body></html>".to_vec()),
                ("/listing".into(), html_fixture("en", "REF", "Price", "EUR 100").into_bytes()),
                ("/hidden".into(), shell.as_bytes().to_vec()),
            ]));
            let result = scan(&mut fetch, &Url::parse("https://agency.be/").unwrap(), "en").unwrap();
            assert!(!result.report.complete); assert_eq!(result.report.pages_discovered, 3); assert_eq!(result.report.pages_scanned, 3); assert_eq!(result.report.listing_pages, 1);
            assert!(result.report.errors.iter().any(|e| e.url.ends_with("/hidden") && e.message.contains("JavaScript")));
        }
    }
    #[test]
    fn unresolved_javascript_pages_keep_their_static_discovery_links() {
        let mut fetch = Mock(BTreeMap::from([
            ("/root.xml".into(), br#"<urlset><url><loc>https://agency.be/dynamic</loc></url></urlset>"#.to_vec()),
            ("/".into(), b"<html><body>Home</body></html>".to_vec()),
            ("/dynamic".into(), b"<html><body><div id='app'></div><script src='/app.js'></script><a href='/listing'>Static listing link</a></body></html>".to_vec()),
            ("/listing".into(), html_fixture("en", "REF", "Price", "EUR 100").into_bytes()),
        ]));
        let result = scan(&mut fetch, &Url::parse("https://agency.be/").unwrap(), "en").unwrap();
        assert!(!result.report.complete);
        assert_eq!(result.report.pages_discovered, 3);
        assert_eq!(result.report.pages_scanned, 3);
        assert_eq!(result.report.listing_pages, 1);
        assert_eq!(result.listings[0].reference.as_deref(), Some("REF"));
        assert!(result
            .report
            .errors
            .iter()
            .any(|e| e.url.ends_with("/dynamic") && e.message.contains("JavaScript")));
    }
    #[test]
    fn explicit_gallery_order_precedes_an_additional_og_cover_and_duplicate_photos_survive() {
        let html = html_fixture("en", "REF", "Price", "EUR 100").replace(
            "<head>",
            "<head><meta property='og:image' content='/cover.jpg'/>",
        );
        let url = Url::parse("https://agency.be/listing").unwrap();
        let listing = page(html.as_bytes(), &url, "en").unwrap().listing.unwrap();
        assert_eq!(
            listing.images,
            [
                "https://agency.be/1.jpg",
                "https://cdn.agency.be/2.webp",
                "https://agency.be/cover.jpg"
            ]
        );
        let mut duplicate = listing.clone();
        duplicate.images = vec!["https://agency.be/extra.jpg".into()];
        let mut result = Scan::default();
        merge(vec![listing, duplicate], "en", &mut result);
        assert!(result.listings[0]
            .warnings
            .iter()
            .any(|w| w.contains("duplicate")));
        assert!(result.listings[0]
            .images
            .contains(&"https://agency.be/extra.jpg".into()));
    }
    #[test]
    fn sitemap_depth_and_roots_are_bounded_and_page_limit_never_claims_completion() {
        assert!(sitemap(b"<urlset/><urlset/>").is_err());
        let deep = format!(
            "<urlset>{}{}</urlset>",
            "<x>".repeat(128),
            "</x>".repeat(128)
        );
        assert!(sitemap(deep.as_bytes()).is_err());
        let entries = (0..MAX_PAGES)
            .map(|i| format!("<url><loc>https://agency.be/page-{i}</loc></url>"))
            .collect::<String>();
        let mut routes = BTreeMap::from([
            (
                "/root.xml".into(),
                format!(
                    "<urlset><url><loc>https://agency.be/listing</loc></url>{entries}</urlset>"
                )
                .into_bytes(),
            ),
            ("/".into(), b"<html><body>Home</body></html>".to_vec()),
            (
                "/listing".into(),
                html_fixture("en", "REF", "Price", "EUR 100").into_bytes(),
            ),
        ]);
        for i in 0..MAX_PAGES {
            routes.insert(
                format!("/page-{i}"),
                b"<html><body>Static information page</body></html>".to_vec(),
            );
        }
        let result = scan(
            &mut Mock(routes),
            &Url::parse("https://agency.be/").unwrap(),
            "en",
        )
        .unwrap();
        assert_eq!(result.report.pages_discovered, MAX_PAGES + 2);
        assert_eq!(result.report.pages_scanned, MAX_PAGES);
        assert!(!result.report.complete);
        assert!(result
            .report
            .errors
            .iter()
            .any(|e| e.message.contains("Page limit")));
    }
}
