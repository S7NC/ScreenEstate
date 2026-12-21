import { expect, test, type Locator } from "@playwright/test";
import {
  defaultSettings,
  type AppState,
  type Listing,
  type ScanProgress,
} from "../../src/types";

const makeListing = (id: string, title: string): Listing => ({
  id,
  eventId: null,
  reference: id,
  title,
  description: `${title}. Source text stays unchanged.`,
  location: "Gent, BE",
  price: { amount: "395000", currency: "EUR", frequency: null },
  images: [
    "https://images.agency.be/house.jpg",
    "https://images.agency.be/second-photo.jpg",
  ],
  facts: {
    category: "residential",
    transaction: "sale",
    country: "BE",
    jurisdiction: "BE-VLG",
    has_building: "true",
    subtype: "house",
    price_basis: "total",
  },
  language: "nl",
  sourceUrl: `https://agency.be/${id}`,
  updatedAt: null,
  warnings: [],
});

async function expectNoHorizontalOverflow(locator: Locator) {
  expect(
    await locator.evaluate((element) => {
      const bounds = element.getBoundingClientRect();
      return (
        element.scrollWidth <= element.clientWidth + 1 &&
        bounds.left >= 0 &&
        bounds.right <= window.innerWidth + 1
      );
    }),
    `${locator} should fit without horizontal overflow`,
  ).toBe(true);
}

async function expectWorkflow(workflow: Locator, current: number) {
  await expect(workflow).toBeVisible();
  await expect(workflow.locator('[aria-current="step"]')).toHaveCount(1);
  await expect(workflow.getByRole("listitem").nth(current - 1)).toHaveAttribute(
    "aria-current",
    "step",
  );
  await expect(workflow.locator(".workflow-current")).toHaveText(
    `Step ${current} of 4`,
  );
  await expectNoHorizontalOverflow(workflow);
}

async function expectPageWorkflowAbove(workflow: Locator, card: Locator) {
  const geometry = await workflow.evaluate((element) => {
    const main = element.closest("main")!;
    const parent = element.parentElement!;
    const style = getComputedStyle(main);
    const available = main.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
    const maximum = parseFloat(getComputedStyle(parent).maxWidth);
    const bounds = element.getBoundingClientRect();
    return { x: bounds.x, width: bounds.width, height: bounds.height, bottom: bounds.bottom, expected: Math.min(available, maximum) };
  });
  const bounds = (await card.boundingBox())!;
  expect(Math.abs(geometry.width - geometry.expected)).toBeLessThanOrEqual(1);
  expect(geometry.bottom).toBeLessThanOrEqual(bounds.y + 1);
  expect(Math.abs(geometry.width - bounds.width)).toBeLessThanOrEqual(1);
  expect(Math.abs(geometry.x - bounds.x)).toBeLessThanOrEqual(1);
  expect(geometry.height).toBeLessThanOrEqual(128);
  await expectNoHorizontalOverflow(workflow);
  await expectNoHorizontalOverflow(card);
}

