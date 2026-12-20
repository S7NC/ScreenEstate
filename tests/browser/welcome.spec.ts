import { expect, test, type Locator } from "@playwright/test";
import { defaultSettings, type AppState } from "../../src/types";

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

async function expectSetupAboveCard(workflow: Locator, card: Locator, current: number, currentLabel = `Step ${current} of 3`) {
  await expect(workflow).toBeVisible();
  await expect(workflow.getByRole("listitem")).toHaveCount(3);
  await expect(workflow.locator('[aria-current="step"]')).toHaveCount(1);
  await expect(workflow.getByRole("listitem").nth(current - 1)).toHaveAttribute("aria-current", "step");
  await expect(workflow.locator(".workflow-current")).toHaveText(currentLabel);
  await expect(card.locator(".workflow-steps")).toHaveCount(0);
  const geometry = await workflow.evaluate((element) => {
    const main = element.closest("main")!;
    const style = getComputedStyle(main);
    const available = main.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
    const maximum = parseFloat(getComputedStyle(element.parentElement!).maxWidth);
    const bounds = element.getBoundingClientRect();
    return { x: bounds.x, width: bounds.width, height: bounds.height, bottom: bounds.bottom, expected: Math.min(available, maximum) };
  });
  const bounds = (await card.boundingBox())!;
  expect(Math.abs(geometry.width - geometry.expected)).toBeLessThanOrEqual(1);
  expect(Math.abs(geometry.width - bounds.width)).toBeLessThanOrEqual(1);
  expect(Math.abs(geometry.x - bounds.x)).toBeLessThanOrEqual(1);
  expect(geometry.height).toBeLessThanOrEqual(100);
  expect(geometry.bottom).toBeLessThanOrEqual(bounds.y + 1);
  await expectFits(workflow);
  await expectFits(card);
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
    listings: [], changes: [], deliveries: [], previews: {}, scan: null,
  };
  await page.addInitScript((initial: AppState) => {
    const state = structuredClone(initial);
    const persisted = sessionStorage.getItem("welcome-fixture-settings");
    if (persisted) {
      state.settings = JSON.parse(persisted);
      state.languageChosen = true;
    }
    const calls: { command: string; args: Record<string, any> }[] = [];
    const control = { failSettings: false };
    Object.assign(window, {
      isTauri: true,
      __welcomeCalls: calls,
      __welcomeControl: control,
      __TAURI_INTERNALS__: {
        invoke: async (command: string, args: Record<string, any> = {}) => {
          calls.push({ command, args: JSON.parse(JSON.stringify(args)) });
          if (command === "client_state") return structuredClone(state);
          if (command === "save_settings") {
            if (control.failSettings) throw "Settings could not be saved";
            state.settings = structuredClone(args.settings);
            state.languageChosen = true;
            sessionStorage.setItem("welcome-fixture-settings", JSON.stringify(state.settings));
            return structuredClone(state);
          }
          if (command === "create_identity") {
            state.identity = { publicKey: "a".repeat(64), npub: "npub-welcome-fixture", locked: false, keyExported: false };
            return structuredClone(state);
          }
          if (command === "export_key") {
            state.identity.keyExported = true;
            return true;
          }
          if (command === "save_profile") {
            if (!("pictureAttachment" in args)) throw "Missing explicit picture attachment argument";
            state.profile = structuredClone(args.profile);
            state.termsAccepted = args.acceptTerms;
            state.onboarded = true;
            state.deliveries = [{ id: "welcome-profile", kind: "profile", title: "Broker profile", status: "accepted", error: null, eventId: "welcome-profile" }];
            return structuredClone(state);
          }
          throw `Unexpected welcome IPC command: ${command}`;
        },
      },
    });
  }, initial);
});

