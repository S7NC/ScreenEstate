use super::*;

#[test]
#[ignore = "Opt-in public HTTPS diagnostic: robots-aware GETs only, no application writes"]
fn live_demo_layout_extraction_read_only() {
    let source = Url::parse("https://demo.screenestate.com/").unwrap();
    let mut fetch = crate::net::Network::for_url(&source).unwrap();
    let home = fetch
        .get(&source, BODY_LIMIT)
        .expect("public homepage read");
    let overview = page(&home.body, &home.url, "en").unwrap();
    assert!(
        overview.listing.is_none(),
        "do not import an overview as a property"
    );
    assert!(overview
        .links
        .iter()
        .any(|link| link.contains("/properties/")));
    for (path, reference, transaction, amount, period) in [
        (
            "properties/the-art-of-coastal-living-camps-bay",
            "HVN-0001",
            "sale",
            "8950000",
            None,
        ),
        (
            "properties/sunlit-seaside-apartment-sea-point",
            "HVN-0002",
            "rent",
            "24500",
            Some("month"),
        ),
    ] {
        let url = source.join(path).unwrap();
        let reply = fetch.get(&url, BODY_LIMIT).expect("public detail read");
        let parsed = page(&reply.body, &reply.url, "en").unwrap();
        let listing = parsed.listing.expect("live static property must resolve");
        assert_eq!(listing.reference.as_deref(), Some(reference));
        assert_eq!(listing.facts["transaction"].scalar(), Some(transaction));
        let price = listing.price.as_ref().unwrap();
        assert_eq!(price.amount, amount);
        assert_eq!(price.currency, "EUR");
        assert_eq!(price.frequency.as_deref(), period);
        assert_eq!(listing.images.len(), 3);
        assert!(!listing.location.is_empty());
        assert!(!listing.description.is_empty());
        for excluded in ["HVN-0003", "HVN-0004", "Sarah Jacobs", "Monthly repayment"] {
            assert!(!parsed.evidence.contains(excluded), "{excluded}");
        }
        println!(
            "{}",
            serde_json::json!({"url": reply.url.as_str(), "reference": listing.reference,
            "price": listing.price, "images": listing.images.len(), "location": listing.location,
            "facts": listing.facts, "warnings": listing.warnings})
        );
    }
}

#[test]
fn equivalent_explicit_facts_survive_different_layouts_and_hosts() {
    for (listing_type, transaction, subtype, price_label, period) in [
        ("House for sale", "sale", "house", "Asking price", None),
        (
            "Apartment to rent",
            "rent",
            "apartment",
            "Monthly rental",
            Some("month"),
        ),
    ] {
        let layouts = [
            format!(
                r#"<main><header><h1>Courtyard home</h1><p>EUR 1250</p><p>{price_label}</p></header>
              <div class="copy offer-description prose"><p>A quiet courtyard home.</p></div>
              <p class="home-address muted">17 Courtyard Lane</p>
              <div class="home-gallery"><button><img src="/front.jpg"></button>
                <button><img src="/garden.jpg"></button></div></main>
              <aside><dl><dt>Property reference</dt><dd>COURT-17</dd>
                <dt>Listing type</dt><dd>{listing_type}</dd><dt>Bedrooms</dt><dd>3</dd>
                <dt>Bathrooms</dt><dd>2</dd><dt>Rooms</dt><dd>7</dd>
                <dt>Property area</dt><dd>125 m2</dd></dl></aside>"#
            ),
            format!(
                r#"<main><article><h1>Courtyard home</h1>
              <table><tr><th>Property reference</th><td>COURT-17</td></tr>
                <tr><th>Listing type</th><td>{listing_type}</td></tr>
                <tr><th>Bedrooms</th><td>3</td></tr><tr><th>Bathrooms</th><td>2</td></tr>
                <tr><th>Rooms</th><td>7</td></tr><tr><th>Property area</th><td>125 m2</td></tr></table>
              <header><p>EUR 1250</p><p>{price_label}</p></header>
              <section itemprop="description"><p>A quiet courtyard home.</p></section>
              <p itemprop="address">17 Courtyard Lane</p>
              <section aria-label="Property photographs"><button><img src="/front.jpg"></button>
                <button><img src="/garden.jpg"></button></section></article></main>"#
            ),
        ];
        for origin in [
            "https://courtyard.example.net",
            "https://independent.example.org",
        ] {
            for body in &layouts {
                let html = format!("<html lang='en'><body>{body}</body></html>");
                let parsed = page(
                    html.as_bytes(),
                    &Url::parse(&format!("{origin}/homes/17")).unwrap(),
                    "en",
                )
                .unwrap();
                let listing = parsed
                    .listing
                    .expect("explicit property facts establish a listing");
                assert_eq!(listing.reference.as_deref(), Some("COURT-17"));
                for (key, expected) in [
                    ("transaction", transaction),
                    ("category", "residential"),
                    ("subtype", subtype),
                    ("bedrooms", "3"),
                    ("bathrooms", "2"),
                    ("rooms", "7"),
                ] {
                    assert_eq!(
                        listing.facts[key].scalar(),
                        Some(expected),
                        "{origin}: {key}"
                    );
                }
                let price = listing
                    .price
                    .as_ref()
                    .expect("adjacent price label is explicit");
                assert_eq!(price.amount, "1250");
                assert_eq!(price.currency, "EUR");
                assert_eq!(price.frequency.as_deref(), period);
                assert_eq!(listing.description, "A quiet courtyard home.");
                assert_eq!(listing.location, "17 Courtyard Lane");
                assert_eq!(
                    listing.images,
                    vec![
                        format!("{origin}/front.jpg"),
                        format!("{origin}/garden.jpg")
                    ],
                    "{body}"
                );
                // Ambiguous area remains source evidence, not a guessed area definition.
                assert!(parsed.evidence.contains("Property area"));
                assert!(parsed.evidence.contains("125 m2"));
                for key in [
                    "living_area",
                    "plot_area",
                    "usable_area",
                    "gross_area",
                    "has_building",
                ] {
                    assert!(
                        !listing.facts.contains_key(key),
                        "ambiguous area supplied {key}"
                    );
                }
            }
        }
    }
}

