# Screen Estate

Version 0.3.6: a minimal desktop Nostr property client and read-only website scraper, built with Vue 3, TypeScript, Tauri 2, Rust, and SQLite. This is the application, not a local-service demo. Normal publication sends real public events and images to the configured services; listings imported from the reserved demo website are simulated locally.

## 0.3.6 Release

- Create new identities from genuine 24-word BIP39 recovery phrases using NIP-06, retaining the private key and phrase in separate OS credential entries without replacing existing identities.
- Add a focused identity-key handoff with visible public identity, explicitly revealed private details, a numbered recovery-word grid, timed hiding and native private-backup export. Secrets remain outside ordinary application state and frontend persistence.
- Keep backup and publication separate: handoff Continue is local only, followed by public-profile review and one explicit **Accept terms & publish profile** action rather than three checkboxes.
- Recover interrupted creation without silently rotating keys, restore the original identity from valid backups, and allow explicit abandonment only of never-activated creation attempts.
- Center and streamline **Import your listings** with a collapsed, editable source, one ownership-consent checkbox and **Start import**. Source changes reset consent; invalid sources open for correction. The sync dialog uses the same form.
- Expand localized desktop/mobile, key-recovery, backup, reveal-lifecycle and import-consent regression coverage.
- Builds remain ad-hoc signed on macOS, without Apple Developer ID signing or notarization. OS security warnings are still expected.

The release tag is `v0.3.6`. The tag workflow creates a draft only after every platform succeeds; review and test its artifacts before publishing.

## 0.3.5 Release

- Start new identity key setup directly from **Get started**, with existing-key **Log in** beside the header language selector. Replace user-facing account wording with identity key across all four languages.
- Preserve existing identity keys and profile drafts during back navigation, retries and resumed setup; keep key backup, consent and explicit publication approval requirements intact.
- Introduce locally bundled Cormorant Garamond editorial headings and La Belle Aurore handwritten accents, with readable sans-serif controls and data, refined spacing and quieter panel styling. Font licenses ship with the application; no external font services are used.
- Remove numbered workflow strips and segmented profile progress bars while retaining a discreet profile-field counter and real scan/publication activity.
- Stop automatically focusing page titles during navigation. Keep keyboard focus indicators on controls, filter selected states, dialog focus trapping and focus restoration.
- Expand localized desktop/mobile regression coverage for setup, existing-key login, typography, layout and keyboard navigation.
- Builds remain ad-hoc signed on macOS, without Apple Developer ID signing or notarization. OS security warnings are still expected.

## 0.3.4 Release

- Improve shared HTML extraction across property sidebars, tables, definition lists, two-column layouts and inline labels, without domain-specific parser rules.
- Recognize explicit property references, combined listing types, adjacent price captions and rental periods, semantic property descriptions and addresses, and button-based galleries.
- Keep agent contacts, related properties, calculators, hidden content and gallery controls out of property facts; preserve ambiguous areas for review and reject area rates as total prices.
- Add cross-site regression coverage and an opt-in, robots-aware live extraction check for the demo website.
- Builds remain ad-hoc signed on macOS, without Apple Developer ID signing or notarization. OS security warnings are still expected.

## 0.3.3 Release

- Remove the publication-completeness checklist. Unspecified property details remain unknown and do not block publication; invalid supplied values and identity or delivery holds still need correction.
- Infer building presence from positive, explicit building floor area without overwriting existing answers or treating plot and off-plan areas as existing buildings.
- Add backend-enforced demo publication for scans from `https://demo.screenestate.com`: scanning, review and success feedback work normally, but listings are never signed or sent and images are not uploaded.
- Preserve reviewed demo listings locally across restarts and rescans, distinguish simulated results from real relay acceptance in mixed batches, and block older queued demo deliveries from sending or uploading on retry.
- Refresh existing drafts under the new missing-detail policy while preserving signed baselines, exact approvals and pending deliveries.
- These remain development builds without Apple Developer ID signing or notarization. Gatekeeper can still block downloaded apps; package verification does not establish trusted distribution.

## Setup