test.beforeEach(async ({ page, baseURL }) => {
  await page.route("**/*", (route) =>
    new URL(route.request().url()).origin === new URL(baseURL!).origin
      ? route.continue()
      : route.abort(),
  );
  const listings = [
    makeListing("one", "Garden house"),
    { ...makeListing("two", "Canal apartment"), price: null },
    {
      ...makeListing("extra", "Existing listing"),
      eventId: "original-extra-event",
    },
  ];
  const state: AppState = {
    languageChosen: true,
    nip05: { setup: "skipped", identifier: null, checkedAt: null, status: "unchecked", message: null },
    identity: {
      publicKey: "a".repeat(64),
      npub: "npub-fixture-only",
      locked: false,
      keyExported: true,
    },
    profile: {
      name: "Broker",
      businessName: "Agency",
      website: "https://agency.be",
      phone: "",
      picture: null,
    },
    settings: { ...defaultSettings(), language: "en" },
    termsAccepted: true,
    onboarded: true,
    listings,
    changes: listings.slice(0, 2).map((draft) => ({
      id: draft.id,
      listingId: draft.id,
      title: draft.title,
      kind: "new",
      fields: [
        { field: "facts", before: "{}", after: JSON.stringify(draft.facts) },
      ],
      draft,
      revision: `revision-${draft.id}`,
      canPublish: !!draft.price,
      issues: draft.price
        ? []
        : ["Review required: price or explicit on-request terms"],
    })),
    scan: null,
    deliveries: [],
    previews: {},
  };
  // UI contract fixture only. Rust tests verify validation, signatures and selected-only delivery.
  await page.addInitScript((initial: AppState) => {
    const state = structuredClone(initial);
    const published: { id: string; revision: string }[][] = [];
    const previewRequests: string[][] = [];
    const openedUrls: string[] = [];
    const ipcCalls: { command: string; args: Record<string, any> }[] = [];
    const control = { state, profilePendingImages: false };
    // Generate a real, browser-decodable JPEG without fetching a fixture asset.
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 2;
    const context = canvas.getContext("2d")!;
    context.fillStyle = "#d8dfcd";
    context.fillRect(0, 0, 2, 2);
    const preview = canvas.toDataURL("image/jpeg");
    let callbackId = 0;
    const callbacks = new Map<number, (event: unknown) => void>();
    const listeners = new Map<number, number>();
    let scanId = "";
    let finishScan: ((state: AppState) => void) | undefined;
    let failScan: ((error: Error) => void) | undefined;
    let latest: ScanProgress;
    function emitProgress(values: Partial<ScanProgress>) {
      latest = { ...latest, ...values, scanId };
      for (const [id, handler] of listeners)
        callbacks.get(handler)?.({
          event: "scan-progress",
          id,
          payload: structuredClone(latest),
        });
    }
    Object.assign(window, {
      isTauri: true,
      __published: published,
      __previewRequests: previewRequests,
      __openedUrls: openedUrls,
      __ipcCalls: ipcCalls,
      __fixtureControl: control,
      __scanControl: {
        emit: emitProgress,
        finish: () => {
          emitProgress({
            phase: "complete",
            complete: true,
            message: "Scan finished",
          });
          state.scan = {
            pagesDiscovered: latest.pagesDiscovered,
            pagesScanned: latest.pagesScanned,
            listingPages: latest.listingPages,
            complete: true,
            errors: [],
          };
          finishScan?.(structuredClone(state));
        },
        fail: () => {
          emitProgress({
            phase: "failed",
            complete: false,
            errors: latest.errors + 1,
            lastError: "The source could not be read",
            message: "Scan failed",
          });
          failScan?.(new Error("Test source unavailable"));
        },
        listeners: () => listeners.size,
      },
      __TAURI_EVENT_PLUGIN_INTERNALS__: {
        unregisterListener: (_event: string, id: number) =>
          listeners.delete(id),
      },
      __TAURI_INTERNALS__: {
        metadata: {
          currentWindow: { label: "main" },
          currentWebview: { label: "main" },
        },
        transformCallback: (handler: (event: unknown) => void) => {
          callbacks.set(++callbackId, handler);
          return callbackId;
        },
        invoke: async (command: string, args: Record<string, any> = {}) => {
          ipcCalls.push({ command, args: JSON.parse(JSON.stringify(args)) });
          if (command === "plugin:event|listen") {
            if (
              args.event !== "scan-progress" ||
              args.target.kind !== "WebviewWindow" ||
              args.target.label !== "main"
            )
              throw "Incorrect event target";
            listeners.set(args.handler, args.handler);
            return args.handler;
          }
          if (command === "plugin:event|unlisten") {
            listeners.delete(args.eventId);
            return;
          }
          if (command === "scan_website") {
            if (!listeners.size)
              throw "Progress listener must be registered before scanning";
            scanId = args.scanId;
            latest = {
              scanId,
              phase: "robots",
              currentUrl: args.url,
              sitemapsRead: 0,
              pagesDiscovered: 1,
              pagesScanned: 0,
              listingPages: 0,
              uniqueListings: 0,
              errors: 0,
              thumbnailsProcessed: 0,
              thumbnailsTotal: 0,
              complete: null,
              message: "Checking site rules",
              lastError: null,
            };
            emitProgress({});
            return new Promise<AppState>((resolve, reject) => {
              finishScan = resolve;
              failScan = reject;
            });
          }
          if (command === "client_state" || command === "load_listings") return structuredClone(state);
          if (command === "check_for_updates") {
            return {
              current_version: "0.3.0",
              latest_version: "1.0.0",
              release_url: "https://github.com/S7NC/ScreenEstate/releases/tag/v1.0.0",
              update_available: true,
            };
          }
          if (command === "save_settings") {
            state.settings = structuredClone(args.settings);
            return structuredClone(state);
          }
          if (command === "select_profile_picture") {
            return { id: "local-picture", name: "brokerage.jpg", preview };
          }
          if (command === "save_profile") {
            if (!("pictureAttachment" in args)) throw "Missing explicit picture attachment argument";
            state.profile = structuredClone(args.profile);
            if (args.pictureAttachment) state.profile!.picture = `${state.settings.blossomUrl}/approved-profile.jpg`;
            state.termsAccepted ||= args.acceptTerms;
            state.onboarded = true;
            state.deliveries.unshift({
              id: "profile-delivery", kind: "profile", title: "Broker profile",
              status: control.profilePendingImages ? "pending-images" : "accepted",
              error: control.profilePendingImages ? "Image server unavailable" : null,
              eventId: control.profilePendingImages ? null : "profile-event",
            });
            return structuredClone(state);
          }
          if (command === "retry_deliveries") {
            for (const delivery of state.deliveries) {
              if (!args.ids.includes(delivery.id)) continue;
              delivery.status = "accepted";
              delivery.error = null;
              delivery.eventId = "retried-profile-event";
            }
            return structuredClone(state);
          }
          if (command === "cancel_profile_upload") {
            const delivery = state.deliveries.find((d) => d.id === args.id);
            if (!delivery || delivery.kind !== "profile" || delivery.status !== "pending-images")
              throw "Only an accepted profile's pending upload can be stopped";
            delivery.status = "cancelled-images";
            delivery.error = "Image upload stopped. The published profile remains public.";
            return structuredClone(state);
          }
          if (command === "prepare_nip05") {
            const [name, domain] = args.identifier.split("@");
            return {
              identifier: args.identifier,
              url: `https://${domain}/.well-known/nostr.json`,
              json: JSON.stringify({ names: { [name]: state.identity.publicKey } }, null, 2),
            };
          }
          if (command === "export_nip05") return false;
          if (command === "check_nip05") {
            state.nip05 = { ...state.nip05, identifier: args.identifier, checkedAt: Math.floor(Date.now() / 1000), status: "match", message: null };
            return structuredClone(state);
          }
          if (command === "skip_nip05") {
            state.nip05 = { setup: "skipped", identifier: null, checkedAt: null, status: "unchecked", message: null };
            return structuredClone(state);
          }
          if (command === "publish_nip05") {
            if (state.nip05.status !== "match" || state.nip05.identifier !== args.identifier)
              throw "Check the exact identifier before publication";
            state.profile!.nip05 = args.identifier;
            state.nip05.setup = "configured";
            state.deliveries.unshift({ id: "nip05-profile", kind: "profile", title: "Broker profile", status: "accepted", error: null, eventId: "nip05-event" });
            return structuredClone(state);
          }
          if (command === "load_previews") {
            const ids = args.ids as string[];
            if (!Array.isArray(ids) || !ids.length || ids.length > 24)
              throw "Preview requests must contain between 1 and 24 IDs";
            previewRequests.push([...ids]);
            for (const id of ids) {
              if (!state.listings.some((listing) => listing.id === id))
                throw `Unknown preview ID: ${id}`;
              state.previews[id] = preview;
            }
            return structuredClone(state);
          }
          if (command === "open_external") {
            openedUrls.push(args.url);
            return;
          }
          if (command === "edit_listing") {
            const listing = args.listing as Listing;
            const change = state.changes.find(
              (c) => c.listingId === listing.id,
            )!;
            state.listings = state.listings.map((l) =>
              l.id === listing.id ? structuredClone(listing) : l,
            );
            Object.assign(change, {
              draft: structuredClone(listing),
              canPublish: !!listing.price?.amount && !!listing.price?.currency,
              issues: [],
              revision: `reviewed-${listing.id}`,
            });
            return structuredClone(state);
          }
          if (command === "publish_changes") {
            const approvals = args.approvals as {
              id: string;
              revision: string;
            }[];
            if (
              approvals.some(
                (a) =>
                  !state.changes.some(
                    (c) =>
                      c.id === a.id &&
                      c.revision === a.revision &&
                      c.canPublish,
                  ),
              )
            )
              throw "Unsafe approval";
            published.push(structuredClone(approvals));
            state.deliveries = approvals.map((a) => ({
              id: `delivery-${a.id}`,
              kind: "listing",
              title: state.changes.find((c) => c.id === a.id)!.title,
              status: "accepted",
              error: null,
              eventId: `event-${a.id}`,
            }));
            state.changes = state.changes.filter(
              (c) => !approvals.some((a) => a.id === c.id),
            );
            return structuredClone(state);
          }
          throw `Unexpected IPC command: ${command}`;
        },
      },
    });
  }, state);
});

