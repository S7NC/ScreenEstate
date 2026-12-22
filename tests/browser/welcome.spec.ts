import { expect, test, type Locator, type Page, type Request } from "@playwright/test";
import { defaultSettings, type AppState, type IdentityReveal, type Language, type ScanProgress } from "../../src/types";
import { profileSetupCopy } from "../../src/profile-setup-copy";
import { identityHandoffCopy } from "../../src/identity-handoff-copy";
import { listingImportCopy } from "../../src/listing-import-copy";
import { translate } from "../../src/i18n";

// Shape-only synthetic fixtures, not a valid key or recovery mnemonic.
const privateKey = `nsec1${"q".repeat(58)}`;
const recoveryWords = Array.from({ length: 24 }, (_, index) => `fixture${String.fromCharCode(97 + index)}`);

async function expectHeader(page: Page, loginVisible = true) {
  await expect(page.locator(".workflow-steps, .journey-progress, .profile-setup-progress")).toHaveCount(0);
  const language = page.locator(".topbar .language-picker");
  await expect(page.locator(".language-picker")).toHaveCount(1);
  await expect(language).toBeVisible();
  await expect(language.locator("option")).toHaveText(["English", "Nederlands", "Fran\u00e7ais", "Deutsch"]);
  await expect(page.locator(".welcome-language")).toHaveCount(0);
  const login = page.locator(".topbar .header-login");
  if (loginVisible) {
    await expect(login).toBeVisible();
    expect(await login.evaluate((element) =>
      element.previousElementSibling?.matches(".language-picker") || element.nextElementSibling?.matches(".language-picker"),
    )).toBe(true);
    await expectFits(login);
  } else await expect(login).not.toBeVisible();
  await expectFits(page.locator(".topbar"));
  await expectFits(page.locator(".topbar .wordmark"));
  await expectFits(language);
}

async function expectFits(locator: Locator) {
  const geometry = await locator.evaluate((element) => {
    const bounds = element.getBoundingClientRect();
    return {
      tag: element.tagName, text: element.textContent?.trim(),
      scrollWidth: element.scrollWidth, clientWidth: element.clientWidth,
      left: bounds.left, right: bounds.right, viewport: innerWidth,
    };
  });
  expect(
    geometry.scrollWidth <= geometry.clientWidth + 1 && geometry.left >= 0 && geometry.right <= geometry.viewport + 1,
    `${locator} should fit: ${JSON.stringify(geometry)}`,
  ).toBe(true);
}

async function expectPageHeading(heading: Locator) {
  await expect(heading).toBeVisible();
  await expect(heading).not.toHaveAttribute("tabindex");
  await expect(heading).not.toBeFocused();
  await expectFits(heading);
}

async function expectSingleContentRail(page: Page, card: Locator) {
  await expect(page.locator("main .wizard-card, main .connect-card")).toHaveCount(1);
  await expect(card).toBeVisible();
  const geometry = await card.evaluate((element) => {
    const main = element.closest("main")!;
    const style = getComputedStyle(main);
    let rail = element;
    while (rail.parentElement !== main) rail = rail.parentElement!;
    const mainBounds = main.getBoundingClientRect();
    const contentLeft = mainBounds.left + main.clientLeft + parseFloat(style.paddingLeft);
    const available = main.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
    const railBounds = rail.getBoundingClientRect();
    const cardBounds = element.getBoundingClientRect();
    const headingBounds = element.querySelector("h2")!.getBoundingClientRect();
    return {
      contentLeft, available,
      railLeft: railBounds.left, railRight: railBounds.right, railWidth: railBounds.width,
      cardLeft: cardBounds.left, cardRight: cardBounds.right, cardWidth: cardBounds.width,
      headingLeft: headingBounds.left, headingRight: headingBounds.right,
    };
  });
  expect(geometry.railWidth).toBeGreaterThan(0);
  expect(geometry.railLeft).toBeGreaterThanOrEqual(geometry.contentLeft - 1);
  expect(geometry.railRight).toBeLessThanOrEqual(geometry.contentLeft + geometry.available + 1);
  expect(Math.abs(geometry.railLeft + geometry.railWidth / 2 - geometry.contentLeft - geometry.available / 2)).toBeLessThanOrEqual(1);
  expect(geometry.cardLeft).toBeGreaterThanOrEqual(geometry.railLeft - 1);
  expect(geometry.cardRight).toBeLessThanOrEqual(geometry.railRight + 1);
  expect(Math.abs(geometry.cardLeft + geometry.cardWidth / 2 - geometry.railLeft - geometry.railWidth / 2)).toBeLessThanOrEqual(1);
  expect(geometry.headingLeft).toBeGreaterThanOrEqual(geometry.cardLeft - 1);
  expect(geometry.headingRight).toBeLessThanOrEqual(geometry.cardRight + 1);
  await expectPageHeading(card.getByRole("heading", { level: 2 }));
  await expectFits(card);
}