- Node.js **24.24.0** and Rust **1.100.1** (`rust-toolchain.toml` pins Rust).
- Install the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform. Linux needs WebKitGTK 4.1, OpenSSL, D-Bus development libraries, a compiler, pkg-config, librsvg, and patchelf; no tray/AppIndicator dependency is required. Windows needs MSVC build tools and WebView2.
- An available, unlocked OS credential store is required for identity keys. Native dialogs and credentials require the desktop application, not a browser preview.
- Building the included local inference runtime also requires Git, CMake 3.19+ and native C/C++ build tools. These are build-machine requirements, not end-user dependencies.

```sh
npm ci
cargo fetch --manifest-path src-tauri/Cargo.toml --locked
npm run prepare:local-ai
npm run tauri dev
```

Tauri starts Vite on port 1420; do not start a second development server. Packaged apps need no Node runtime or separate fixture servers.

In **Settings > App updates**, use **Check for updates** to check this repository's latest published stable GitHub release. The check is manual, works without signing in, and never installs anything. A newer version offers a release-page button for manual download. Drafts and prereleases are excluded; network or rate-limit failures are shown as errors, not as confirmation that you are up to date. Release metadata does not make the unsigned downloads trusted.

Default connections, editable in Settings:

| Purpose | URL |
| --- | --- |
| Property relay | `wss://relay.vastgoed.net` |
| Profile relay | `wss://relay.damus.io` |
| Blossom images | `https://blossom.vastgoed.net` |

## Three Flows

1. **Start fresh:** choose **Get started** to create a new identity key locally on your device. Complete the public profile fields (step 1), secure and back up the identity key in the private handoff (step 2), then separately **Review your public profile** (step 3). Only **Accept terms & publish profile** accepts the terms and approves profile publication. Continue to **Import your listings**, then review the discovered listings and warnings before separately approving listing publication.
2. **Use an existing identity key:** choose **Log in** next to the top-right language selector to open a separate dialog. Enter an `nsec` or a valid 24-word BIP39 phrase, with its optional passphrase (NIP-06 derivation), to use the key locally. Load your own relay listings, inspect and edit a listing or your public profile, then review and explicitly approve publication. An `npub` is not a login secret.
3. **Keep listings current:** reopen and unlock the same identity key, rescan the website, review field-by-field changes, and approve only the intended revisions. Incomplete scans are visibly flagged; disappearance is not an automatic deletion. Inspect delivery results and explicitly retry pending work rather than creating replacements.

New users start with an animated welcome, with the language selector visible in the top-right header and **Log in** beside it. **Get started** creates the identity key immediately; there is no create/existing choice panel. Public profile setup asks for one item per screen: **Name → Broker firm → HTTPS website → Image (optional)**. The website is required for new setup and becomes the import source's editable default; the image can be skipped. The next action secures the identity key before public review. Existing identity keys keep their saved profiles.

Setup follows **Public profile fields → Private identity handoff → Public profile approval** without a numbered workflow strip. A quiet text counter shows the current profile field; scans and publication retain their real activity and delivery progress. Handoff **Continue** is local navigation only: it neither accepts terms nor publishes anything. The separate public approval screen summarizes the public contact name, business name, website and picture, identifies the profile relay, and displays the as-is/liability, content-ownership and CC0 statements with the official license link and private-key exclusion. These are readable statements, not three consent checkboxes; a single explicit **Accept terms & publish profile** action accepts them and approves that profile. Listing publication still needs separate approval.

**Import your listings** uses a compact, centered panel. Its source is collapsed by default, showing the domain from the profile website; expand it to edit the full URL. Changing the URL resets website-ownership consent, and an invalid URL expands the editor for correction. Opening the panel or editing its source triggers no remote writes or automatic import; **Start import** explicitly starts the read-only scan. Review imported listings before approving publication. **Skip for now** loads listings belonging to your own Nostr identity rather than starting a website import. The listing flow is **Import → Review → Publish → Domain identity (optional)**. Domain setup is offered after successful publication rather than interrupting the first import. It remains available from the profile and can be skipped without blocking listings.

