# Screen Estate

Version 0.3.1: a minimal desktop Nostr property client and read-only website scraper, built with Vue 3, TypeScript, Tauri 2, Rust, and SQLite. This is the application, not a local-service demo. Publishing sends real public events and images to the configured services.

## 0.3.1 Release

- Fix malformed macOS app-bundle signatures that can cause the "damaged / move to Trash" warning by ad-hoc signing the complete bundle instead of leaving only the executable's linker signature.
- Verify app signatures, extracted app archives, and DMG integrity and contents before uploading macOS release artifacts.
- These remain development builds without Apple Developer ID signing or notarization. Gatekeeper can still block downloaded apps; package verification does not establish trusted distribution.

The release tag is `v0.3.1`. The tag workflow creates a draft only after every platform succeeds; review and test its artifacts before publishing.

## Setup

- Node.js **24.24.0** and Rust **1.100.1** (`rust-toolchain.toml` pins Rust).
- Install the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform. Linux needs WebKitGTK 4.1, OpenSSL, D-Bus development libraries, a compiler, pkg-config, librsvg, and patchelf; no tray/AppIndicator dependency is required. Windows needs MSVC build tools and WebView2.
- An available, unlocked OS credential store is required for identities. Native dialogs and credentials require the desktop application, not a browser preview.

```sh
npm ci
cargo fetch --manifest-path src-tauri/Cargo.toml --locked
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

1. **Start fresh:** create an identity, export its private key through the native save dialog, complete the public broker profile, and explicitly accept the terms and CC0 before publishing. Enter your HTTPS property website URL, scan, and review the discovered listings and warnings before approving anything.
2. **Use an existing identity:** log in with an `nsec` or a valid 24-word BIP39 phrase, with its optional passphrase (NIP-06 derivation). Load your own relay listings, inspect and edit a listing or your public profile, then review and explicitly approve publication. An `npub` is not a login secret.
3. **Keep listings current:** reopen and unlock the same identity, rescan the website, review field-by-field changes, and approve only the intended revisions. Incomplete scans are visibly flagged; disappearance is not an automatic deletion. Inspect delivery results and explicitly retry pending work rather than creating replacements.

New users start with an animated welcome and language choice. Full-width indicators separate account setup from the listing workflow: **Connect → Domain identity (optional) → Review → Publish**. The domain step can be skipped without blocking listings; the interface keeps its unverified status visible and setup remains available from the profile.

On first use, the language is suggested from device language preferences, with a coarse timezone fallback for unambiguous supported regions. There is no GPS permission or IP-location service. Saved settings always take precedence, and Continue confirms the editable suggestion. Compact progress rows and full-width forms share the same content rail.

After a scan, check **Include in upload** to visibly select listings for review, including incomplete drafts. **Select visible listings** respects the current filter and **Clear selection** clears every check. Review selected listings, correct details with **Save & next**, then approve the exact selected revisions. Missing required inputs block final publication, not private draft saving; missing optional facts stay absent. The editor uses the same pinned 230-field catalogue as Vastgoed.net, with contextual essentials and collapsed optional groups. New listings have readable previews; updates show individual field changes. Existing, unchecked and missing-source listings are not changed automatically.

During a scan, the animated activity view shows real sitemap, page, listing, comparison and preview updates from Rust, including the current public URL and elapsed time. Page totals may grow as links are discovered; there is no invented overall percentage. Updates are scoped to the requesting window and scan ID, exclude URL credentials/query strings, and stop on completion or failure. Reduced-motion preferences are respected.

The terms cover public uploads under **CC0-1.0**, not private keys. Only upload content and images you have the right to publish. Public publication is not confidential and cannot be guaranteed removable from other people's relays or caches.

Key export is an **unencrypted plaintext secret file**, saved by Rust through a native dialog; the generated secret is never returned to Vue. Keep it private and backed up separately. A cancelled or failed export does not finish new-account onboarding. OS credential failures are errors, never permission to silently generate a replacement identity.

Never commit key exports or local client data. The default key-export filename, SQLite databases and local image cache are ignored by Git; custom export filenames still require care when staging changes.

## Scraping And Protocol

The Rust scanner fetches static HTTPS HTML and JSON-LD, follows same-origin links, and reads XML sitemaps, nested sitemap indexes, and gzip sitemaps. It respects robots and bounded network/discovery limits. Unresolved pages and JavaScript-only sites are reported, not invented; there is no headless browser, JavaScript execution, or AI extraction. Review inferred property facts before publishing.

Listings use NIP-99 kind `30402` and the [vastgoed.org](https://vastgoed.org) **`0.2.0-draft`** schema: `vastgoed-schema`, `vastgoed-language`, and property facts as `["vastgoed", "field", "value"]` tags. Prices remain exact decimal strings; descriptions are Markdown. Existing own listings retain their original `d` identifier and unknown tags when edited. Profile writes preserve unknown metadata fields.

Signed deliveries are persisted before sending and retries reuse the exact signed event. The property listing must be accepted by the configured relay (Vastgoed by default) **before** Blossom image `PUT` requests. Image failure remains `pending-images` and can be retried without re-signing the listing. Relay acceptance is not independent-reader visibility or proof that every image is available.

## Profile Images And Domain Identity

Profile pictures support a public HTTPS image link or native selection of a PNG, JPEG, or WebP file. Selection sanitizes and previews the file locally; no upload occurs until explicit profile approval. Uploads use the configured Blossom server after profile acceptance, with exact-byte/destination retries. The live server must support profile-image authorization; selection alone does not prove that support. The default Blossom server currently documents listing-based upload authorization; its profile-image support is not confirmed or changed by this client repository. Image links remain available. A failed upload remains visible. **Stop image upload** cancels only the remaining upload work, preserves the already public profile and signed event, and allows a separately approved replacement or removal. It does not retract the existing picture URL. Initial signup resumes its final step until the upload succeeds or is explicitly stopped.

The optional NIP-05 assistant generates a public `nostr.json` for `https://your-domain/.well-known/nostr.json`, using the active hexadecimal public key, never the private key. Merge its `names` entry into an existing file rather than overwriting other entries. Hosting needs HTTPS, HTTP 200 without redirects, and appropriate CORS headers for browser clients. Export and live checks never publish. A live match expires after 24 hours; adding the identifier requires a separate approval that patches only `nip05` onto fresh profile metadata. NIP-05 identifies a domain/key association, not a person's identity, brokerage licence, or legal ownership.

## Local Data

The client uses a fresh **`client.sqlite3`** database and `client-images` cache in Tauri's app-data directory for `com.screenestate.desktop`. Keys use the separate OS credential namespace **`ScreenEstate.Client`**. The old `inventory.sqlite3` database and old credentials are not migrated or deleted; they may contain real user data. SQLite and the image cache are not encrypted backups. Logout does not erase account history or remove public events.

## Checks And Builds

```sh
npm run check
npm test
cargo test --manifest-path src-tauri/Cargo.toml --locked --no-default-features
npm run build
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