test("release checks are manual and fit narrow and desktop settings", async ({ page }, testInfo) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  const dialog = page.getByRole("dialog");
  const updates = dialog.getByRole("region", { name: "App updates" });
  await expect(updates.getByText(/^Installed version:/)).toBeVisible();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(
    ({ command }: { command: string }) => command === "check_for_updates",
  ))).toHaveLength(0);
  await updates.getByRole("button", { name: "Check for updates", exact: true }).click();
  await expect(updates.getByRole("status")).toHaveText("Version 1.0.0 is available.");
  expect(await page.evaluate(() => (window as any).__openedUrls)).toEqual([]);
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    await updates.scrollIntoViewIfNeeded();
    await expectNoHorizontalOverflow(dialog);
    await expectNoHorizontalOverflow(updates);
    for (const action of await updates.getByRole("button").all()) {
      await expectNoHorizontalOverflow(action);
    }
  }
  await page.screenshot({ path: testInfo.outputPath("app-updates.png") });
  await updates.getByRole("button", { name: "View release on GitHub", exact: true }).click();
  expect(await page.evaluate(() => (window as any).__openedUrls)).toEqual([
    "https://github.com/S7NC/ScreenEstate/releases/tag/v1.0.0",
  ]);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(
    ({ command }: { command: string }) => command === "check_for_updates",
  ))).toEqual([{ command: "check_for_updates", args: {} }]);
});