Existing profile-delivery holds and retry rules still apply. An unresolved profile delivery must be retried before another revision can be published; retries reuse its exact signed event and approved destinations rather than approving current edits. Relay rejection requires reviewing the reason and profile details before a new approval. Pending image work remains visible and must succeed or be explicitly stopped; advancing through the handoff does not bypass these holds.

On first use, the language is suggested from device language preferences, with a coarse timezone fallback for unambiguous supported regions. There is no GPS permission or IP-location service. Saved settings always take precedence, and the header language selector lets you change the suggestion before starting or logging in. Full-width forms share one content rail. Ordinary page navigation does not focus or outline titles; keyboard focus indicators on controls and dialog focus management remain available.

Typography pairs locally bundled **Cormorant Garamond** editorial headings with **La Belle Aurore** handwritten welcome, signature and successful-completion accents. Controls, forms and listing data retain a readable sans-serif face. Fonts load from the application itself, without external font services or relaxed native security policy. Both fonts use the SIL Open Font License; their copyright notices and licenses ship under `licenses/fonts/` in the frontend bundle, with provenance recorded in `src/assets/fonts/README.md`.

After a scan, the overview counts all pending changes, independently of search filters, and offers **Publish all** or **Publish ready listings** with an explicit count. Clicking this action approves the exact eligible revisions shown by that summary; incomplete drafts and listings with an existing pending delivery are excluded and explained. Nothing publishes automatically after a scan.

For a custom batch, check **Include in upload** to visibly select listings for review, including incomplete drafts. **Select visible listings** respects the current filter and **Clear selection** clears every check. Review selected listings, correct details with **Save & next**, then approve the exact selected revisions. Unspecified property details remain unknown and do not block publication; they are omitted rather than replaced with guessed answers or placeholder tags. Invalid supplied values, missing title/description/language, and identity or delivery holds still need correction. The editor uses the same pinned 230-field catalogue as Vastgoed.net for controls and options, with contextual essentials and collapsed optional groups; this client does not enforce its metadata-completeness requirements. Relay acceptance of incomplete metadata depends on the relay's policy. New listings have readable previews; updates show individual field changes. Existing listings without approved changes and missing-source listings are not changed automatically.

During a scan, the animated activity view shows real sitemap, page, listing, comparison and preview updates from Rust, including the current public URL and elapsed time. Page totals may grow as links are discovered; there is no invented overall percentage. Updates are scoped to the requesting window and scan ID, exclude URL credentials/query strings, and stop on completion or failure. Reduced-motion preferences are respected.

Publication has its own restrained property-card animation driven by actual preparation and finished delivery attempts, scoped to the requesting window and batch ID. The command returns an authoritative batch summary even if live events are unavailable. A quiet success check appears only when every selected listing and its images have completed; partial, held, rejected and image-pending outcomes remain explicit. Result-screen retries reuse only that batch's eligible existing deliveries. Animation respects reduced-motion preferences and has no confetti or artificial completion delay.

The terms cover public uploads under **CC0-1.0**, not private keys, recovery phrases or their backup files. Only upload content and images you have the right to publish. Public publication is not confidential and cannot be guaranteed removable from other people's relays or caches.

New identities created from now on use an actual **24-word BIP39 recovery phrase**, with **NIP-06** derivation and an **empty creation passphrase**. The private key remains in the existing `ScreenEstate.Client` OS credential namespace; the actual recovery phrase is retained separately in `ScreenEstate.Client.RecoveryPhrase`, also in OS credential storage. Older or imported identities may have no retained recovery phrase. The UI reports that unavailability truthfully: it never invents words for an existing key or rotates the identity to supply a phrase. OS credential failures are errors, never permission to silently generate a replacement identity key.

Interrupted creation retries the original reserved identity rather than generating a replacement. If no usable credentials survived, **Abandon unfinished creation** discards only a never-activated attempt; established identities and OS credential entries are not deleted. Explicitly importing the original recovery words can restore the same identity after credential-store loss. An `nsec` can restore signing access on its own, but cannot recreate missing original recovery words; backups and reveals that require those words remain held until the genuine phrase is restored.