#[test]
fn rental_transaction_alone_does_not_establish_a_monthly_price() {
    for price_label in ["Asking price", "Monthly rental"] {
        let html = format!(
            r#"<html lang="en"><main><header><h1>Courtyard apartment</h1>
          <p>EUR 1250</p><p>{price_label}</p></header>
          <dl><dt>Property reference</dt><dd>RENT-17</dd>
            <dt>Listing type</dt><dd>Apartment to rent</dd><dt>Rooms</dt><dd>4</dd></dl>
          </main></html>"#
        );
        let parsed = page(
            html.as_bytes(),
            &Url::parse("https://rental.example.org/home").unwrap(),
            "en",
        )
        .unwrap();
        let listing = parsed.listing.unwrap();
        assert_eq!(listing.facts["transaction"].scalar(), Some("rent"));
        let price = listing.price.unwrap();
        assert_eq!(price.amount, "1250");
        assert_eq!(price.currency, "EUR");
        assert_eq!(
            price.frequency.as_deref(),
            if price_label == "Monthly rental" {
                Some("month")
            } else {
                None
            }
        );
    }
}

#[test]
fn excluded_regions_and_hidden_descendants_never_supply_facts_evidence_or_photos() {
    let poison = r#"<dl><dt>Property reference</dt><dd>UNRELATED-99</dd>
      <dt>Listing type</dt><dd>Apartment to rent</dd><dt>Bedrooms</dt><dd>99</dd>
      <dt>Country</dt><dd>DE</dd><dt>Address</dt><dd>Unrelated office</dd>
      <dt>Asking price</dt><dd>EUR 999999</dd></dl>
      <p class="offer-description">UNRELATED-DESCRIPTION</p>
      <div class="home-gallery"><button><img src="/unrelated.jpg"></button></div>"#;
    for excluded in [
        format!(
            r#"<section itemscope itemtype="https://schema.org/RealEstateAgent">{poison}</section>"#
        ),
        format!(
            r#"<table><tr><th>Name</th><td>Unrelated agent</td></tr>
          <tr><th>E-mail</th><td>unrelated@example.org</td></tr>
          <tr><th>Office</th><td>{poison}</td></tr></table>"#
        ),
        format!(r#"<section aria-label="Similar properties">{poison}</section>"#),
        format!(r#"<form aria-label="Mortgage calculator">{poison}</form>"#),
        format!(r#"<section aria-label="Mortgage calculator">{poison}</section>"#),
        format!("<div hidden>{poison}</div>"),
        format!(r#"<div aria-hidden="true">{poison}</div>"#),
        r#"<button><span>Property reference: UNRELATED-99</span><span>Bedrooms: 99</span>
          <span class="home-gallery"><img src="/unrelated.jpg"></span></button>"#
            .into(),
    ] {
        let html = format!(
            r#"<html lang="en"><main><h1>Courtyard home</h1>
          <dl><dt>Property reference</dt><dd>SAFE-17</dd><dt>Bedrooms</dt>
            <dd>3<span hidden>99</span></dd></dl>
          <p class="home-address">17 Courtyard Lane<span aria-hidden="true">Unrelated office</span></p>
          <div class="offer-description"><p>A quiet courtyard home.
            <span hidden>UNRELATED-DESCRIPTION</span></p></div>
          <div class="home-gallery"><button><img src="/front.jpg"></button>
            <span hidden><button><img src="/unrelated.jpg"></button></span>
            <button aria-hidden="true"><img src="/unrelated.jpg"></button></div>
          {excluded}</main></html>"#
        );
        let parsed = page(
            html.as_bytes(),
            &Url::parse("https://scope.example.org/home").unwrap(),
            "en",
        )
        .unwrap();
        let listing = parsed
            .listing
            .expect("excluded references must not cause conflicts");
        assert_eq!(listing.reference.as_deref(), Some("SAFE-17"));
        assert_eq!(listing.facts["bedrooms"].scalar(), Some("3"));
        assert_eq!(listing.location, "17 Courtyard Lane");
        assert_eq!(listing.description, "A quiet courtyard home.");
        assert!(listing.price.is_none());
        for key in ["transaction", "category", "subtype", "country"] {
            assert!(!listing.facts.contains_key(key), "{key}: {excluded}");
        }
        assert_eq!(listing.images, vec!["https://scope.example.org/front.jpg"]);
        for marker in [
            "UNRELATED-99",
            "Unrelated office",
            "UNRELATED-DESCRIPTION",
            "Unrelated agent",
            "unrelated@example.org",
            "999999",
            "99",
            "DE",
        ] {
            assert!(!parsed.evidence.contains(marker), "{marker}: {excluded}");
            assert!(!listing
                .facts
                .values()
                .any(|fact| { fact.values().iter().any(|value| value.contains(marker)) }));
        }
    }
}

#[test]
fn arbitrary_sidebar_labels_are_not_property_facts() {
    let html = r#"<html lang="en"><body><main><h1>Courtyard home</h1>
      <dl><dt>Property reference</dt><dd>MAIN-17</dd><dt>Rooms</dt><dd>7</dd></dl></main>
      <aside><dl><dt>Address</dt><dd>Unrelated office</dd><dt>Country</dt><dd>DE</dd>
        <dt>Price</dt><dd>EUR 999999</dd><dt>Bedrooms</dt><dd>99</dd>
        <dt>Agent</dt><dd>Unrelated agent</dd></dl>
        <div class="home-gallery"><button><img src="/office.jpg"></button></div></aside>
      </body></html>"#;
    let parsed = page(
        html.as_bytes(),
        &Url::parse("https://sidebar.example.net/home").unwrap(),
        "en",
    )
    .unwrap();
    let listing = parsed.listing.unwrap();
    assert_eq!(listing.reference.as_deref(), Some("MAIN-17"));
    assert_eq!(listing.facts["rooms"].scalar(), Some("7"));
    assert!(listing.location.is_empty());
    assert!(listing.price.is_none());
    assert!(listing.images.is_empty());
    for key in ["country", "bedrooms", "agent"] {
        assert!(!listing.facts.contains_key(key));
    }
    for marker in ["Unrelated office", "Unrelated agent", "999999", "99", "DE"] {
        assert!(!parsed.evidence.contains(marker), "{marker}");
    }
}

#[test]
fn explicit_sidebar_references_share_the_main_property_conflict_check() {
    for reference in ["MAIN-17", "OTHER-99"] {
        let html = format!(
            r#"<html lang="en"><body><main><h1>Courtyard home</h1>
          <dl><dt>Property reference</dt><dd>MAIN-17</dd><dt>Rooms</dt><dd>7</dd></dl></main>
          <aside><dl><dt>Property reference</dt><dd>{reference}</dd>
            <dt>Listing type</dt><dd>House for sale</dd></dl></aside></body></html>"#
        );
        let parsed = page(
            html.as_bytes(),
            &Url::parse("https://references.example.net/home").unwrap(),
            "en",
        )
        .unwrap();
        if reference == "MAIN-17" {
            let listing = parsed
                .listing
                .expect("repeated reference is not a conflict");
            assert_eq!(listing.reference.as_deref(), Some("MAIN-17"));
            assert_eq!(listing.facts["transaction"].scalar(), Some("sale"));
        } else {
            assert!(
                parsed.listing.is_none(),
                "do not silently choose one explicit reference"
            );
            assert!(parsed
                .issue
                .unwrap()
                .contains("Conflicting public listing references"));
        }
    }
}

#[test]
fn sidebar_property_groups_support_tables_columns_and_inline_labels() {
    for fields in [
        "<table><tr><th>Property reference</th><td>OFFICE-17</td></tr><tr><th>Listing type</th><td>Office for sale</td></tr><tr><th>Rooms</th><td>7</td></tr></table>",
        "<section><div><span>Property reference</span><strong>OFFICE-17</strong></div><div><b>Listing type</b><span>Office for sale</span></div><div><span>Rooms</span><span>7</span></div></section>",
        "<div><p>Property reference: OFFICE-17</p><p>Listing type: Office for sale</p><p>Rooms: 7</p></div>",
    ] {
        let html = format!("<html lang='en'><main class='office-details'><h1>Office</h1></main><aside>{fields}</aside></html>");
        let parsed = page(html.as_bytes(), &Url::parse("https://offices.example.org/17").unwrap(), "en").unwrap();
        let listing = parsed.listing.expect(fields);
        assert_eq!(listing.reference.as_deref(), Some("OFFICE-17"));
        assert_eq!(listing.facts["rooms"].scalar(), Some("7"));
        assert_eq!(listing.facts["category"].scalar(), Some("commercial"));
        assert_eq!(listing.facts["transaction"].scalar(), Some("sale"));
    }
}

#[test]
fn hidden_references_and_recommendation_sidebars_do_not_authorize_property_fields() {
    for sidebar in [
        "<aside><h2>Similar properties</h2><dl><dt>Property reference</dt><dd>OTHER-99</dd><dt>Bedrooms</dt><dd>99</dd></dl></aside>",
        "<aside><dl><dt>Property reference</dt><dd><span hidden>OTHER-99</span></dd><dt>Bedrooms</dt><dd>99</dd></dl></aside>",
        "<aside><dl><dt>Property reference</dt><dd>OTHER-99</dd><dt>E-mail</dt><dd>agent@example.org</dd><dt>Bedrooms</dt><dd>99</dd></dl></aside>",
    ] {
        let html = format!("<main><p>Property reference: MAIN-17</p><p>Bedrooms: 3</p>{sidebar}</main>");
        let parsed = page(html.as_bytes(), &Url::parse("https://safe.example.org/17").unwrap(), "en").unwrap();
        let listing = parsed.listing.expect(sidebar);
        assert_eq!(listing.reference.as_deref(), Some("MAIN-17"));
        assert_eq!(listing.facts["bedrooms"].scalar(), Some("3"));
        assert!(!parsed.evidence.contains("OTHER-99"));
        assert!(!parsed.evidence.contains("agent@example.org"));
    }
}

#[test]
fn adjacent_price_captions_require_monetary_values_not_deposits_or_room_counts() {
    for (surrounding, expected) in [
        (
            "<p>EUR 1250</p><p>Monthly rental</p><p>3 bedrooms</p>",
            Some("1250"),
        ),
        (
            "<p>3 bedrooms</p><p>Monthly rental</p><p>EUR 1250</p>",
            Some("1250"),
        ),
        ("<p>EUR&#160;1250</p><p>Monthly rental</p>", Some("1250")),
        ("<p>Monthly rental</p><p>Deposit EUR 2500</p>", None),
        ("<p>EUR 1250</p><p>Asking price</p><p>EUR 2500</p>", None),
    ] {
        let html = format!("<html lang='en'><main><h1>Home</h1><p>Reference: PRICE-17</p><p>Bedrooms: 3</p><header>{surrounding}</header></main></html>");
        let parsed = page(
            html.as_bytes(),
            &Url::parse("https://price.example.org/home").unwrap(),
            "en",
        )
        .unwrap();
        let listing = parsed.listing.unwrap();
        assert_eq!(
            listing.price.as_ref().map(|price| price.amount.as_str()),
            expected,
            "{surrounding}"
        );
        if expected.is_some() {
            assert_eq!(listing.price.unwrap().frequency.as_deref(), Some("month"));
        }
    }
}

#[test]
fn gallery_tokens_preserve_photos_without_control_icons_or_caption_descriptions() {
    for class in [
        "gallery-container",
        "property-gallery-grid",
        "carousel-inner",
        "office-gallery",
    ] {
        for description in [
            "<div class='property-description'>Full property description.</div>",
            "<div class='offer-description'>Full property description.</div>",
        ] {
            let html = format!("<main class='office-details'><h1>Office</h1><p>Reference: GALLERY-17</p><p>Rooms: 7</p><section class='{class}'>
                <p class='photo-description'>Photo caption only.</p><button><img src='/front.jpg'></button>
                <button aria-label='Next photo'><img src='/arrow.svg'></button><button class='gallery-prev'><img src='/previous.png'></button>
                <button><img src='/garden.jpg'></button></section>{description}</main>");
            let parsed = page(
                html.as_bytes(),
                &Url::parse("https://photos.example.org/17").unwrap(),
                "en",
            )
            .unwrap();
            let listing = parsed.listing.unwrap();
            assert_eq!(
                listing.images,
                vec![
                    "https://photos.example.org/front.jpg",
                    "https://photos.example.org/garden.jpg"
                ],
                "{class}"
            );
            assert_eq!(listing.description, "Full property description.");
        }
    }
}

#[test]
fn sidebar_admission_and_extraction_use_the_same_visible_field_boundaries() {
    for sidebar in [
        "<aside><section><div><span>Property reference</span><code>OTHER-99</code></div><p>Bedrooms: 99</p></section></aside>",
        "<aside><div><p>Property reference:<code>OTHER-99</code></p><p>Bedrooms: 99</p></div></aside>",
        "<aside><dl><dt>Property reference</dt><dd>MAIN-17</dd><dt>Rooms</dt><dd>7</dd><dd><div class='agent-details'><p>Address: Office street</p><p>Bedrooms: 99</p></div></dd></dl></aside>",
    ] {
        let html = format!("<main><p>Property reference: MAIN-17</p><p>Bedrooms: 3</p>{sidebar}</main>");
        let parsed = page(html.as_bytes(), &Url::parse("https://boundaries.example.org/17").unwrap(), "en").unwrap();
        let listing = parsed.listing.expect(sidebar);
        assert_eq!(listing.reference.as_deref(), Some("MAIN-17"));
        assert_eq!(listing.facts["bedrooms"].scalar(), Some("3"));
        assert!(listing.location.is_empty());
        for excluded in ["OTHER-99", "Office street", "99"] {
            assert!(!parsed.evidence.contains(excluded), "{excluded}: {sidebar}");
        }
    }
}

#[test]
fn explicit_rental_captions_enrich_matching_prices_but_never_turn_rates_into_totals() {
    let url = Url::parse("https://rates.example.org/home").unwrap();
    for body in [
        "<dl><dt>Monthly rent (per m2)</dt><dd>EUR 15</dd></dl>",
        "<header><p>EUR 15</p><p>Monthly rent (per m2)</p></header>",
    ] {
        let html = format!("<main><p>Reference: RATE-17</p><p>Rooms: 7</p>{body}</main>");
        let parsed = page(html.as_bytes(), &url, "en").unwrap();
        let listing = parsed.listing.unwrap();
        assert!(listing.price.is_none(), "{body}");
        assert!(listing
            .warnings
            .iter()
            .any(|warning| warning.contains("area rate")));
    }
    for (period, expected, conflict) in [
        ("", "month", false),
        (",\"unitText\":\"week\"", "week", true),
    ] {
        let html = format!(
            r#"<html lang="en"><script type="application/ld+json">{{"@type":"RealEstateListing","identifier":"RENT-17","offers":{{"price":1250,"priceCurrency":"EUR","priceSpecification":{{"price":1250,"priceCurrency":"EUR"{period}}}}}}}</script><main><header><p>EUR 1250</p><p>Monthly rental</p></header></main></html>"#
        );
        let listing = page(html.as_bytes(), &url, "en").unwrap().listing.unwrap();
        assert_eq!(listing.price.unwrap().frequency.as_deref(), Some(expected));
        assert_eq!(
            listing
                .warnings
                .iter()
                .any(|warning| warning.contains("Conflicting asking prices")),
            conflict
        );
    }
}