test("checkboxes visibly select, clear and publish exactly the filtered selection", async ({
  page,
  baseURL,
}, testInfo) => {
  const externalRequests: string[] = [];
  page.on("request", (request) => {
    if (
      /^https?:/.test(request.url()) &&
      new URL(request.url()).origin !== new URL(baseURL!).origin
    )
      externalRequests.push(request.url());
  });
  await page.goto("/");
  await expectWorkflow(page.locator("main > .journey-progress > .workflow-steps"), 3);
  await expect(page.locator(".portfolio .workflow-steps")).toHaveCount(0);
  const garden = page.locator('[data-listing-id="one"]');
  const cover = garden.locator(".cover-photo img");
  await cover.scrollIntoViewIfNeeded();
  await expect(cover).toHaveAttribute("src", /^data:image\/jpeg;base64,/);
  await expect(cover).toHaveJSProperty("naturalWidth", 2);
  await expect(garden.locator(".cover-photo img")).toHaveCount(1);
  await expect(garden.locator(".cover-link")).toHaveText(
    "First photo: https://images.agency.be/house.jpg",
  );
  await expect(garden).not.toContainText("second-photo.jpg");
  await garden.locator(".cover-link").click();
  await page
    .getByRole("checkbox", { name: "Include Garden house in upload" })
    .check();
  await expect(garden).toHaveClass(/selected/);
  await expect(garden.getByText("Selected for upload")).toBeVisible();
  await expect(page.locator(".selection-summary")).toContainText("1 selected");
  await expect(
    page.getByRole("button", { name: "Review selected (1)", exact: true }),
  ).toBeEnabled();
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  await page
    .getByRole("button", { name: "Clear selection", exact: true })
    .click();
  await expect(page.locator(".listing-card.selected")).toHaveCount(0);
  await page
    .getByRole("textbox", { name: "Search title, location or reference" })
    .fill("Garden");
  await page
    .getByRole("button", { name: "Select visible listings", exact: true })
    .click();
  await page
    .getByRole("textbox", { name: "Search title, location or reference" })
    .fill("");
  await expect(page.locator(".listing-card.selected")).toHaveCount(1);
  await page.screenshot({ path: testInfo.outputPath("selected.png") });
  await page
    .getByRole("button", { name: "Review selected (1)", exact: true })
    .click();
  const dialog = page.getByRole("dialog");
  await expectWorkflow(dialog.locator(".workflow-steps"), 4);
  await expectNoHorizontalOverflow(dialog);
  await expect(dialog).toContainText("Garden house");
  await expect(dialog).not.toContainText("Canal apartment");
  await expect(dialog.locator(".new-listing-preview")).toBeVisible();
  const preview = dialog.locator(".new-listing-preview");
  await expect(preview.locator("img")).toHaveCount(1);
  await expect(preview.locator("img")).toHaveAttribute(
    "src",
    (await cover.getAttribute("src")) as string,
  );
  await expect(preview.locator("img")).toHaveJSProperty("naturalWidth", 2);
  await expect(preview.locator(".cover-link")).toHaveText(
    "First photo: https://images.agency.be/house.jpg",
  );
  await expect(preview).not.toContainText("second-photo.jpg");
  await preview.locator(".cover-link").click();
  expect(await page.evaluate(() => (window as any).__openedUrls)).toEqual([
    "https://images.agency.be/house.jpg",
    "https://images.agency.be/house.jpg",
  ]);
  const requests: string[][] = await page.evaluate(
    () => (window as any).__previewRequests,
  );
  expect(requests.flat().filter((id) => id === "one")).toEqual(["one"]);
  expect(requests.every((ids) => ids.length > 0 && ids.length <= 24)).toBe(true);
  await expect(dialog.locator(".diff-row")).toHaveCount(0);
  await dialog
    .getByRole("button", { name: "Approve & publish", exact: true })
    .click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([
    [{ id: "one", revision: "revision-one" }],
  ]);
  await expect(page.locator('[data-listing-id="extra"]')).toContainText(
    "Existing listing",
  );
  await expect(
    page.locator('[data-listing-id="two"]').getByRole("checkbox"),
  ).not.toBeChecked();
  expect(externalRequests).toEqual([]);
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= window.innerWidth,
    ),
  ).toBe(true);
});

test("selected missing details can be corrected in place without losing the selection", async ({
  page,
}, testInfo) => {
  await page.goto("/");
  await page
    .getByRole("checkbox", { name: "Include Canal apartment in upload" })
    .check();
  await page
    .getByRole("button", { name: "Review selected (1)", exact: true })
    .click();
  const dialog = page.getByRole("dialog");
  await expectWorkflow(dialog.locator(".workflow-steps"), 4);
  await expectNoHorizontalOverflow(dialog);
  await expect(
    dialog.getByRole("button", { name: "Approve & publish", exact: true }),
  ).toBeDisabled();
  await expect(
    dialog.getByRole("button", { name: "Approve & publish", exact: true }),
  ).toHaveCSS("color", "rgb(0, 0, 0)");
  await expect(
    dialog.getByRole("button", { name: "Approve & publish", exact: true }),
  ).toHaveCSS("opacity", "1");
  await dialog
    .getByRole("button", { name: "Review details", exact: true })
    .click();
  await expectWorkflow(dialog.locator(".workflow-steps"), 3);
  await expectNoHorizontalOverflow(dialog);
  await expect(dialog.locator('input[name="currency"]')).toHaveCSS(
    "color",
    "rgb(0, 0, 0)",
  );
  await expect(dialog.locator('textarea[name="description"]')).toHaveCSS(
    "color",
    "rgb(0, 0, 0)",
  );
  await expect(dialog.locator('textarea[name="images"]')).toHaveValue(
    "https://images.agency.be/house.jpg\nhttps://images.agency.be/second-photo.jpg",
  );
  await expectNoHorizontalOverflow(dialog);
  await expect(dialog.locator('input[name="currency"]')).toHaveValue("");
  await expect(dialog.locator('select[name="jurisdiction"]')).toHaveValue(
    "BE-VLG",
  );
  await expect(dialog.locator('select[name="price_mode"]')).toHaveValue("");
  await dialog.locator('input[name="amount"]').fill("405000");
  await dialog.locator('input[name="currency"]').fill("EUR");
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  await dialog
    .getByRole("button", { name: "Save & return", exact: true })
    .click();
  await expectWorkflow(dialog.locator(".workflow-steps"), 4);
  await expect(
    dialog.getByRole("heading", {
      name: "Your changes. Your decision.",
      exact: true,
    }),
  ).toBeVisible();
  await expect(
    dialog.getByRole("button", { name: "Approve & publish", exact: true }),
  ).toBeEnabled();
  await page.screenshot({ path: testInfo.outputPath("review.png") });
  await dialog
    .getByRole("button", { name: "Approve & publish", exact: true })
    .click();
  expect(await page.evaluate(() => (window as any).__published)).toEqual([
    [{ id: "two", revision: "reviewed-two" }],
  ]);
  await expect(
    page.locator('[data-listing-id="one"]').getByRole("checkbox"),
  ).not.toBeChecked();
  await expect(page.locator('[data-listing-id="extra"]')).toContainText(
    "Existing listing",
  );
});