Generated secrets are returned to the frontend **only through the dedicated local reveal operation** for the active, unlocked identity in the focused local main window. They are never included in normal `AppState` responses, logs, SQLite records or frontend persistence; OS credential storage remains their intended persistent store. The reveal UI makes a best-effort attempt to clear displayed values and local references on **Hide**, leaving the handoff, signing lock, logout, window blur or **60-second expiry**. JavaScript strings and runtime copies cannot be guaranteed erased from memory.

Key export is a **private, unencrypted plaintext backup file**, saved by Rust through a native dialog. It contains the `nsec`, `npub` and the actual recovery phrase when retained; anyone with the secret can act as your identity. Keep it private and backed up separately. New generated-identity setup requires a successful native export: revealing the key or phrase does not count as an export, and a cancelled or failed save never reports success or completes the backup requirement. Export itself neither accepts terms nor publishes the profile.

Never commit key exports or local client data. The default key-export filename, SQLite databases and local image cache are ignored by Git; custom export filenames still require care when staging changes.

## Scraping And Protocol

Scans rooted at **`https://demo.screenestate.com`**, including paths on that exact HTTPS host, use local demo publication. Scanning, review and the success animation work normally, but demo listings are never signed, queued for relay delivery or uploaded to an image server. Results say **Demo complete** rather than claiming relay acceptance. Reviewed listings remain available locally, and the demo designation survives edits, restarts and later scans. Similar-looking domains and other websites do not activate demo mode; mixed batches publish only their real listings.

This applies to listing publication only. Identity key setup and separately approved profile or domain-identity publication remain real. Demo-only completion does not offer a domain-publication shortcut. Demo retry jobs left by older versions are blocked from relay writes and image uploads; previously sent public content cannot be undone by this mode.

The Rust scanner fetches static HTTPS HTML and JSON-LD, follows same-origin links, and reads XML sitemaps, nested sitemap indexes, and gzip sitemaps. It resolves bounded document-local structured-data references and reads multilingual tables, definition lists, explicit references and scoped property text. It respects robots and bounded network/discovery limits. JavaScript-only content still requires a source the static scanner can read: local AI does not execute page scripts or retrieve hidden information. Review extracted and assisted property facts before publishing.

HTML extraction uses shared layout rules, not per-domain adapters. Explicitly identified property field groups can appear in sidebars, tables, definition lists, two-column rows or inline labels. Adjacent price captions preserve explicit rental periods, semantic address/description markers supply property text, and galleries can contain photo-opening buttons. Agent contacts, related properties, calculators, hidden content and gallery controls remain excluded. Ambiguous labels such as "Property area" stay source evidence rather than becoming an assumed living or plot area. These rules improve static-site coverage; they do not guarantee extraction from every website.

A positive, explicit building floor area establishes building presence when no answer is already supplied. Plot, garden, terrace and proposed buildable areas do not. Explicit negative or conflicting answers and off-plan/construction evidence are preserved; unknown details never default to false. An unnamed JSON-LD floor size can establish presence without guessing whether it is living, usable or gross area.

When a better parser discovers references missing from an older scan, exact source aliases preserve private draft and accepted listing identifiers. Ambiguous assignments remain held rather than being merged by address or title. Rescans do not silently rebase a saved draft over another client's newer public revision. Missing source values never automatically delete public fields.

Cover previews can use the site's exact exposed rendition of the same cover photo, associated with both its property link and strong image identity. Renditions remain private preview metadata: gallery order, original publication URLs and prepared publication-media caches are unchanged. Per-cover failures distinguish policy, download, decoding and cache problems; card and batch-review retries are available. An accessible thumbnail does not establish access to, or permission to republish, the original gallery.

For source information that genuinely is absent, **Complete shared missing details** lets you explicitly confirm country/region and, where appropriate, building presence across eligible private imports. Choices start unanswered, affected drafts are listed, and existing facts are not overwritten. Mixed land and development inventories need individual judgment. Saving these answers does not publish or approve anything.