test("welcome has native keyboard language choices, black text and reduced motion in all four languages at 320, 390 and desktop widths", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome!", exact: true })).toBeVisible();
  await expect(page.locator(".topbar .language-picker")).toHaveCount(0);
  await expect(page.locator(".workflow-steps")).toHaveCount(0);
  await expect(page.locator(".topbar .wordmark")).toBeVisible();
  const language = page.locator(".welcome-language select");
  await expect(language.locator("option")).toHaveText(["English", "Nederlands", "Fran\u00e7ais", "Deutsch"]);
  expect(await language.locator("option").evaluateAll((options) => options.map((option) => (option as HTMLOptionElement).value))).toEqual(["en", "nl", "fr", "de"]);
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    for (const [code, title, action] of [
      ["en", "Welcome!", "Continue"],
      ["nl", "Welkom!", "Doorgaan"],
      ["fr", "Bienvenue !", "Continuer"],
      ["de", "Willkommen!", "Weiter"],
    ] as const) {
      await language.focus();
      await language.press(code[0]!);
      await expect(language).toHaveValue(code);
      await expect(page.locator("html")).toHaveAttribute("lang", code);
      await expect(page.locator(".welcome-screen h1")).toHaveText(title);
      await expect(page.locator(".welcome-actions button")).toHaveText(action);
      for (const selector of [".welcome-screen h1", ".welcome-copy .lead", ".welcome-language", ".welcome-language select", ".welcome-actions button", ".privacy-line"]) {
        await expect(page.locator(selector)).toHaveCSS("color", "rgb(0, 0, 0)");
      }
      for (const selector of [".welcome-copy", ".welcome-language", ".welcome-actions", ".welcome-screen .splash-art"]) {
        await expect(page.locator(selector)).toHaveCSS("animation-name", "none");
      }
      await expectFits(page.locator(".welcome-screen"));
      await expectFits(language);
      await expectFits(page.locator("html"));
      await language.press("Tab");
      await expect(page.locator(".welcome-actions button")).toBeFocused();
    }
  }
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
});

test("Continue persists the chosen language before setup and restores it on restart", async ({ page }) => {
  await page.goto("/");
  await page.locator(".welcome-language select").selectOption("fr");
  await page.getByRole("button", { name: "Continuer", exact: true }).click();
  await expect(page.locator(".welcome-screen")).toHaveCount(0);
  await expect(page.locator(".workflow-current")).toHaveText("\u00c9tape 1 sur 3");
  await expect(page.locator(".language-picker")).toHaveValue("fr");
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "save_settings").map(({ args }: { args: unknown }) => args))).toEqual([{ settings: { ...defaultSettings(), language: "fr" } }]);
  await page.reload();
  await expect(page.locator(".welcome-screen h1")).toHaveText("Bienvenue !");
  await expect(page.locator(".welcome-language select")).toHaveValue("fr");
  await expect(page.locator(".topbar .language-picker")).toHaveCount(0);
});

test("first use suggests the device language without a location lookup or automatic save", async ({ page }) => {
  const external: string[] = [];
  page.on("request", (request) => {
    if (!request.url().startsWith("http://127.0.0.1:1420/")) external.push(request.url());
  });
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "languages", { get: () => ["fr-BE", "nl-BE"] });
    Object.defineProperty(navigator, "language", { get: () => "fr-BE" });
  });
  await page.goto("/");
  await expect(page.locator(".welcome-language select")).toHaveValue("fr");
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
    await expect(page.locator(".welcome-language select")).toHaveValue(expected!);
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
  await expect(page.locator(".welcome-language select")).toHaveValue("nl");
  await expect(page.locator(".welcome-screen h1")).toHaveText("Welkom!");
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state"]);
});

test("failed language persistence keeps welcome and its selection available for retry", async ({ page }) => {
  await page.goto("/");
  await page.locator(".welcome-language select").selectOption("de");
  await page.evaluate(() => { (window as any).__welcomeControl.failSettings = true; });
  await page.getByRole("button", { name: "Weiter", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("Settings could not be saved");
  await expect(page.locator(".welcome-screen h1")).toHaveText("Willkommen!");
  await expect(page.locator(".welcome-language select")).toHaveValue("de");
  await expect(page.getByRole("button", { name: "Weiter", exact: true })).toBeEnabled();
  await expect(page.locator(".wizard-card")).toHaveCount(0);
  await expect(page.locator(".workflow-steps")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__welcomeCalls.some(({ command }: { command: string }) => command === "create_identity"))).toBe(false);
  await page.evaluate(() => { (window as any).__welcomeControl.failSettings = false; });
  await page.getByRole("button", { name: "Weiter", exact: true }).click();
  await expect(page.locator(".workflow-current")).toHaveText("Schritt 1 von 3");
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "save_settings"))).toHaveLength(2);
});