test("scan animation shows real event stages, counters and current URLs, then cleans up", async ({
  page,
}, testInfo) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  const form = page.getByRole("dialog");
  await expect(form.getByRole("heading", { name: "Import Listing Scan", exact: true })).toBeVisible();
  await expectWorkflow(form.locator(".workflow-steps"), 1);
  await expectNoHorizontalOverflow(form);
  await form.getByRole("checkbox").check();
  await form
    .getByRole("button", { name: "Pull listings", exact: true })
    .click();
  const progress = page.locator(".scan-progress");
  await expect(progress).toBeVisible();
  await expect(progress.locator(".scan-progress-heading h2")).toHaveText("Import Listing Scan");
  await expectWorkflow(form.locator(".workflow-steps"), 1);
  await expectNoHorizontalOverflow(form);
  await expect(progress.locator(".scan-current-stage")).toContainText(
    "Checking site rules",
  );
  await expect(progress.locator(".scan-orbit")).toHaveCSS(
    "animation-name",
    "spin",
  );
  await expect(progress.getByRole("progressbar")).not.toHaveAttribute("value");
  await page.evaluate(() =>
    (window as any).__scanControl.emit({
      phase: "page",
      currentUrl: "https://agency.be/property/garden-house",
      sitemapsRead: 2,
      pagesDiscovered: 8,
      pagesScanned: 3,
      listingPages: 2,
      message: "Reading property page",
    }),
  );
  await expect(progress.locator(".scan-current-stage")).toContainText(
    "Reading property pages",
  );
  await expect(progress.locator(".scan-progress-heading h2")).toHaveText("Import Listing Scan");
  await expect(progress.locator(".scan-counters strong")).toHaveText(["2", "3 / 8", "2", "0"]);
  await expect(progress.getByRole("progressbar")).toHaveAttribute("value", "3");
  await expect(progress.getByRole("progressbar")).toHaveAttribute("max", "8");
  await expect(progress.getByRole('progressbar')).toHaveJSProperty('position', 3 / 8);
  await expect(progress.locator(".scan-current-page")).toContainText(
    "/property/garden-house",
  );
  await expect(progress.locator(".scan-current-page code")).toHaveCSS(
    "color",
    "rgb(0, 0, 0)",
  );
  await page.screenshot({ path: testInfo.outputPath("scanning.png") });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect(progress.locator(".scan-orbit")).toHaveCSS(
    "animation-name",
    "none",
  );
  await page.evaluate(() =>
    (window as any).__scanControl.emit({
      phase: "matching",
      pagesScanned: 8,
      uniqueListings: 2,
      message: "Comparing with your Nostr listings",
    }),
  );
  await expect(progress.locator(".scan-current-stage")).toContainText(
    "Comparing with your Nostr listings",
  );
  await expect(progress.getByRole("progressbar")).not.toHaveAttribute("value");
  await expect(progress.locator(".scan-progress-heading h2")).toHaveText("Import Listing Scan");
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  await page.evaluate(() => (window as any).__scanControl.finish());
  await expect(progress).toHaveCount(0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator(".scan-summary")).toContainText(
    "Sitemap scan complete",
  );
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_nip05"].includes(command)))).toEqual([]);
  expect(
    await page.evaluate(() => (window as any).__scanControl.listeners()),
  ).toBe(0);
});

test("failed scans close progress and keep the previous inventory available", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  const form = page.getByRole("dialog");
  await form.getByRole("checkbox").check();
  await form
    .getByRole("button", { name: "Pull listings", exact: true })
    .click();
  await expect(page.locator(".scan-current-stage")).toContainText(
    "Checking site rules",
  );
  await page.evaluate(() => (window as any).__scanControl.fail());
  await expect(page.locator(".scan-progress")).toHaveCount(0);
  await expect(page.getByRole("alert")).toContainText(
    "Test source unavailable",
  );
  await expect(page.locator(".listing-card")).toHaveCount(3);
  await expect(page.locator(".busy-toast")).toHaveCount(0);
  expect(
    await page.evaluate(() => (window as any).__scanControl.listeners()),
  ).toBe(0);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
});