async function expectLoadedHeadingFont(heading: Locator, family: string) {
  await expect(heading).toHaveCSS("font-family", new RegExp(`^["']?${family}["']?(?:,|$)`));
  const loaded = await heading.evaluate(async (element, family) => {
    const style = getComputedStyle(element);
    const font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} "${family}"`;
    const text = element.textContent!;
    const faces = await document.fonts.load(font, text);
    return {
      faces: faces.map((face) => ({ family: face.family.replace(/["']/g, ""), status: face.status })),
      checked: document.fonts.check(font, text),
    };
  }, family);
  expect(loaded.faces.length).toBeGreaterThan(0);
  for (const face of loaded.faces) expect(face).toEqual({ family, status: "loaded" });
  expect(loaded.checked).toBe(true);
}

async function openHandoff(page: Page) {
  await page.goto("/");
  await page.getByRole("button", { name: "Get started", exact: true }).click();
  const setup = page.locator(".profile-setup");
  for (const [name, value] of [["name", "Fixture broker"], ["business", "Fixture agency"], ["website", "agency.be"]] as const) {
    await setup.locator(`input[name="${name}"]`).fill(value);
    await setup.locator('button[type="submit"]').click();
  }
  await setup.getByRole("button", { name: "Skip image", exact: true }).click();
  await expect(page.locator(".identity-handoff")).toBeVisible();
}

async function openImport(page: Page) {
  await openHandoff(page);
  await page.locator(".identity-handoff-save").click();
  await expect(page.locator(".identity-handoff-next")).toBeEnabled();
  await page.locator(".identity-handoff-next").click();
  await page.getByRole("button", { name: "Accept terms & publish profile", exact: true }).click();
  await expect(page.locator(".import-screen > .connect-card")).toBeVisible();
}

async function expectNoPublication(page: Page) {
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) =>
    ["save_profile", "publish_changes", "publish_nip05"].includes(command),
  ))).toEqual([]);
}

async function expectPrivateMasked(page: Page) {
  await expect(page.getByTestId("private-key")).toHaveCount(0);
  await expect(page.locator(".identity-handoff-words")).toHaveCount(0);
  await expect(page.locator("body")).not.toContainText(privateKey);
  await expect(page.locator("body")).not.toContainText(recoveryWords[0]!);
}

async function expectNoPrivateState(page: Page) {
  const data = await page.evaluate(async () => ({
    state: await (window as any).__TAURI_INTERNALS__.invoke("client_state"),
    storage: [JSON.stringify(sessionStorage), JSON.stringify(localStorage)],
  }));
  for (const value of [JSON.stringify(data.state), ...data.storage]) {
    expect(value).not.toContain(privateKey);
    expect(value).not.toContain(recoveryWords[0]);
    expect(value).not.toContain('"nsec"');
    expect(value).not.toContain('"recoveryPhrase"');
  }
}

async function expectApproval(page: Page, language: Language) {
  const card = page.locator(".wizard-card");
  await expect(card.getByRole("heading", { level: 2 })).toHaveText(translate(language, "keyTitle"));
  await expect(card.locator(".profile-approval-summary")).toBeVisible();
  await expect(card.locator(".profile-approval-summary input, .profile-approval-summary textarea, .profile-approval-summary select, .profile-approval-summary [contenteditable=true]")).toHaveCount(0);
  await expect(card.getByRole("checkbox")).toHaveCount(0);
  await expect(card.locator(".terms > p")).toHaveText([
    translate(language, "termsAsIs"), translate(language, "termsOwnership"), translate(language, "termsCc0"),
  ]);
  for (const term of await card.locator(".terms > p").all()) await expect(term).toBeVisible();
  await expect(card.getByRole("button", { name: translate(language, "finishOnboarding"), exact: true })).toBeEnabled();
  await expect(page.locator(".identity-handoff")).toHaveCount(0);
  await expectPrivateMasked(page);
}

test.beforeEach(async ({ page, baseURL }) => {
  await page.route("**/*", (route) =>
    new URL(route.request().url()).origin === new URL(baseURL!).origin
      ? route.continue()
      : route.abort(),
  );
  const initial: AppState = {
    languageChosen: false,
    nip05: { setup: "not-started", identifier: null, checkedAt: null, status: "unchecked", message: null },
    identity: { publicKey: null, npub: null, locked: false, keyExported: false },
    profile: null,
    settings: { ...defaultSettings(), language: "en" },
    termsAccepted: false,
    onboarded: false,
    listings: [], changes: [], deliveries: [], previews: {}, previewErrors: {}, scan: null,
  };
  await page.addInitScript(({ initial, privateKey, recoveryPhrase }: { initial: AppState; privateKey: string; recoveryPhrase: string }) => {
    const persistedState = sessionStorage.getItem("welcome-fixture-state");
    const state: AppState = persistedState ? JSON.parse(persistedState) : structuredClone(initial);
    const persisted = sessionStorage.getItem("welcome-fixture-settings");
    if (persisted) {
      state.settings = JSON.parse(persisted);
      state.languageChosen = true;
    }
    const calls: { command: string; args: Record<string, any> }[] = [];
    const control = {
      state, failSettings: false, missingLogin: false, loginOnboarded: false, loginTermsAccepted: false,
      cancelExport: false, holdReveal: false, recoveryPhraseAvailable: true,
    };
    const persist = () => sessionStorage.setItem("welcome-fixture-state", JSON.stringify(state));
    const clipboard: string[] = [];
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: {
      writeText: async (value: string) => { clipboard.push(value); },
    } });
    let finishReveal: (() => void) | undefined;
    let callbackId = 0;
    const callbacks = new Map<number, (event: unknown) => void>();
    const listeners = new Map<number, { event: string; handler: number }>();
    let progress: ScanProgress;
    let finishScan: ((state: AppState) => void) | undefined;
    function emitScan(values: Partial<ScanProgress>) {
      progress = { ...progress, ...values };
      for (const [id, listener] of listeners) {
        callbacks.get(listener.handler)?.({ event: listener.event, id, payload: structuredClone(progress) });
      }
    }
    Object.assign(window, {
      isTauri: true,
      __welcomeCalls: calls,
      __welcomeControl: control,
      __welcomeClipboard: clipboard,
      __welcomeReveal: {
        pending: () => !!finishReveal,
        release: () => { const finish = finishReveal; finishReveal = undefined; finish?.(); },
      },
      __welcomeScan: {
        emit: emitScan,
        listeners: () => listeners.size,
        finish: () => {
          emitScan({ phase: "complete", complete: true, message: "Fixture import complete" });
          state.scan = { pagesDiscovered: progress.pagesDiscovered, pagesScanned: progress.pagesScanned,
            listingPages: progress.listingPages, complete: true, errors: [] };
          persist();
          finishScan?.(structuredClone(state));
          finishScan = undefined;
        },
      },
      __TAURI_EVENT_PLUGIN_INTERNALS__: {
        unregisterListener: (_event: string, id: number) => listeners.delete(id),
      },
      __TAURI_INTERNALS__: {
        metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
        transformCallback: (handler: (event: unknown) => void) => {
          callbacks.set(++callbackId, handler);
          return callbackId;
        },
        invoke: async (command: string, args: Record<string, any> = {}) => {
          calls.push({ command, args: JSON.parse(JSON.stringify(args)) });
          if (command === "plugin:event|listen") {
            if (args.event !== "scan-progress" || args.target.kind !== "WebviewWindow" || args.target.label !== "main")
              throw "Incorrect scan event target";
            listeners.set(args.handler, { event: args.event, handler: args.handler });
            return args.handler;
          }
          if (command === "plugin:event|unlisten") {
            listeners.delete(args.eventId);
            return;
          }
          if (command === "client_state") return structuredClone(state);
          if (command === "save_settings") {
            if (control.failSettings) throw "Settings could not be saved";
            state.settings = structuredClone(args.settings);
            state.languageChosen = true;
            sessionStorage.setItem("welcome-fixture-settings", JSON.stringify(state.settings));
            persist();
            return structuredClone(state);
          }
          if (command === "create_identity") {
            state.identity = { publicKey: "a".repeat(64), npub: "npub-welcome-fixture", locked: false, keyExported: false };
            persist();
            return structuredClone(state);
          }
          if (command === "reveal_identity") {
            if (args.publicKey !== state.identity.publicKey) throw "Incorrect identity reveal target";
            const response: IdentityReveal = {
              publicKey: state.identity.publicKey!, npub: state.identity.npub!, nsec: privateKey,
              recoveryPhrase: control.recoveryPhraseAvailable ? recoveryPhrase : null,
            };
            if (control.holdReveal) await new Promise<void>((resolve) => { finishReveal = resolve; });
            return response;
          }
          if (command === "abandon_pending_identity") {
            if (Object.keys(args).length || !state.identity.creationPending) throw "No pending identity to abandon";
            state.identity = { publicKey: null, npub: null, locked: false, keyExported: false, creationPending: false };
            persist();
            return structuredClone(state);
          }
          if (command === "login_identity" && !control.missingLogin) {
            if (!args.secret?.trim()) throw "A fixture secret is required";
            // Only public fixture data is returned; no real key is parsed or generated.
            state.identity = { publicKey: "b".repeat(64), npub: "npub-login-fixture", locked: false, keyExported: false };
            state.profile = control.loginOnboarded
              ? { name: "Returning broker", businessName: "Fixture agency", website: "https://agency.be", phone: "", picture: null }
              : null;
            state.onboarded = control.loginOnboarded;
            state.termsAccepted = control.loginTermsAccepted;
            persist();
            return structuredClone(state);
          }
          if (command === "export_key") {
            if (control.cancelExport) return false;
            state.identity.keyExported = true;
            persist();
            return true;
          }
          if (command === "save_profile") {
            if (!("pictureAttachment" in args)) throw "Missing explicit picture attachment argument";
            state.profile = structuredClone(args.profile);
            state.termsAccepted = args.acceptTerms;
            state.onboarded = true;
            state.deliveries = [{ id: "welcome-profile", kind: "profile", title: "Broker profile", status: "accepted", error: null, eventId: "welcome-profile" }];
            persist();
            return structuredClone(state);
          }
          if (command === "load_listings") return structuredClone(state);
          if (command === "scan_website") {
            if (!listeners.size) throw "Subscribe to scan progress before importing";
            progress = {
              scanId: args.scanId, phase: "robots", currentUrl: args.url, sitemapsRead: 0,
              pagesDiscovered: 1, pagesScanned: 0, listingPages: 0, uniqueListings: 0, errors: 0,
              thumbnailsProcessed: 0, thumbnailsTotal: 0, interpreted: 0, interpretationTotal: 0,
              complete: null, message: "Fixture checking source", lastError: null,
            };
            emitScan({});
            return new Promise<AppState>((resolve) => { finishScan = resolve; });
          }
          throw `Unexpected welcome IPC command: ${command}`;
        },
      },
    });
  }, { initial, privateKey, recoveryPhrase: recoveryWords.join(" ") });
});

test("welcome has one header language selector, localized actions, black text and reduced motion at 320, 390 and desktop widths", async ({ page }, testInfo) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome!", exact: true })).toBeVisible();
  await expectHeader(page);
  await expect(page.locator(".workflow-steps")).toHaveCount(0);
  await expect(page.locator(".topbar .wordmark")).toBeVisible();
  const language = page.locator(".topbar .language-picker");
  expect(await language.locator("option").evaluateAll((options) => options.map((option) => (option as HTMLOptionElement).value))).toEqual(["en", "nl", "fr", "de"]);
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    for (const [code, title, action] of [
      ["en", "Welcome!", "Get started"],
      ["nl", "Welkom!", "Aan de slag"],
      ["fr", "Bienvenue !", "Commencer"],
      ["de", "Willkommen!", "Loslegen"],
    ] as const) {
      await language.focus();
      await language.press(code[0]!);
      await expect(language).toHaveValue(code);
      await expect(page.locator("html")).toHaveAttribute("lang", code);
      await expect(page.locator(".welcome-screen h1")).toHaveText(title);
      await expectPageHeading(page.locator(".welcome-screen h1"));
      await expect(page.locator(".welcome-screen h1")).toHaveCSS("font-family", /^["']?La Belle Aurore["']?(?:,|$)/);
      await expect(page.locator(".welcome-actions button")).toHaveText(action);
      await expect(page.locator(".header-login")).toHaveText(translate(code, "login"));
      for (const selector of [".welcome-screen h1", ".welcome-copy .lead", ".topbar .language-picker", ".header-login", ".welcome-actions button", ".privacy-line"]) {
        await expect(page.locator(selector)).toHaveCSS("color", "rgb(0, 0, 0)");
      }
      for (const selector of [".welcome-copy", ".welcome-actions", ".welcome-screen .splash-art"]) {
        await expect(page.locator(selector)).toHaveCSS("animation-name", "none");
      }
      await expectFits(page.locator(".welcome-screen"));
      await expectHeader(page);
      await expectFits(page.locator("html"));
      if (code === "en") await page.screenshot({ path: testInfo.outputPath(`welcome-${width}.png`), fullPage: true });
      await language.press("Tab");
      if (await page.locator(".header-login").evaluate((element) => element === document.activeElement)) {
        await page.keyboard.press("Tab");
      }
      await expect(page.locator(".welcome-actions button")).toBeFocused();
    }
  }
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
});

test("Get started saves the chosen language before creating one identity and restores profile setup on restart", async ({ page }) => {
  await page.goto("/");
  await page.locator(".topbar .language-picker").selectOption("fr");
  await page.getByRole("button", { name: "Commencer", exact: true }).click();
  await expect(page.locator(".welcome-screen")).toHaveCount(0);
  await expect(page.locator(".profile-setup h2")).toHaveText(profileSetupCopy("fr", "nameHeading"));
  await expectPageHeading(page.locator(".profile-setup h2"));
  await expect(page.locator(".language-picker")).toHaveValue("fr");
  await expect(page.locator('.profile-setup input[name="name"]')).toBeFocused();
  await expect(page.locator(".new-key-panel, .segmented")).toHaveCount(0);
  await expectHeader(page, false);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state", "save_settings", "create_identity"]);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "save_settings").map(({ args }: { args: unknown }) => args))).toEqual([{ settings: { ...defaultSettings(), language: "fr" } }]);
  await page.reload();
  await expect(page.locator(".welcome-screen")).toHaveCount(0);
  await expect(page.locator(".profile-setup h2")).toHaveText(profileSetupCopy("fr", "nameHeading"));
  await expectPageHeading(page.locator(".profile-setup h2"));
  await expect(page.locator('.profile-setup input[name="name"]')).toBeFocused();
  await expect(page.locator(".topbar .language-picker")).toHaveValue("fr");
  await expectHeader(page, false);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
});

test("first use suggests the device language without a location lookup or automatic save", async ({ page, baseURL }) => {
  const external: string[] = [];
  page.on("request", (request) => {
    if (new URL(request.url()).origin !== new URL(baseURL!).origin) external.push(request.url());
  });
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "languages", { get: () => ["fr-BE", "nl-BE"] });
    Object.defineProperty(navigator, "language", { get: () => "fr-BE" });
  });
  await page.goto("/");
  await expect(page.locator(".topbar .language-picker")).toHaveValue("fr");
  await expect(page.locator(".welcome-screen h1")).toHaveText("Bienvenue !");
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
  expect(external).toEqual([]);
});

for (const [zone, expected] of [["Europe/Paris", "fr"], ["Europe/Brussels", "en"]]) {
  test(`first use handles the coarse timezone hint ${zone}`, async ({ page }) => {
    await page.addInitScript((zone) => {
      Object.defineProperty(navigator, "languages", { get: () => ["es-ES"] });
      Object.defineProperty(navigator, "language", { get: () => "es-ES" });
      const original = Intl.DateTimeFormat.prototype.resolvedOptions;
      Intl.DateTimeFormat.prototype.resolvedOptions = function () {
        return { ...original.call(this), timeZone: zone };
      };
    }, zone!);
    await page.goto("/");
    await expect(page.locator(".topbar .language-picker")).toHaveValue(expected!);
    expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
  });
}

test("a saved Dutch choice takes precedence over French device preferences", async ({ page }) => {
  await page.goto("/");
  await page.evaluate((settings) => sessionStorage.setItem("welcome-fixture-settings", JSON.stringify(settings)), {
    ...defaultSettings(), language: "nl",
  });
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "languages", { get: () => ["fr-BE"] });
    Object.defineProperty(navigator, "language", { get: () => "fr-BE" });
  });
  await page.reload();
  await expect(page.locator(".topbar .language-picker")).toHaveValue("nl");
  await expect(page.locator(".welcome-screen h1")).toHaveText("Welkom!");
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
});

for (const language of ["en", "nl", "fr", "de"] as const) {
  test(`header login in ${language} opens a separate keyboard dialog and Cancel and Escape clear secrets without IPC`, async ({ page }, testInfo) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("/");
    await page.locator(".topbar .language-picker").selectOption(language);
    const login = page.locator(".topbar .header-login");
    await expect(login).toHaveText(translate(language, "login"));
    await login.focus();
    await login.press("Enter");
    const dialog = page.getByRole("dialog", { name: translate(language, "identityTitle"), exact: true });
    await expect(dialog).toBeVisible();
    await expect(page.getByRole("dialog")).toHaveCount(1);
    await expect(dialog).toHaveAttribute("aria-modal", "true");
    await expect(dialog.getByRole("heading", { level: 2 })).toHaveText(translate(language, "identityTitle"));
    if (language === "en") await expect(dialog.locator("h2")).toHaveText("Use an existing identity key");
    await expect(page.locator(".wizard-card, .workflow-steps, .new-key-panel, .segmented")).toHaveCount(0);
    await expect(page.locator(".welcome-screen")).toBeVisible();
    const secret = dialog.getByLabel(translate(language, "secretLabel"), { exact: true });
    const passphrase = dialog.getByLabel(translate(language, "passphrase"), { exact: true });
    await expect(secret).toHaveAttribute("name", "secret");
    await expect(secret).toHaveAttribute("required");
    await expect(secret).toBeFocused();
    await expect(passphrase).toHaveAttribute("type", "password");
    await expect(passphrase).not.toHaveAttribute("required");
    const rootFont = await page.locator("html").evaluate((element) => getComputedStyle(element).fontFamily);
    expect(rootFont).toContain("sans-serif");
    await expect(secret).toHaveCSS("font-family", rootFont);
    await expect(passphrase).toHaveCSS("font-family", rootFont);
    if (language === "en") await page.screenshot({ path: testInfo.outputPath("identity-login.png"), fullPage: true });
    await secret.fill("browser-fixture-secret-not-a-key");
    await dialog.locator("summary").focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Tab");
    await expect(passphrase).toBeFocused();
    await passphrase.fill("browser-fixture-passphrase");
    await expect(dialog.getByRole("button", { name: translate(language, "login"), exact: true })).toBeVisible();
    const controls = dialog.locator("button:visible, input:visible, textarea:visible, select:visible, summary:visible");
    await controls.first().focus();
    await page.keyboard.press("Shift+Tab");
    await expect(controls.last()).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(controls.first()).toBeFocused();
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expectFits(dialog);
      await expectFits(dialog.getByRole("heading", { level: 2 }));
      await expectFits(secret);
      await expectFits(passphrase);
      for (const control of await dialog.getByRole("button").all()) await expectFits(control);
      await expectHeader(page);
      await expectFits(page.locator("html"));
    }
    await dialog.getByRole("button", { name: translate(language, "cancel"), exact: true }).focus();
    await page.keyboard.press("Enter");
    await expect(dialog).toHaveCount(0);
    await expect(login).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(secret).toHaveValue("");
    await expect(passphrase).toHaveValue("");
    await secret.fill("another-browser-fixture-secret");
    await dialog.locator("summary").press("Enter");
    await passphrase.fill("another-fixture-passphrase");
    await passphrase.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(login).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(secret).toHaveValue("");
    await expect(passphrase).toHaveValue("");
    await secret.press("Escape");
    await expect(login).toBeFocused();
    expect(await page.evaluate(() => sessionStorage.getItem("welcome-fixture-settings"))).toBeNull();
    expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
  });
}

for (const [label, onboarded, termsAccepted] of [
  ["completed with terms", true, true],
  ["completed without terms", true, false],
  ["unfinished with terms", false, true],
  ["unfinished without terms", false, false],
] as const) {
  test(`keyboard login saves language and routes an identity ${label} without automatic backup or publication`, async ({ page }) => {
    await page.goto("/");
    await page.locator(".topbar .language-picker").selectOption("nl");
    await page.evaluate(({ onboarded, termsAccepted }) => {
      Object.assign((window as any).__welcomeControl, { loginOnboarded: onboarded, loginTermsAccepted: termsAccepted });
    }, { onboarded, termsAccepted });
    await page.locator(".header-login").press("Enter");
    const dialog = page.getByRole("dialog");
    const submit = dialog.getByRole("button", { name: "Inloggen", exact: true });
    await submit.press("Enter");
    await expect(dialog.locator('textarea[name="secret"]')).toBeFocused();
    expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
    await dialog.locator('textarea[name="secret"]').fill("browser-fixture-secret-not-a-key");
    const passphrase = onboarded && termsAccepted ? "browser-fixture-passphrase" : "";
    if (passphrase) {
      await dialog.locator("summary").press("Enter");
      await dialog.locator('input[name="passphrase"]').fill(passphrase);
    }
    await submit.press("Enter");
    await expect(dialog).toHaveCount(0);
    await expectHeader(page, false);
    await expect(page.locator(".topbar .language-picker")).toHaveValue("nl");
    await expect(page.locator("html")).toHaveAttribute("lang", "nl");
    if (onboarded && termsAccepted) {
      await expect(page.getByRole("heading", { name: translate("nl", "listingsTitle"), exact: true })).toBeVisible();
      await expectPageHeading(page.getByRole("heading", { name: translate("nl", "listingsTitle"), exact: true }));
      await expect(page.locator(".portfolio")).toBeVisible();
      await expect(page.locator(".onboarding, .connect-card")).toHaveCount(0);
    } else {
      await expect(page.locator(".profile-setup h2")).toHaveText(profileSetupCopy("nl", "nameHeading"));
      await expectPageHeading(page.locator(".profile-setup h2"));
      await expect(page.locator('.profile-setup input[name="name"]')).toBeFocused();
      await expect(page.locator('.profile-setup input[name="name"]')).toHaveValue(onboarded ? "Returning broker" : "");
      await expect(page.locator(".portfolio, .connect-card, .new-key-panel, .segmented")).toHaveCount(0);
    }
    expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("welcome-fixture-settings")!).language)).toBe("nl");
    expect(await page.evaluate(() => (window as any).__welcomeCalls)).toEqual([
      { command: "client_state", args: {} },
      { command: "save_settings", args: { settings: { ...defaultSettings(), language: "nl" } } },
      { command: "login_identity", args: { secret: "browser-fixture-secret-not-a-key", passphrase } },
    ]);
  });
}

test("failed login language persistence never invokes login_identity and can be cancelled", async ({ page }) => {
  await page.goto("/");
  await page.locator(".topbar .language-picker").selectOption("de");
  await page.evaluate(() => { (window as any).__welcomeControl.failSettings = true; });
  await page.locator(".header-login").press("Enter");
  const dialog = page.getByRole("dialog");
  await dialog.locator('textarea[name="secret"]').fill("browser-fixture-secret-not-a-key");
  await dialog.getByRole("button", { name: "Anmelden", exact: true }).press("Enter");
  await expect(page.getByRole("alert")).toContainText("Settings could not be saved");
  await expect(dialog).toBeVisible();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command !== "client_state").map(({ command }: { command: string }) => command))).toEqual(["save_settings"]);
  expect(await page.evaluate(() => sessionStorage.getItem("welcome-fixture-settings"))).toBeNull();
  await dialog.getByRole("button", { name: translate("de", "cancel"), exact: true }).press("Enter");
  await expect(page.locator(".header-login")).toBeFocused();
  await expect(page.locator(".topbar .language-picker")).toHaveValue("de");
  await expect(page.locator(".welcome-screen")).toBeVisible();
});

test("an unavailable login_identity handler surfaces an error without creating a key and supports retry", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => { (window as any).__welcomeControl.missingLogin = true; });
  await page.locator(".header-login").press("Enter");
  const dialog = page.getByRole("dialog");
  await dialog.locator('textarea[name="secret"]').fill("browser-fixture-secret-not-a-key");
  await dialog.getByRole("button", { name: "Log in", exact: true }).press("Enter");
  await expect(page.getByRole("alert")).toContainText("Unexpected welcome IPC command: login_identity");
  await expect(dialog).toBeVisible();
  await expect(page.locator(".wizard-card, .workflow-steps")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command !== "client_state").map(({ command }: { command: string }) => command))).toEqual(["save_settings", "login_identity"]);
  await dialog.getByRole("button", { name: "Cancel", exact: true }).press("Enter");
  await expect(page.locator(".header-login")).toBeFocused();
  await page.evaluate(() => { (window as any).__welcomeControl.missingLogin = false; });
  await page.keyboard.press("Enter");
  await expect(dialog.locator('textarea[name="secret"]')).toHaveValue("");
  await expect(dialog.locator('input[name="passphrase"]')).toHaveValue("");
  await dialog.locator('textarea[name="secret"]').fill("browser-fixture-secret-not-a-key");
  await dialog.getByRole("button", { name: "Log in", exact: true }).press("Enter");
  await expect(dialog).toHaveCount(0);
  await expect(page.locator('.profile-setup input[name="name"]')).toBeFocused();
  await expectHeader(page, false);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => ["create_identity", "save_profile", "publish_changes", "publish_nip05", "export_key"].includes(command)))).toEqual([]);
});

test("failed language persistence keeps welcome and its selection available for retry", async ({ page }) => {
  await page.goto("/");
  await page.locator(".topbar .language-picker").selectOption("de");
  await page.evaluate(() => { (window as any).__welcomeControl.failSettings = true; });
  await page.getByRole("button", { name: "Loslegen", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("Settings could not be saved");
  await expect(page.locator(".welcome-screen h1")).toHaveText("Willkommen!");
  await expect(page.locator(".topbar .language-picker")).toHaveValue("de");
  await expect(page.getByRole("button", { name: "Loslegen", exact: true })).toBeEnabled();
  await expect(page.locator(".wizard-card")).toHaveCount(0);
  await expect(page.locator(".workflow-steps")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.some(({ command }: { command: string }) => command === "create_identity"))).toBe(false);
  await page.evaluate(() => { (window as any).__welcomeControl.failSettings = false; });
  await page.getByRole("button", { name: "Loslegen", exact: true }).click();
  await expect(page.locator(".profile-setup h2")).toHaveText(profileSetupCopy("de", "nameHeading"));
  await expectPageHeading(page.locator(".profile-setup h2"));
  await expect(page.locator('.profile-setup input[name="name"]')).toBeFocused();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "save_settings"))).toHaveLength(2);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "create_identity"))).toHaveLength(1);
});

test("Back from the first profile field returns to welcome and Continue resumes the same key and draft", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Get started", exact: true }).press("Enter");
  const setup = page.locator(".profile-setup");
  for (const [name, value] of [["name", "Draft broker"], ["business", "Draft agency"], ["website", "agency.be"]] as const) {
    await setup.locator(`input[name="${name}"]`).fill(value);
    await setup.locator('button[type="submit"]').press("Enter");
  }
  const key = await page.evaluate(() => JSON.parse(sessionStorage.getItem("welcome-fixture-state")!).identity);
  for (let index = 0; index < 3; index++) await setup.getByRole("button", { name: "Back", exact: true }).click();
  await expect(setup.locator('input[name="name"]')).toHaveValue("Draft broker");
  await setup.getByRole("button", { name: "Back", exact: true }).press("Enter");
  await expect(page.locator(".welcome-screen")).toBeVisible();
  await expectPageHeading(page.locator(".welcome-screen h1"));
  await expect(page.locator(".wizard-card, .workflow-steps")).toHaveCount(0);
  await expect(page.locator(".welcome-actions button")).toHaveText("Continue");
  await expectHeader(page, false);
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("welcome-fixture-state")!).identity)).toEqual(key);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state", "save_settings", "create_identity"]);
  await page.getByRole("button", { name: "Continue", exact: true }).press("Enter");
  await expect(setup.getByRole("heading", { level: 2 })).toHaveText(profileSetupCopy("en", "nameHeading"));
  await expectPageHeading(setup.getByRole("heading", { level: 2 }));
  await expect(setup.locator('input[name="name"]')).toBeFocused();
  for (const [name, value] of [["name", "Draft broker"], ["business", "Draft agency"], ["website", "https://agency.be"]] as const) {
    await expect(setup.locator(`input[name="${name}"]`)).toHaveValue(value);
    await setup.locator('button[type="submit"]').press("Enter");
  }
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("welcome-fixture-state")!).identity)).toEqual(key);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state", "save_settings", "create_identity", "save_settings"]);
});

for (const hasPhrase of [true, false]) {
  test(`private details are masked until native reveal with ${hasPhrase ? "24 synthetic words" : "no recovery phrase"} and never enter AppState or storage`, async ({ page }) => {
    await openHandoff(page);
    const handoff = page.locator(".identity-handoff");
    await expectPrivateMasked(page);
    await expect(handoff.locator(".identity-handoff-mask")).toHaveCount(2);
    expect(await page.evaluate(() => (window as any).__welcomeCalls.some(({ command }: { command: string }) => command === "reveal_identity"))).toBe(false);
    await page.evaluate((hasPhrase) => { (window as any).__welcomeControl.recoveryPhraseAvailable = hasPhrase; }, hasPhrase);
    await handoff.getByRole("button", { name: "Reveal private details", exact: true }).click();
    await expect(handoff.getByTestId("private-key")).toHaveText(privateKey);
    if (hasPhrase) await expect(handoff.locator(".identity-handoff-words li")).toHaveText(recoveryWords.map((word, index) => `${index + 1}${word}`));
    else {
      await expect(handoff.locator(".identity-handoff-words")).toHaveCount(0);
      await expect(handoff.locator(".identity-handoff-unavailable")).toHaveText(identityHandoffCopy("en", "unavailablePhrase"));
    }
    expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "reveal_identity")))
      .toEqual([{ command: "reveal_identity", args: { publicKey: "a".repeat(64) } }]);
    await expectNoPrivateState(page);
    await expectNoPublication(page);
    await handoff.getByRole("button", { name: "Hide private details", exact: true }).click();
    await expectPrivateMasked(page);
    await expect(handoff.locator(".identity-handoff-mask")).toHaveCount(2);
  });
}

test("revealed private details hide after 60 seconds, on window blur and on navigation", async ({ page }) => {
  await page.clock.install();
  await openHandoff(page);
  const handoff = page.locator(".identity-handoff");
  const reveal = handoff.getByRole("button", { name: "Reveal private details", exact: true });
  await reveal.click();
  await expect(handoff.getByTestId("private-key")).toBeVisible();
  await page.clock.fastForward(59_000);
  await expect(handoff.getByTestId("private-key")).toBeVisible();
  await page.clock.fastForward(1_000);
  await expectPrivateMasked(page);
  await reveal.click();
  await expect(handoff.getByTestId("private-key")).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await expectPrivateMasked(page);
  await reveal.click();
  await expect(handoff.getByTestId("private-key")).toBeVisible();
  await handoff.getByRole("button", { name: "Back", exact: true }).click();
  await expect(page.locator(".profile-setup")).toBeVisible();
  await expectPrivateMasked(page);
  await expectNoPrivateState(page);
  await expectNoPublication(page);
});

test("a late native reveal cannot repopulate a handoff after navigating away and returning", async ({ page }) => {
  await openHandoff(page);
  await page.evaluate(() => { (window as any).__welcomeControl.holdReveal = true; });
  const handoff = page.locator(".identity-handoff");
  await handoff.getByRole("button", { name: "Reveal private details", exact: true }).click();
  await expect(handoff.locator(".identity-handoff-private")).toHaveAttribute("aria-busy", "true");
  await expect.poll(() => page.evaluate(() => (window as any).__welcomeReveal.pending())).toBe(true);
  await handoff.getByRole("button", { name: "Back", exact: true }).click();
  const setup = page.locator(".profile-setup");
  for (const [name, value] of [["name", "Fixture broker"], ["business", "Fixture agency"], ["website", "https://agency.be"]] as const) {
    await expect(setup.locator(`input[name="${name}"]`)).toHaveValue(value);
    await setup.locator('button[type="submit"]').click();
  }
  await setup.getByRole("button", { name: "Skip image", exact: true }).click();
  await expect(handoff).toBeVisible();
  await page.evaluate(() => { (window as any).__welcomeReveal.release(); });
  await expectPrivateMasked(page);
  await expect(handoff.locator(".identity-handoff-mask")).toHaveCount(2);
  await expect(handoff.locator(".identity-handoff-private")).toHaveAttribute("aria-busy", "false");
  await page.evaluate(() => { (window as any).__welcomeControl.holdReveal = false; });
  await handoff.getByRole("button", { name: "Reveal private details", exact: true }).click();
  await expect(handoff.getByTestId("private-key")).toHaveText(privateKey);
  await expectNoPrivateState(page);
  await expectNoPublication(page);
});

test("Copy public key copies only npub even while private details are revealed", async ({ page }) => {
  await openHandoff(page);
  const handoff = page.locator(".identity-handoff");
  const copy = handoff.getByRole("button", { name: "Copy public key", exact: true });
  await copy.click();
  await handoff.getByRole("button", { name: "Reveal private details", exact: true }).click();
  await expect(handoff.getByTestId("private-key")).toHaveText(privateKey);
  await copy.click();
  await expect(handoff.getByRole("status").filter({ hasText: "Public key copied." })).toBeVisible();
  expect(await page.evaluate(() => (window as any).__welcomeClipboard)).toEqual(["npub-welcome-fixture", "npub-welcome-fixture"]);
  await expect(handoff.getByRole("button", { name: /copy/i })).toHaveCount(1);
  await expectNoPrivateState(page);
  await expectNoPublication(page);
});

test("cancelling native backup blocks Continue; saving, reviewing and going Back never accepts terms or publishes", async ({ page }) => {
  await openHandoff(page);
  const handoff = page.locator(".identity-handoff");
  await page.evaluate(() => { (window as any).__welcomeControl.cancelExport = true; });
  await handoff.getByRole("button", { name: "Save private backup", exact: true }).click();
  await expect(handoff.getByRole("button", { name: "Save private backup", exact: true })).toBeEnabled();
  await expect(handoff.locator(".identity-handoff-next")).toBeDisabled();
  await expect(handoff.getByRole("status").filter({ hasText: identityHandoffCopy("en", "backupNeeded") })).toBeVisible();
  expect(await page.evaluate(() => (window as any).__welcomeControl.state.identity.keyExported)).toBe(false);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "export_key")))
    .toEqual([{ command: "export_key", args: {} }]);
  await expect(page.locator(".profile-approval-summary")).toHaveCount(0);
  await expectNoPublication(page);
  await page.evaluate(() => { (window as any).__welcomeControl.cancelExport = false; });
  await handoff.getByRole("button", { name: "Save private backup", exact: true }).click();
  await expect(handoff.locator(".identity-handoff-next")).toBeEnabled();
  await handoff.locator(".identity-handoff-next").click();
  await expectApproval(page, "en");
  await page.locator(".wizard-card").getByRole("button", { name: "Back", exact: true }).click();
  await expect(handoff).toBeVisible();
  await expect(handoff.locator(".identity-handoff-next")).toBeEnabled();
  await expect(handoff.getByRole("checkbox")).toHaveCount(0);
  await expectPrivateMasked(page);
  await handoff.getByRole("button", { name: "Back", exact: true }).click();
  await expect(page.locator('.profile-setup input[name="name"]')).toHaveValue("Fixture broker");
  await expectNoPublication(page);
  expect(await page.evaluate(() => ({
    termsAccepted: (window as any).__welcomeControl.state.termsAccepted,
    onboarded: (window as any).__welcomeControl.state.onboarded,
    profile: (window as any).__welcomeControl.state.profile,
  }))).toEqual({ termsAccepted: false, onboarded: false, profile: null });
});

test("first import is compact and vertically centered, with one ownership checkbox and an editable collapsed source", async ({ page }) => {
  await openImport(page);
  const connect = page.locator(".import-screen > .connect-card");
  const form = connect.locator(".listing-import-form");
  const source = form.locator("details.import-source");
  const input = source.locator('input[name="source-url"]');
  const consent = form.getByRole("checkbox", { name: listingImportCopy("en", "consent"), exact: true });
  const start = form.getByRole("button", { name: "Start import", exact: true });
  await expect(connect.getByRole("heading", { level: 2 })).toHaveText("Import your listings");
  await expect(connect.locator("form")).toHaveCount(1);
  await expect(source).not.toHaveAttribute("open");
  await expect(source.locator("summary")).toContainText("agency.be");
  await expect(input).toHaveValue("https://agency.be");
  await expect(input).not.toBeVisible();
  await expect(input).not.toHaveAttribute("readonly");
  await expect(page.getByRole("checkbox")).toHaveCount(1);
  await expect(consent).toHaveAttribute("name", "consent");
  await expect(consent).not.toBeChecked();
  await expect(start).toHaveClass(/\bprimary\b/);
  await expect(start).toBeDisabled();
  await expect(connect.locator(".skip-button")).toHaveClass(/\btext-button\b/);
  await expect(connect.locator(".skip-button")).not.toHaveClass(/\bprimary\b/);
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectSingleContentRail(page, connect);
    const geometry = await connect.evaluate((element) => {
      const bounds = element.getBoundingClientRect();
      const main = element.closest("main")!.getBoundingClientRect();
      return { width: bounds.width, height: bounds.height, mainHeight: main.height,
        center: bounds.top + bounds.height / 2, mainCenter: main.top + main.height / 2 };
    });
    expect(geometry.width).toBeLessThanOrEqual(560);
    expect(geometry.height).toBeLessThan(geometry.mainHeight);
    expect(Math.abs(geometry.center - geometry.mainCenter)).toBeLessThanOrEqual(2);
    await expectFits(page.locator("html"));
  }
  await consent.check();
  await expect(start).toBeEnabled();
  await source.locator("summary").click();
  await expect(input).toBeVisible();
  await input.fill("https://other-agency.be/listings");
  await expect(consent).not.toBeChecked();
  await expect(start).toBeDisabled();
  await expect(source.locator("summary")).toContainText("other-agency.be");
  await expect(form.locator(".import-source-help")).toHaveText(listingImportCopy("en", "sourceHelp"));
  await input.fill("http://localhost");
  await expect(source).toHaveAttribute("open", "");
  await expect(input).toHaveAttribute("aria-invalid", "true");
  await expect(form.getByRole("alert")).toHaveText(listingImportCopy("en", "sourceInvalid"));
  await expect(start).toBeDisabled();
  expect(await page.evaluate(() => (window as any).__welcomeControl.state.profile.website)).toBe("https://agency.be");
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "scan_website"))).toEqual([]);
});

test("Start import subscribes to native scan events and returns to private review without publishing listings", async ({ page }) => {
  await openImport(page);
  const form = page.locator(".import-screen .listing-import-form");
  await form.locator('input[name="consent"]').check();
  await form.getByRole("button", { name: "Start import", exact: true }).click();
  await expect(page.getByRole("dialog").locator(".scan-progress")).toBeVisible();
  expect(await page.evaluate(() => (window as any).__welcomeScan.listeners())).toBe(1);
  const scans = await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "scan_website"));
  expect(scans).toEqual([{ command: "scan_website", args: { url: "https://agency.be", scanId: expect.any(String) } }]);
  await page.evaluate(() => { (window as any).__welcomeScan.emit({
    phase: "page", pagesDiscovered: 4, pagesScanned: 2, listingPages: 0, message: "Fixture scanning pages",
  }); });
  await expect(page.getByRole("progressbar")).toHaveAttribute("value", "2");
  await expect(page.getByRole("progressbar")).toHaveAttribute("max", "4");
  await page.evaluate(() => { (window as any).__welcomeScan.finish(); });
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator(".portfolio")).toBeVisible();
  await expect.poll(() => page.evaluate(() => (window as any).__welcomeScan.listeners())).toBe(0);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => ["publish_changes", "publish_nip05"].includes(command)))).toEqual([]);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "save_profile"))).toHaveLength(1);
});

test("quiet Skip loads existing listings without source ownership consent or a scan", async ({ page }) => {
  await openImport(page);
  await expect(page.locator('.import-screen input[name="consent"]')).not.toBeChecked();
  await page.locator(".import-screen .skip-button").click();
  await expect(page.locator(".portfolio")).toBeVisible();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) =>
    ["load_listings", "scan_website", "publish_changes"].includes(command),
  ))).toEqual([{ command: "load_listings", args: {} }]);
});

test("first identity uses local fonts and separates private backup from explicit public approval", async ({ page, baseURL }) => {
  const fontRequests: Request[] = [];
  const external: string[] = [];
  page.on("request", (request) => {
    if (request.resourceType() === "font") fontRequests.push(request);
    if (new URL(request.url()).origin !== new URL(baseURL!).origin) external.push(request.url());
  });
  await page.goto("/");
  await expectLoadedHeadingFont(page.locator(".welcome-screen h1"), "La Belle Aurore");
  await page.getByRole("button", { name: "Get started", exact: true }).click();
  const card = page.locator(".wizard-card");
  await expectLoadedHeadingFont(card.locator(".profile-setup h2"), "Cormorant Garamond");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectSingleContentRail(page, card);
    await expectHeader(page, false);
    await expectFits(page.locator("html"));
  }
  await expect(card.locator(".new-key-panel, .segmented, textarea[name='secret']")).toHaveCount(0);
  await expect(card.getByRole("heading", { name: profileSetupCopy("en", "nameHeading"), exact: true })).toBeVisible();
  await expect(card.locator('input[name="name"]')).toBeFocused();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state", "save_settings", "create_identity"]);
  await card.locator('input[name="name"]').fill("Fixture broker");
  await card.getByRole("button", { name: "Continue", exact: true }).click();
  await card.locator('input[name="business"]').fill("Fixture agency");
  await card.getByRole("button", { name: "Continue", exact: true }).click();
  await expect(card.locator('input[name="website"]')).toHaveAttribute("required");
  await card.getByRole("button", { name: "Continue", exact: true }).click();
  await expect(card.locator(".profile-setup-counter")).toHaveText("Profile 3 of 4");
  await expect(card.locator('input[name="website"]')).toBeFocused();
  await card.locator('input[name="website"]').fill("agency.be");
  await card.getByRole("button", { name: "Continue", exact: true }).click();
  await expect(card.locator(".profile-setup-counter")).toHaveText("Profile 4 of 4");
  await card.getByRole("button", { name: "Use an image link", exact: true }).click();
  await card.locator('input[name="picture"]').fill("https://agency.be/skipped-logo.jpg");
  await expect(card.locator('button[type="submit"]')).toHaveAccessibleName("Secure identity key");
  await card.getByRole("button", { name: "Skip image", exact: true }).click();
  const handoff = card.locator(".identity-handoff");
  await expect(handoff.getByRole("heading", { level: 2 })).toHaveText(identityHandoffCopy("en", "heading"));
  await expectLoadedHeadingFont(handoff.locator("h2"), "Cormorant Garamond");
  await expect(handoff.getByRole("checkbox")).toHaveCount(0);
  await expectPrivateMasked(page);
  await expect(handoff.locator(".identity-handoff-next")).toHaveAccessibleName("Continue to public review");
  await expect(handoff.locator(".identity-handoff-next")).toBeDisabled();
  await expect(handoff.getByRole("button", { name: "Accept terms & publish profile", exact: true })).toHaveCount(0);
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectSingleContentRail(page, card);
    await expectHeader(page, false);
    await expectFits(page.locator("html"));
  }
  await expectNoPublication(page);
  await handoff.getByRole("button", { name: "Save private backup", exact: true }).click();
  await expect(handoff.getByRole("status").filter({ hasText: identityHandoffCopy("en", "backupSaved") })).toBeVisible();
  await expect(handoff.locator(".identity-handoff-next")).toBeEnabled();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "export_key")))
    .toEqual([{ command: "export_key", args: {} }]);
  await expectNoPublication(page);
  expect(await page.evaluate(() => (window as any).__welcomeControl.state.termsAccepted)).toBe(false);
  await handoff.locator(".identity-handoff-next").click();
  await expectApproval(page, "en");
  await expect(card.locator(".account-heading h2")).toHaveText("Review your public profile");
  await expect(card.locator(".profile-approval-summary")).toContainText("Fixture broker");
  await expect(card.locator(".profile-approval-summary")).toContainText("Fixture agency");
  await expect(card.locator(".profile-approval-summary")).toContainText("https://agency.be");
  await expect(card.locator(".profile-approval-summary")).not.toContainText("skipped-logo.jpg");
  await expectNoPublication(page);
  expect(await page.evaluate(() => (window as any).__welcomeControl.state.termsAccepted)).toBe(false);
  const publish = card.getByRole("button", { name: "Accept terms & publish profile", exact: true });
  await publish.click();
  const connect = page.locator(".import-screen > .connect-card");
  await expect(connect).toBeVisible();
  await expect(connect.getByRole("heading", { name: "Import your listings", exact: true })).toBeVisible();
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectSingleContentRail(page, connect);
    await expectHeader(page, false);
    await expectFits(page.locator("html"));
  }
  await expect(connect.locator('input[name="source-url"]')).toHaveValue("https://agency.be");
  await expect(connect.locator("details.import-source")).not.toHaveAttribute("open");
  await expect(connect.getByRole("checkbox")).toHaveCount(1);
  await expect(page.locator(".topbar .wordmark")).toBeVisible();
  await expect(page.locator(".topbar .language-picker")).toBeVisible();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "save_profile").map(({ args }: { args: unknown }) => args))).toEqual([{
    profile: { name: "Fixture broker", businessName: "Fixture agency", website: "https://agency.be", phone: "", picture: null },
    acceptTerms: true,
    pictureAttachment: null,
  }]);
  for (const family of ["LaBelleAurore", "CormorantGaramond"]) {
    expect(fontRequests.some((request) =>
      new URL(request.url()).pathname.replace(/[^a-z]/gi, "").toLowerCase().includes(family.toLowerCase()),
    ), `${family} should be requested as a local font asset`).toBe(true);
  }
  for (const request of fontRequests) {
    const url = new URL(request.url());
    expect(url.origin).toBe(new URL(baseURL!).origin);
    expect(url.pathname).toMatch(/^\/(?:src\/assets\/fonts\/|assets\/).+\.(?:woff2?|ttf|otf)$/i);
    expect((await request.response())?.ok(), request.url()).toBe(true);
  }
  expect(external).toEqual([]);
});

for (const language of ["en", "nl", "fr", "de"] as const) {
  test(`profile, handoff, approval and import in ${language} validate fields and fit all widths with explicit publication only`, async ({ page }, testInfo) => {
    test.setTimeout(60_000);
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("/");
    await page.locator(".topbar .language-picker").selectOption(language);
    await page.locator(".welcome-actions button").click();
    const card = page.locator(".wizard-card");
    const rootFont = await page.locator("html").evaluate((element) => getComputedStyle(element).fontFamily);
    expect(rootFont).toContain("sans-serif");
    await expect(card.locator('.new-key-panel, .segmented, textarea[name="secret"]')).toHaveCount(0);
    expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command)))
      .toEqual(["client_state", "save_settings", "create_identity"]);
    const setup = card.locator(".profile-setup");
    const next = setup.locator('button[type="submit"]');
    for (const [index, name, headingKey, value] of [
      [0, "name", "nameHeading", "Alex Morgan"],
      [1, "business", "businessHeading", "Canal & Garden Realty"],
      [2, "website", "websiteHeading", "agency.be"],
    ] as const) {
      const input = setup.locator(`input[name="${name}"]`);
      await expect(setup.getByRole("heading")).toHaveText(profileSetupCopy(language, headingKey));
      await expect(setup.locator(".profile-setup-counter")).toHaveText(profileSetupCopy(language, "counter", { current: String(index + 1), total: "4" }));
      await expect(input).toBeFocused();
      await expect(input).toHaveAttribute("required");
      await expect(setup.locator("input")).toHaveCount(1);
      await next.click();
      await expect(input).toBeFocused();
      await expect(setup.getByRole("alert")).toBeVisible();
      if (name === "website") {
        await input.fill("javascript:alert(1)");
        await next.click();
        await expect(setup.getByRole("alert")).toHaveText(profileSetupCopy(language, "websiteInvalid"));
      }
      for (const width of [320, 390, 1440]) {
        await page.setViewportSize({ width, height: 1000 });
        await expectSingleContentRail(page, card);
        await expectHeader(page, false);
        await expect(setup.getByRole("heading")).toHaveCSS("font-family", /^["']?Cormorant Garamond["']?(?:,|$)/);
        await expect(input).toHaveCSS("font-family", rootFont);
        await expect(setup.locator(".profile-setup-counter")).toHaveCSS("font-family", rootFont);
        await expect(setup.locator(".profile-setup-screen")).toHaveCSS("animation-name", "none");
        await expectFits(setup);
        await expectFits(input);
        for (const button of await setup.getByRole("button").all()) await expectFits(button);
        await expectFits(page.locator("html"));
      }
      await input.fill(value);
      await input.press("Enter");
    }
    await expect(setup.getByRole("heading")).toHaveText(profileSetupCopy(language, "pictureHeading"));
    await expect(setup.locator(".profile-setup-counter")).toHaveText(profileSetupCopy(language, "counter", { current: "4", total: "4" }));
    await expect(setup.locator('input[name="phone"]')).toHaveCount(0);
    await setup.getByRole("button", { name: profileSetupCopy(language, "back"), exact: true }).click();
    await expect(setup.locator('input[name="website"]')).toHaveValue("https://agency.be");
    await next.click();
    await setup.locator(".picture-modes button").last().click();
    await expect(setup.locator('input[name="picture"]')).not.toHaveAttribute("required");
    await setup.locator('input[name="picture"]').fill("not-an-image-url");
    await expect(next).toHaveAccessibleName(profileSetupCopy(language, "review"));
    await next.click();
    await expect(setup.getByRole("alert")).toHaveText(profileSetupCopy(language, "pictureInvalid"));
    await page.setViewportSize(testInfo.project.use.viewport!);
    await page.screenshot({ path: testInfo.outputPath("public-profile.png"), fullPage: true });
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expectSingleContentRail(page, card);
      await expectHeader(page, false);
      await expect(setup.getByRole("heading")).toHaveCSS("font-family", /^["']?Cormorant Garamond["']?(?:,|$)/);
      await expectFits(setup);
      await expect(setup.locator('input[name="picture"]')).toHaveCSS("font-family", rootFont);
      for (const control of await setup.locator("input, button").all()) await expectFits(control);
      await expectFits(page.locator("html"));
    }
    await setup.getByRole("button", { name: profileSetupCopy(language, "skip"), exact: true }).click();
    await expect(setup).toHaveCount(0);
    const handoff = card.locator(".identity-handoff");
    await expect(handoff).toHaveAttribute("lang", language);
    await expect(handoff.getByRole("heading", { level: 2 })).toHaveText(identityHandoffCopy(language, "heading"));
    await expect(handoff.getByRole("checkbox")).toHaveCount(0);
    await expect(handoff.getByTestId("public-key")).toHaveText("npub-welcome-fixture");
    await expect(handoff.locator(".identity-handoff-mask")).toHaveCount(2);
    await expectPrivateMasked(page);
    await expect(handoff.locator(".identity-handoff-next")).toHaveAccessibleName(identityHandoffCopy(language, "continue"));
    await expect(handoff.locator(".identity-handoff-next")).toBeDisabled();
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expectSingleContentRail(page, card);
      await expectHeader(page, false);
      await expect(handoff.locator("h2")).toHaveCSS("font-family", /^["']?Cormorant Garamond["']?(?:,|$)/);
      await expectFits(handoff);
      await expectFits(handoff.getByTestId("public-key"));
      for (const control of await card.getByRole("button").all()) await expectFits(control);
      await expectFits(page.locator("html"));
    }
    expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command)))
       .toEqual(["client_state", "save_settings", "create_identity"]);
    if (language === "en") {
      await page.setViewportSize(testInfo.project.use.viewport!);
      await page.screenshot({ path: testInfo.outputPath("key-handoff-masked.png"), fullPage: true });
    }
    await handoff.getByRole("button", { name: identityHandoffCopy(language, "reveal"), exact: true }).click();
    await expect(handoff.getByTestId("private-key")).toHaveText(privateKey);
    await expect(handoff.locator(".identity-handoff-words li")).toHaveCount(24);
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expectFits(handoff.getByTestId("private-key"));
      await expectFits(handoff.locator(".identity-handoff-words"));
      for (const control of await handoff.getByRole("button").all()) await expectFits(control);
      await expectFits(page.locator("html"));
    }
    if (language === "en") {
      await page.setViewportSize(testInfo.project.use.viewport!);
      await page.screenshot({ path: testInfo.outputPath("key-handoff-fixture-revealed.png"), fullPage: true });
    }
    await handoff.getByRole("button", { name: identityHandoffCopy(language, "hide"), exact: true }).click();
    await expectPrivateMasked(page);
    await expectNoPublication(page);
    await handoff.getByRole("button", { name: identityHandoffCopy(language, "backup"), exact: true }).click();
    await expect(handoff.locator(".identity-handoff-next")).toBeEnabled();
    await handoff.locator(".identity-handoff-next").click();
    await expectApproval(page, language);
    for (const value of ["Alex Morgan", "Canal & Garden Realty", "https://agency.be"])
      await expect(card.locator(".profile-approval-summary")).toContainText(value);
    await expectNoPublication(page);
    expect(await page.evaluate(() => (window as any).__welcomeControl.state.termsAccepted)).toBe(false);
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expectSingleContentRail(page, card);
      await expectHeader(page, false);
      await expect(card.locator(".account-heading h2")).toHaveCSS("font-family", /^["']?Cormorant Garamond["']?(?:,|$)/);
      await expect(card.locator(".account-heading h2")).toHaveCSS("color", "rgb(0, 0, 0)");
      await expectFits(card.locator(".profile-approval-summary"));
      for (const control of await card.locator("button, .terms > p").all()) await expectFits(control);
      await expectFits(page.locator("html"));
    }
    if (language === "en") {
      await page.setViewportSize(testInfo.project.use.viewport!);
      await page.screenshot({ path: testInfo.outputPath("public-profile-approval.png"), fullPage: true });
    }
    await card.getByRole("button", { name: translate(language, "finishOnboarding"), exact: true }).click();
    const connect = page.locator(".import-screen > .connect-card");
    await expect(connect.getByRole("heading", { level: 2 })).toHaveText(translate(language, "connectTitle"));
    await expect(connect.locator(".listing-import-preview")).toHaveText(listingImportCopy(language, "preview"));
    await expect(connect.getByRole("checkbox")).toHaveCount(1);
    await expect(connect.getByRole("checkbox")).toHaveAccessibleName(listingImportCopy(language, "consent"));
    await expect(connect.locator(".listing-import-start")).toHaveText(listingImportCopy(language, "start"));
    await expect(connect.locator(".listing-import-start")).toBeDisabled();
    await expect(connect.locator(".skip-button")).toHaveText(translate(language, "skip"));
    await expect(connect.locator("details.import-source")).not.toHaveAttribute("open");
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expectSingleContentRail(page, connect);
      await expectHeader(page, false);
      for (const control of await connect.locator("summary, label, button, .listing-import-preview").all()) await expectFits(control);
      await expectFits(page.locator("html"));
    }
    if (language === "en") {
      await page.setViewportSize(testInfo.project.use.viewport!);
      await page.screenshot({ path: testInfo.outputPath("centered-listing-import.png"), fullPage: true });
    }
    expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "save_profile").map(({ args }: { args: unknown }) => args)))
      .toEqual([{
        profile: { name: "Alex Morgan", businessName: "Canal & Garden Realty", website: "https://agency.be", phone: "", picture: null },
        acceptTerms: true, pictureAttachment: null,
      }]);
  });
}