Listings use NIP-99 kind `30402` and the [vastgoed.org](https://vastgoed.org) **`0.2.0-draft`** schema: `vastgoed-schema`, `vastgoed-language`, and property facts as `["vastgoed", "field", "value"]` tags. Prices remain exact decimal strings; descriptions are Markdown. Existing own listings retain their original `d` identifier and unknown tags when edited. Profile writes preserve unknown metadata fields.

Signed deliveries are persisted before sending and retries reuse the exact signed event. The property listing must be accepted by the configured relay (Vastgoed by default) **before** Blossom image `PUT` requests. Image failure remains `pending-images` and can be retried without re-signing the listing. Relay acceptance is not independent-reader visibility or proof that every image is available.

## In-App Local AI

**Settings > Local AI interpretation** enables an optional, one-time model download of about 2.5 GB. No Ollama, Python, cloud account or separately installed AI service is required. The model stays in the app-data `local-ai` directory until removed. Allow at least 3 GB of free disk space and several GB of available RAM; inference has bounded context, output and CPU threads, but no fixed RAM ceiling.

Each desktop installer includes a native, commit-pinned llama.cpp runtime. The same pinned Qwen3-4B Q4_K_M model works on macOS ARM64/Intel, Windows x64 and Linux x64; macOS builds use Metal with a CPU startup fallback, while CPU is the baseline elsewhere. End-user setup is entirely in the app, with download progress, cancellation, enable/disable and removal. Downloads go only to fixed Hugging Face model/CDN endpoints and are installed atomically after exact size and SHA-256 verification. Disabling AI retains the model. Scanning while it downloads uses ordinary extraction without cancelling the download.

Interpretation receives only bounded public property evidence and selected field definitions, never profiles, private keys or database handles. It uses its own authenticated loopback process, no AI cloud requests, tools or generated-code execution. The runtime is reused within a scan and terminated/reaped afterward. At most 128 eligible listings are interpreted by default; `SCREEN_ESTATE_LOCAL_AI_MAX_CALLS` can lower that budget or raise it up to 256 on the desktop host. Identical recent requests reuse a bounded in-memory cache. **Continue without local AI** cancels the entire interpretation stage without discarding deterministic extraction.

Only missing fields with matching source quotes and valid types/units/options are accepted. Ranges, conflicting facts, fabricated evidence, amenity/property-type confusion and unsupported location inferences are rejected. Accepted values remain explicitly marked with their source evidence on listing cards and in review. Local AI cannot approve publication or choose an existing listing's identity. Missing optional facts stay absent. Model failure does not invent a successful scan or clear existing safety holds. Review remains necessary; valid structured JSON is not a guarantee of factual correctness.

The runtime source revision, model revision, size, digest and licenses are recorded in `src-tauri/local-ai-manifest.json`. Build helpers are prepared by `npm run prepare:local-ai` on each native target; generated binaries and model weights are not committed. Release CI prepares and bundles each target runtime, including nested macOS signing. Windows, Linux and Intel-Mac runtime behavior still requires native-runner validation; Apple Silicon runtime and evidence-backed extraction have been exercised locally.

## Profile Images And Domain Identity

Profile pictures support a public HTTPS image link or native selection of a PNG, JPEG, or WebP file. Selection sanitizes and previews the file locally; no upload occurs until explicit profile approval. Uploads use the configured Blossom server after profile acceptance, with exact-byte/destination retries. The live server must support profile-image authorization; selection alone does not prove that support. The default Blossom server currently documents listing-based upload authorization; its profile-image support is not confirmed or changed by this client repository. Image links remain available. A failed upload remains visible. **Stop image upload** cancels only the remaining upload work, preserves the already public profile and signed event, and allows a separately approved replacement or removal. It does not retract the existing picture URL. Initial identity key setup resumes its final step until the upload succeeds or is explicitly stopped.

The optional NIP-05 assistant generates a public `nostr.json` for `https://your-domain/.well-known/nostr.json`, using the active hexadecimal public key, never the private key. Merge its `names` entry into an existing file rather than overwriting other entries. Hosting needs HTTPS, HTTP 200 without redirects, and appropriate CORS headers for browser clients. Export and live checks never publish. A live match expires after 24 hours; adding the identifier requires a separate approval that patches only `nip05` onto fresh profile metadata. NIP-05 identifies a domain/key association, not a person's identity, brokerage licence, or legal ownership.

## Local Data

The client uses a fresh **`client.sqlite3`** database and `client-images` cache in Tauri's app-data directory for `com.screenestate.desktop`. Private keys retain the OS credential namespace **`ScreenEstate.Client`**; retained recovery phrases use the separate **`ScreenEstate.Client.RecoveryPhrase`** namespace, not SQLite or the image cache. The old `inventory.sqlite3` database and old credentials are not migrated or deleted; they may contain real user data. SQLite and the image cache are not encrypted backups. Logout does not erase identity key history or remove public events.

## Checks And Builds

```sh
npm run check
npm test
cargo test --manifest-path src-tauri/Cargo.toml --locked --no-default-features
npm run build
npm run prepare:local-ai
npm run test:offline
npx playwright install chromium
npm run test:e2e
```

`npm test` runs Vitest only. Rust tests include in-process protocol fixtures; there is no Node demo or integration script. The offline command runs type checking, Vitest, and headless Rust tests with `--offline --locked`; install/cache npm, Cargo, toolchain, and native dependencies first. Protocol socket tests need loopback access. Playwright exercises browser UI contracts with explicit IPC mocks, not native credentials or real relay publication.

Build native development bundles with the platform SDKs installed:

```sh
# Windows/Linux: unsigned bundles
CI=true npm run tauri build -- --no-sign -- --locked

# macOS: sign the complete app bundle with the configured ad-hoc identity
CI=true npm run tauri build -- --bundles app,dmg -- --locked
```

CI pins Node 24.24.0 and Rust 1.100.1, checks all three application versions (`package.json`, Cargo, and Tauri config), and runs frontend, browser, and headless Rust checks. The release workflow builds macOS ARM64/Intel app archives and DMGs, Windows x64 NSIS, and Linux x64 AppImage/deb artifacts. Manual dispatch uploads artifacts only; matching `v*` tags can create a **draft**, never automatically publish it, after every platform succeeds. Drafts include basename-only `SHA256SUMS`; verify downloaded assets with `shasum -a 256 -c SHA256SUMS` (macOS) or `sha256sum -c SHA256SUMS` (Linux).

Windows release executables use the GUI subsystem so launching the installed app does not open a companion terminal. The Windows release job checks the executable's PE subsystem before uploading bundles. Debug builds retain console diagnostics; installed-app launch behavior still needs native Windows testing.

macOS bundles use `bundle.macOS.signingIdentity: "-"` to ad-hoc sign the finished app, including its resource seal. Do not pass `--no-sign` on macOS: a linker-signed executable alone is not a valid signed app bundle and can produce the "damaged / move to Trash" warning. Before uploading, the release job runs `bash scripts/verify-macos-bundles.sh <bundle-directory> <archive-filename>` to verify the app, its extracted archive, the DMG integrity, and the app inside the mounted DMG. The archive filename selects the exact release asset in the bundle's `macos` directory (for example, `Screen-Estate-macos-arm64.app.tar.gz`); the additional `Screen Estate.app.tar.gz` generated by the Tauri action is not uploaded or selected for verification. This checks package integrity, not Gatekeeper acceptance. If a download is rejected, compare its checksum with the release's `SHA256SUMS` and inspect the app using `codesign --verify --deep --strict --verbose=4 "/Applications/Screen Estate.app"` and `spctl --assess --type execute --verbose=4 "/Applications/Screen Estate.app"`; do not assume another download will fix it or disable Gatekeeper globally.

Build artifacts have no trusted Windows/Apple Developer ID signing, notarization, or signed updater metadata; macOS uses ad-hoc signing. Browser-downloaded macOS apps can still be blocked by Gatekeeper; trusted distribution requires Apple Developer ID signing and notarization. Checksums are not signatures. Windows/Linux runtime behavior, interactive native credential/export flows, live-site compatibility, and agency publishing pilots are not verified here. Passing tests or building a bundle does not certify production readiness.