test("first identity starts at step one, with full-width setup bars above every card and no unapproved publication", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Continue", exact: true }).click();
  const workflow = page.locator("main > .journey-progress > .workflow-steps");
  const card = page.locator(".wizard-card");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectSetupAboveCard(workflow, card, 1);
    await expectFits(page.locator("html"));
  }
  await expect(card.getByRole("heading", { name: "Create your account", exact: true })).toBeVisible();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command))).toEqual(["client_state", "save_settings"]);
  await page.locator(".new-key-panel").getByRole("button", { name: "Create account", exact: true }).click();
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectSetupAboveCard(workflow, card, 2);
    await expectFits(page.locator("html"));
  }
  await card.locator('input[name="name"]').fill("Fixture broker");
  await card.locator('input[name="business"]').fill("Fixture agency");
  await card.getByRole("button", { name: "Continue", exact: true }).click();
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectSetupAboveCard(workflow, card, 3);
    await expectFits(page.locator("html"));
  }
  await expect(card.getByRole("button", { name: "Publish brokerage profile", exact: true })).toBeDisabled();
  await card.getByRole("button", { name: "Save private key .txt", exact: true }).click();
  await expect(card.getByRole("button", { name: "Key file saved", exact: true })).toBeVisible();
  for (const checkbox of await card.getByRole("checkbox").all()) await checkbox.check();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_changes", "publish_nip05"].includes(command)))).toEqual([]);
  await card.getByRole("button", { name: "Publish brokerage profile", exact: true }).click();
  const connect = page.locator(".connect-card");
  await expect(connect).toBeVisible();
  await expect(connect.getByRole("heading", { name: "Import Listing Scan", exact: true })).toBeVisible();
  await expect(workflow.locator(".workflow-current")).toHaveText("Step 1 of 4");
  await expect(workflow.getByRole("listitem")).toHaveCount(4);
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    const barBounds = (await workflow.boundingBox())!;
    const connectBounds = (await connect.boundingBox())!;
    expect(barBounds.y + barBounds.height).toBeLessThanOrEqual(connectBounds.y + 1);
    expect(Math.abs(barBounds.width - connectBounds.width)).toBeLessThanOrEqual(1);
    expect(Math.abs(barBounds.x - connectBounds.x)).toBeLessThanOrEqual(1);
    expect(barBounds.height).toBeLessThanOrEqual(width <= 720 ? 128 : 64);
    await expectFits(workflow);
    await expectFits(connect);
    await expectFits(page.locator("html"));
  }
  await expect(connect.locator(".workflow-steps")).toHaveCount(0);
  await expect(page.locator(".topbar .wordmark")).toBeVisible();
  await expect(page.locator(".topbar .language-picker")).toBeVisible();
  expect(await page.evaluate(() => (window as any).__welcomeCalls.filter(({ command }: { command: string }) => command === "save_profile").map(({ args }: { args: unknown }) => args))).toEqual([{
    profile: { name: "Fixture broker", businessName: "Fixture agency", website: "", phone: "", picture: null },
    acceptTerms: true,
    pictureAttachment: null,
  }]);
});

