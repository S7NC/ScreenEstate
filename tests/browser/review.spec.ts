import { expect, test } from "@playwright/test";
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
  images: ["https://images.agency.be/house.jpg"],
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

test.beforeEach(async ({ page }) => {
  const listings = [
    makeListing("one", "Garden house"),
    { ...makeListing("two", "Canal apartment"), price: null },
    {
      ...makeListing("extra", "Existing listing"),
      eventId: "original-extra-event",
    },
  ];
  const state: AppState = {
    identity: {
      publicKey: "fixture-public-key",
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
          if (command === "client_state") return structuredClone(state);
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

test("checkboxes visibly select, clear and publish exactly the filtered selection", async ({
  page,
}, testInfo) => {
  const externalRequests: string[] = [];
  page.on("request", (request) => {
    if (request.url().startsWith("https://"))
      externalRequests.push(request.url());
  });
  await page.goto("/");
  const garden = page.locator('[data-listing-id="one"]');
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
  await expect(dialog).toContainText("Garden house");
  await expect(dialog).not.toContainText("Canal apartment");
  await expect(dialog.locator(".new-listing-preview")).toBeVisible();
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
  await expect(
    dialog.getByRole("button", { name: "Approve & publish", exact: true }),
  ).toBeDisabled();
  await dialog
    .getByRole("button", { name: "Review details", exact: true })
    .click();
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
  await form.getByRole("checkbox").check();
  await form
    .getByRole("button", { name: "Pull listings", exact: true })
    .click();
  const progress = page.locator(".scan-progress");
  await expect(progress).toBeVisible();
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
  await expect(progress.getByRole("progressbar")).toHaveAttribute("value", "3");
  await expect(progress.getByRole("progressbar")).toHaveAttribute("max", "8");
  await expect(progress.getByRole('progressbar')).toHaveJSProperty('position', 3 / 8);
  await expect(progress.locator(".scan-current-page")).toContainText(
    "/property/garden-house",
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
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  await page.evaluate(() => (window as any).__scanControl.finish());
  await expect(progress).toHaveCount(0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator(".scan-summary")).toContainText(
    "Sitemap scan complete",
  );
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