test("first scan offers optional domain setup; generation and a live match never publish, and continue persists a skip", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("checkbox", { name: "Include Garden house in upload" }).check();
  await page.evaluate(() => { (window as any).__fixtureControl.state.nip05.setup = "not-started"; });
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  await page.getByRole("dialog").getByRole("checkbox").check();
  await page.getByRole("button", { name: "Pull listings", exact: true }).click();
  await expect(page.locator(".scan-progress")).toBeVisible();
  await page.evaluate(() => (window as any).__scanControl.finish());
  const setup = page.locator(".verification-card");
  await expect(setup).toBeVisible();
  const workflow = page.locator("main > .journey-progress > .workflow-steps");
  await expectWorkflow(workflow, 2);
  await expectPageWorkflowAbove(workflow, setup);
  await expect(setup.locator(".workflow-steps")).toHaveCount(0);
  await expect(page.locator(".topbar .wordmark")).toBeVisible();
  await expect(page.locator(".topbar .language-picker")).toBeVisible();
  await expect(setup.getByRole("textbox", { name: "NIP-05 address", exact: true })).toHaveValue("agency@agency.be");
  await expect(setup.getByRole("textbox", { name: "Public key (hex)", exact: true })).toHaveValue("a".repeat(64));
  await expect(setup.getByRole("button", { name: "Publish identifier", exact: true })).toBeDisabled();
  const before = await page.evaluate(() => structuredClone((window as any).__fixtureControl.state));
  await setup.getByRole("button", { name: "Generate file", exact: true }).click();
  await expect(setup.locator(".nip05-json")).toHaveAttribute("readonly");
  expect(JSON.parse(await setup.locator(".nip05-json").inputValue())).toEqual({ names: { agency: "a".repeat(64) } });
  await setup.getByRole("button", { name: "Export JSON", exact: true }).click();
  await expect(setup.locator(".nip05-status")).toContainText("Not checked / not verified");
  expect(await page.evaluate(() => (window as any).__fixtureControl.state)).toEqual(before);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_changes", "publish_nip05", "check_nip05", "skip_nip05"].includes(command)))).toEqual([]);
  await setup.getByRole("button", { name: "Check live mapping", exact: true }).click();
  await expect(setup.locator(".nip05-status")).toContainText("Domain matches / not published");
  await expect(setup.getByRole("button", { name: "Publish identifier", exact: true })).toBeEnabled();
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_nip05"].includes(command)))).toEqual([]);
  await setup.getByRole("button", { name: "Continue to review", exact: true }).click();
  await expect(setup).toHaveCount(0);
  await expectWorkflow(workflow, 3);
  await expect(page.locator(".verification-badge")).toHaveText("NIP-05: Skipped / not verified");
  await expect(page.locator('[data-listing-id="one"]').getByRole("checkbox")).toBeChecked();
  await expect(workflow.getByRole("listitem").nth(1)).toHaveClass(/skipped/);
  await expect(workflow.getByRole("listitem").nth(1)).not.toHaveClass(/done/);
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.changes.map(({ id }: { id: string }) => id))).toEqual(["one", "two"]);
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.listings[0].images)).toHaveLength(2);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "skip_nip05"))).toHaveLength(1);
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  await page.getByRole("dialog").getByRole("checkbox").check();
  await page.getByRole("button", { name: "Pull listings", exact: true }).click();
  await expect(page.locator(".scan-progress")).toBeVisible();
  await page.evaluate(() => (window as any).__scanControl.finish());
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(setup).toHaveCount(0);
  await expect(page.locator('[data-listing-id="one"]').getByRole("checkbox")).toBeChecked();
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
});

test("the persistent header and full-page step bar stay above portfolio and optional setup at 320, 390 and desktop widths", async ({ page }) => {
  await page.goto("/");
  const workflow = page.locator("main > .journey-progress > .workflow-steps");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectWorkflow(workflow, 3);
    await expectPageWorkflowAbove(workflow, page.locator(".portfolio"));
    await expect(page.locator(".portfolio .workflow-steps")).toHaveCount(0);
    await expect(page.locator(".verification-badge")).toHaveText("NIP-05: Skipped / not verified");
    await page.locator(".verification-badge").click();
    await expectWorkflow(workflow, 2);
    await expectPageWorkflowAbove(workflow, page.locator(".verification-card"));
    await expect(page.locator(".topbar .wordmark")).toBeVisible();
    await expect(page.locator(".topbar .language-picker")).toBeVisible();
    await expect(page.locator(".nip05-field input")).toHaveCSS("color", "rgb(0, 0, 0)");
    await expect(page.locator(".nip05-primary")).toHaveCSS("color", "rgb(0, 0, 0)");
    await expectNoHorizontalOverflow(page.locator("html"));
    await page.getByRole("button", { name: "Skip for now", exact: true }).click();
    await expect(page.locator(".verification-card")).toHaveCount(0);
  }
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_nip05", "check_nip05"].includes(command)))).toEqual([]);
});

test("publishing a matching domain requires separate approval and continuing preserves its linked status", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => { (window as any).__fixtureControl.state.nip05.setup = "not-started"; });
  await page.locator(".verification-badge").click();
  const setup = page.locator(".verification-card");
  await setup.getByRole("button", { name: "Check live mapping", exact: true }).click();
  await expect(setup.locator(".nip05-status")).toContainText("Domain matches / not published");
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "publish_nip05"))).toEqual([]);
  await setup.getByRole("button", { name: "Publish identifier", exact: true }).click();
  await expect(setup.locator(".nip05-status")).toContainText("Domain linked to profile");
  await setup.getByRole("button", { name: "Continue to review", exact: true }).click();
  await expect(setup).toHaveCount(0);
  await expect(page.locator(".verification-badge")).toHaveText("NIP-05: Domain linked to profile");
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "publish_nip05").map(({ args }: { args: unknown }) => args))).toEqual([{ identifier: "agency@agency.be" }]);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["skip_nip05", "save_profile"].includes(command)))).toEqual([]);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
});