for (const copy of [
  {
    language: "en", account: "Create your account", newAccount: "New account", existing: "Use an existing key",
    create: "Create account", login: "Log in", profile: "Public profile",
    steps: ["Account", "Public profile", "Review & publish"], count: ["Step 1 of 3", "Step 2 of 3"],
    sections: ["Business details", "Contact details"], image: "Profile image optional",
  },
  {
    language: "nl", account: "Maak je account aan", newAccount: "Nieuw account", existing: "Een bestaande sleutel gebruiken",
    create: "Account aanmaken", login: "Inloggen", profile: "Openbaar profiel",
    steps: ["Account", "Openbaar profiel", "Controleren en publiceren"], count: ["Stap 1 van 3", "Stap 2 van 3"],
    sections: ["Bedrijfsgegevens", "Contactgegevens"], image: "Profielafbeelding optioneel",
  },
  {
    language: "fr", account: "Cr\u00e9ez votre compte", newAccount: "Nouveau compte", existing: "Utiliser une cl\u00e9 existante",
    create: "Cr\u00e9er un compte", login: "Se connecter", profile: "Profil public",
    steps: ["Compte", "Profil public", "V\u00e9rifier et publier"], count: ["\u00c9tape 1 sur 3", "\u00c9tape 2 sur 3"],
    sections: ["Informations sur l'agence", "Coordonn\u00e9es"], image: "Image de profil facultatif",
  },
  {
    language: "de", account: "Konto erstellen", newAccount: "Neues Konto", existing: "Vorhandenen Schl\u00fcssel verwenden",
    create: "Konto erstellen", login: "Anmelden", profile: "\u00d6ffentliches Profil",
    steps: ["Konto", "\u00d6ffentliches Profil", "Pr\u00fcfen & ver\u00f6ffentlichen"], count: ["Schritt 1 von 3", "Schritt 2 von 3"],
    sections: ["Unternehmensdaten", "Kontaktdaten"], image: "Profilbild optional",
  },
]) {
  test(`professional account and public profile in ${copy.language} retain full-width geometry, black controls and sans headings`, async ({ page }, testInfo) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("/");
    await page.locator(".welcome-language select").selectOption(copy.language);
    await page.locator(".welcome-actions button").click();
    const workflow = page.locator("main > .journey-progress > .workflow-steps");
    const card = page.locator(".wizard-card");
    const heading = card.locator(".account-heading h2");
    const rootFont = await page.locator("html").evaluate((element) => getComputedStyle(element).fontFamily);
    expect(rootFont).toContain("sans-serif");
    await expect(workflow.locator(".workflow-name")).toHaveText(copy.steps);
    await expect(heading).toHaveText(copy.account);
    await expect(card.locator(".segmented button")).toHaveText([copy.newAccount, copy.existing]);
    await card.getByRole("button", { name: copy.existing, exact: true }).click();
    await expect(card.getByRole("button", { name: copy.existing, exact: true })).toHaveAttribute("aria-pressed", "true");
    await expect(card.locator('textarea[name="secret"]')).toBeVisible();
    await expect(card.locator('textarea[name="secret"]')).toHaveAttribute("required");
    await expect(card.getByRole("button", { name: copy.login, exact: true })).toBeVisible();
    await card.getByRole("button", { name: copy.newAccount, exact: true }).click();
    await expect(card.getByRole("button", { name: copy.newAccount, exact: true })).toHaveAttribute("aria-pressed", "true");
    await expect(card.locator('textarea[name="secret"]')).toHaveCount(0);
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expectSetupAboveCard(workflow, card, 1, copy.count[0]);
      await expect(heading).toHaveCSS("font-family", rootFont);
      await expect(heading).toHaveCSS("color", "rgb(0, 0, 0)");
      await expect(card.locator(".eyebrow")).toHaveCount(0);
      for (const control of await card.locator("button").all()) {
        await expect(control).toHaveCSS("color", "rgb(0, 0, 0)");
        await expectFits(control);
      }
      await expectFits(page.locator("html"));
    }
    expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command)))
      .toEqual(["client_state", "save_settings"]);
    await card.locator(".new-key-panel").getByRole("button", { name: copy.create, exact: true }).click();
    await expect(heading).toHaveText(copy.profile);
    const fields = card.locator(".profile-fields");
    await expect(fields.locator("section .profile-section-heading")).toHaveText(copy.sections);
    await expect(fields.locator("legend.profile-section-heading")).toHaveText(copy.image);
    expect(await fields.locator(".profile-section").nth(0).locator("input").evaluateAll((inputs) => inputs.map((input) => (input as HTMLInputElement).name)))
      .toEqual(["name", "business"]);
    expect(await fields.locator(".profile-section").nth(1).locator("input").evaluateAll((inputs) => inputs.map((input) => (input as HTMLInputElement).name)))
      .toEqual(["website", "phone"]);
    for (const name of ["name", "business"]) {
      await expect(fields.locator(`input[name="${name}"]`)).toHaveAttribute("required");
    }
    for (const name of ["website", "phone", "picture"]) {
      await expect(fields.locator(`input[name="${name}"]`)).not.toHaveAttribute("required");
    }
    await card.locator(".wizard-actions .button").click();
    await expect(heading).toHaveText(copy.profile);
    await expect(fields.locator('input[name="name"]')).toBeFocused();
    await fields.locator('input[name="name"]').fill("Alex Morgan");
    await card.locator(".wizard-actions .button").click();
    await expect(heading).toHaveText(copy.profile);
    await expect(fields.locator('input[name="business"]')).toBeFocused();
    await fields.locator('input[name="business"]').fill("Canal & Garden Realty");
    await fields.locator('input[name="website"]').fill("https://agency.example");
    await fields.locator('input[name="phone"]').fill("+32 9 123 45 67");
    await fields.locator('input[name="picture"]').fill("https://agency.example/logo.png");
    await expect(fields.locator(".profile-avatar")).toHaveText("CG");
    await expect(fields.locator(".profile-picture-field .profile-image-controls input")).toHaveValue("https://agency.example/logo.png");
    await expect(fields.locator("img")).toHaveCount(0);
    await page.setViewportSize(testInfo.project.use.viewport!);
    await page.screenshot({ path: testInfo.outputPath("account-public-profile.png"), fullPage: true });
    for (const width of [320, 390, 640, 641, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expectSetupAboveCard(workflow, card, 2, copy.count[1]);
      await expect(heading).toHaveCSS("font-family", rootFont);
      await expect(heading).toHaveCSS("text-transform", "none");
      await expect(card.locator(".eyebrow")).toHaveCount(0);
      await expectFits(fields);
      for (const grid of await fields.locator(".profile-field-grid").all()) {
        const columns = await grid.evaluate((element) => getComputedStyle(element).gridTemplateColumns.split(" ").length);
        expect(columns, `${copy.language} at ${width}px`).toBe(width <= 640 ? 1 : 2);
        const first = (await grid.locator("input").nth(0).boundingBox())!;
        const second = (await grid.locator("input").nth(1).boundingBox())!;
        if (width <= 640) {
          expect(Math.abs(first.x - second.x)).toBeLessThanOrEqual(1);
          expect(second.y).toBeGreaterThanOrEqual(first.y + first.height);
        } else {
          expect(Math.abs(first.y - second.y)).toBeLessThanOrEqual(1);
          expect(second.x).toBeGreaterThanOrEqual(first.x + first.width);
        }
        await expectFits(grid);
      }
      for (const input of await fields.locator("input").all()) {
        await expect(input).toHaveCSS("font-size", "14px");
        await expect(input).toHaveCSS("height", "44px");
        expect(await input.evaluate((element) => ({
          color: getComputedStyle(element, "::placeholder").color,
          opacity: getComputedStyle(element, "::placeholder").opacity,
        }))).toEqual({ color: "rgb(0, 0, 0)", opacity: "1" });
      }
      for (const element of await card.locator("h2, h3, legend, label, small, input, button, .form-help").all()) {
        await expect(element).toHaveCSS("color", "rgb(0, 0, 0)");
        await expectFits(element);
      }
      await expectFits(page.locator("html"));
    }
    expect(await page.evaluate(() => (window as any).__welcomeCalls.map(({ command }: { command: string }) => command)))
      .toEqual(["client_state", "save_settings", "create_identity"]);
  });
}