test("a local profile image is not saved until approval, stays pending on upload failure, and retries the approved delivery", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Brokerage profile", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading", { name: "Public profile", exact: true })).toBeVisible();
  await dialog.getByRole("button", { name: "Upload an image", exact: true }).click();
  await dialog.getByRole("button", { name: "Choose an image", exact: true }).click();
  await expect(dialog.locator(".picture-preview")).toContainText("brokerage.jpg");
  await expect(dialog.locator(".picture-preview img")).toHaveJSProperty("naturalWidth", 2);
  await expectNoHorizontalOverflow(dialog);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_changes"].includes(command)))).toEqual([]);
  await dialog.locator('input[name="name"]').fill("Approved broker");
  await page.evaluate(() => { (window as any).__fixtureControl.profilePendingImages = true; });
  await dialog.getByRole("button", { name: "Publish updated profile", exact: true }).click();
  await expect(dialog.locator(".inline-warning")).toContainText("Image server unavailable");
  await expect(dialog.getByRole("button", { name: "Publish updated profile", exact: true })).toBeDisabled();
  await expect(dialog.locator(".picture-preview")).toHaveCount(0);
  const saves = await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "save_profile"));
  expect(saves).toHaveLength(1);
  expect(saves[0].args).toMatchObject({ profile: { name: "Approved broker", picture: null }, acceptTerms: false, pictureAttachment: "local-picture" });
  await dialog.getByRole("button", { name: "Retry approved profile", exact: true }).click();
  await expect(dialog.locator(".inline-warning")).toHaveCount(0);
  await expect(dialog.getByRole("status")).toContainText("Further edits still need your approval");
  await expect(dialog.locator('input[name="name"]')).toHaveValue("Approved broker");
  await expect(dialog.locator(".picture-preview")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "retry_deliveries").map(({ args }: { args: unknown }) => args))).toEqual([{ ids: ["profile-delivery"] }]);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "save_profile"))).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  await dialog.getByRole("button", { name: "Use an image link", exact: true }).click();
  await expect(dialog.locator('input[name="picture"]')).toHaveValue("https://blossom.vastgoed.net/approved-profile.jpg");
  await page.evaluate(() => { (window as any).__fixtureControl.profilePendingImages = false; });
  await dialog.locator('input[name="name"]').fill("Further approved edit");
  await dialog.getByRole("button", { name: "Publish updated profile", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  const further = await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "save_profile"));
  expect(further).toHaveLength(2);
  expect(further[1].args).toMatchObject({ pictureAttachment: null, profile: { picture: "https://blossom.vastgoed.net/approved-profile.jpg" } });
});

test("a refused profile upload can be stopped before approving a replacement link", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Brokerage profile", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Upload an image", exact: true }).click();
  await dialog.getByRole("button", { name: "Choose an image", exact: true }).click();
  await page.evaluate(() => { (window as any).__fixtureControl.profilePendingImages = true; });
  await dialog.getByRole("button", { name: "Publish updated profile", exact: true }).click();
  await expect(dialog.locator(".inline-warning")).toContainText("Your profile stays public");
  await dialog.getByRole("button", { name: "Stop image upload", exact: true }).click();
  await expect(dialog.locator(".inline-warning")).toHaveCount(0);
  await dialog.getByRole("button", { name: "Use an image link", exact: true }).click();
  await dialog.locator('input[name="picture"]').fill("https://agency.be/replacement.jpg");
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "save_profile"))).toHaveLength(1);
  await page.evaluate(() => { (window as any).__fixtureControl.profilePendingImages = false; });
  await dialog.getByRole("button", { name: "Publish updated profile", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "cancel_profile_upload").map(({ args }: { args: unknown }) => args))).toEqual([{ id: "profile-delivery" }]);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
});

test("the minimal stepbar stays compact in all languages at narrow and wide sizes", async ({ page }) => {
  await page.goto("/");
  const workflow = page.locator("main > .journey-progress > .workflow-steps");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    for (const language of ["en", "nl", "fr", "de"]) {
      await page.locator(".language-picker").selectOption(language);
      await expect(workflow.locator('[aria-current="step"]')).toHaveCount(1);
      await expect(workflow.locator("li.skipped")).toHaveCount(1);
      const bounds = (await workflow.boundingBox())!;
      expect(bounds.height).toBeLessThanOrEqual(width <= 720 ? 128 : 64);
      await expect(workflow).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
      await expect(workflow.locator(".workflow-number").first()).toHaveCSS("width", "24px");
      const ids = (await workflow.getAttribute("aria-describedby"))!.split(" ");
      for (const id of ids) await expect(workflow.locator(`[id="${id}"]`)).toHaveCount(1);
      await expectNoHorizontalOverflow(workflow);
      await expectNoHorizontalOverflow(page.locator("html"));
    }
  }
});

test("profile and scan forms use the full content rail at 320, 390 and desktop widths", async ({ page }, testInfo) => {
  await page.goto("/");
  const pageWorkflow = page.locator("main > .journey-progress > .workflow-steps");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("button", { name: "Brokerage profile", exact: true }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("heading", { name: "Public profile", exact: true })).toBeVisible();
    const bar = (await pageWorkflow.boundingBox())!;
    const card = (await dialog.boundingBox())!;
    expect(Math.abs(bar.width - card.width)).toBeLessThanOrEqual(1);
    expect(Math.abs(bar.x - card.x)).toBeLessThanOrEqual(1);
    await expectNoHorizontalOverflow(dialog);
    await expectNoHorizontalOverflow(dialog.locator("form"));
    if (width === 320) await page.screenshot({ path: testInfo.outputPath("minimal-profile.png") });
    await dialog.getByRole("button", { name: "Close", exact: true }).click();
    await page.getByRole("button", { name: "Sync website", exact: true }).click();
    const scan = page.getByRole("dialog");
    await expect(scan.getByRole("heading", { name: "Import Listing Scan", exact: true })).toBeVisible();
    const step = (await scan.locator(".workflow-steps").boundingBox())!;
    const form = (await scan.locator("form").boundingBox())!;
    expect(Math.abs(step.width - form.width)).toBeLessThanOrEqual(1);
    expect(Math.abs(step.x - form.x)).toBeLessThanOrEqual(1);
    await expectNoHorizontalOverflow(scan);
    await scan.getByRole("button", { name: "Cancel", exact: true }).click();
  }
});

test("workflow translations and black text remain readable without mobile or modal overflow", async ({
  page,
}, testInfo) => {
  await page.goto("/");
  const search = page.getByRole("textbox", {
    name: "Search title, location or reference",
  });
  const disabledReview = page.getByRole("button", {
    name: "Review selected (0)",
    exact: true,
  });
  await expect(disabledReview).toBeDisabled();
  await expect(disabledReview).toHaveCSS("color", "rgb(0, 0, 0)");
  await expect(disabledReview).toHaveCSS(
    "-webkit-text-fill-color",
    "rgb(0, 0, 0)",
  );
  await expect(disabledReview).toHaveCSS("opacity", "1");
  await expect(search).toHaveCSS("color", "rgb(0, 0, 0)");
  expect(
    await search.evaluate((input) => ({
      color: getComputedStyle(input, "::placeholder").color,
      opacity: getComputedStyle(input, "::placeholder").opacity,
    })),
  ).toEqual({ color: "rgb(0, 0, 0)", opacity: "1" });
  for (const selector of [
    ".portfolio-heading h1",
    ".portfolio-heading p",
    ".listing-meta",
    ".listing-price",
    ".badge.attention",
    ".include-label",
    ".cover-link",
    ".selection-summary span",
  ]) {
    await expect(page.locator(selector).first()).toHaveCSS(
      "color",
      "rgb(0, 0, 0)",
    );
  }
  for (const [language, labels, current] of [
    ["en", ["Connect", "Domain identity", "Review", "Publish"], "Step 3 of 4"],
    ["nl", ["Koppelen", "Domeinidentiteit", "Controleren", "Publiceren"], "Stap 3 van 4"],
    ["fr", ["Connecter", "Identit\u00e9 de domaine", "V\u00e9rifier", "Publier"], "\u00c9tape 3 sur 4"],
    ["de", ["Verbinden", "Domain-Identit\u00e4t", "Pr\u00fcfen", "Ver\u00f6ffentlichen"], "Schritt 3 von 4"],
  ] as const) {
    await page.locator(".language-picker").selectOption(language);
    const workflow = page.locator("main .workflow-steps");
    await expect(workflow).toHaveAttribute("lang", language);
    await expect(
      workflow.locator(".workflow-name"),
    ).toHaveText([...labels]);
    await expect(workflow.locator(".workflow-current")).toHaveText(current);
    await expect(workflow.locator('[aria-current="step"]')).toHaveCount(1);
    await expect(workflow.getByRole("listitem").nth(2)).toHaveAttribute(
      "aria-current",
      "step",
    );
    await expect(workflow.getByRole("listitem").first()).toHaveCSS(
      "flex-direction",
      testInfo.project.name === "mobile" ? "column" : "row",
    );
    for (const selector of [
      ".workflow-current",
      ".workflow-help",
      ".workflow-list li",
    ]) {
      await expect(workflow.locator(selector).first()).toHaveCSS(
        "color",
        "rgb(0, 0, 0)",
      );
      await expect(workflow.locator(selector).first()).toHaveCSS(
        "font-size",
        "12px",
      );
    }
    await expect(
      workflow.locator('[aria-current="step"] .workflow-number'),
    ).toHaveCSS("border-top-width", "2px");
    await expectNoHorizontalOverflow(workflow);
    await expectNoHorizontalOverflow(page.locator("html"));
  }
  await page.locator(".language-picker").selectOption("en");
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expectWorkflow(dialog.locator(".workflow-steps"), 1);
  const website = dialog.getByRole("textbox", {
    name: "Website URL to scan",
    exact: true,
  });
  await website.fill("");
  await expect(website).toHaveAttribute("placeholder", "https://your-agency.be");
  expect(
    await website.evaluate(
      (input) => getComputedStyle(input, "::placeholder").color,
    ),
  ).toBe("rgb(0, 0, 0)");
  const pull = dialog.getByRole("button", { name: "Pull listings", exact: true });
  await expect(pull).toBeDisabled();
  await expect(pull).toHaveCSS("color", "rgb(0, 0, 0)");
  await expect(pull).toHaveCSS("opacity", "1");
  await expectNoHorizontalOverflow(dialog);
  expect(
    await dialog.evaluate((element) => {
      const bounds = element.getBoundingClientRect();
      return bounds.top >= 0 && bounds.bottom <= innerHeight;
    }),
  ).toBe(true);
});
