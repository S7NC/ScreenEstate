import { expect, test, type Locator, type Page } from "@playwright/test";
import type { AiStatus } from "../../src/local-ai-api";
import {
  defaultSettings,
  type AppState,
  type Listing,
  type PublishProgress,
  type PublishResponse,
  type PublishStatus,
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

async function expectContext(page: Page, heading: Locator) {
  await expect(heading).toBeVisible();
  await expect(page.locator(".workflow-steps, .journey-progress")).toHaveCount(0);
  await expectNoHorizontalOverflow(heading);
}

async function expectHeadingAbove(heading: Locator, content: Locator) {
  const title = (await heading.boundingBox())!;
  const body = (await content.boundingBox())!;
  expect(title.y + title.height).toBeLessThanOrEqual(body.y + 1);
  await expectNoHorizontalOverflow(heading);
  await expectNoHorizontalOverflow(content);
}

async function importedDrafts(page: Page, count: number) {
  const drafts = await page.evaluate((count) => {
    const state = (window as any).__fixtureControl.state as AppState;
    const template = structuredClone(state.changes[0]!);
    const drafts = Array.from({ length: count }, (_, index) => {
      const draft = structuredClone(template.draft);
      Object.assign(draft, {
        id: `import-${index}`, reference: `import-${index}`, title: `Imported property ${index + 1}`,
        sourceUrl: `https://agency.be/property/import-${index}`, images: [],
      });
      delete draft.facts.jurisdiction;
      delete draft.facts.has_building;
      draft.facts.category = index % 2 ? "land" : "residential";
      draft.facts.offered_scope = index % 3 ? "unit" : "project";
      return draft;
    });
    state.listings = [...structuredClone(drafts), state.listings[2]!];
    state.changes = drafts.map((draft) => ({
      ...structuredClone(template), id: `change-${draft.id}`, listingId: draft.id, title: draft.title,
      draft, revision: `revision-${draft.id}`, canPublish: true,
      issues: [],
    }));
    return drafts;
  }, count);
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await expect(page.locator(".publication-readiness")).toContainText(`${count} ready`);
  return drafts;
}

async function chooseImportContext(page: Page) {
  const panel = page.locator(".publication-overview .import-context");
  await panel.locator(":scope > summary").click();
  await panel.getByRole("combobox", { name: "Country", exact: true }).selectOption("BE");
  await panel.getByRole("combobox", { name: "Region", exact: true }).selectOption("BE-VLG");
  await panel.getByRole("combobox", { name: "Existing building (optional)", exact: true }).selectOption("true");
  return panel;
}

test.beforeEach(async ({ page, baseURL }) => {
  await page.route("**/*", (route) =>
    new URL(route.request().url()).origin === new URL(baseURL!).origin
      ? route.continue()
      : route.abort(),
  );
  const listings = [
    makeListing("one", "Garden house"),
    { ...makeListing("two", "Canal apartment"), price: { amount: "395000", currency: "", frequency: null } },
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
      canPublish: !draft.price || !!draft.price.currency,
      issues: !draft.price || draft.price.currency
        ? []
        : ["Price requires an exact nonnegative decimal and an uppercase three-letter currency"],
    })),
    scan: null,
    deliveries: [],
    previews: {},
    previewErrors: {},
  };
  // UI contract fixture only. Rust tests verify validation, signatures and selected-only delivery.
  await page.addInitScript((initial: AppState) => {
    const state = structuredClone(initial);
    const published: { id: string; revision: string }[][] = [];
    const previewRequests: string[][] = [];
    const openedUrls: string[] = [];
    const ipcCalls: { command: string; args: Record<string, any> }[] = [];
    const control = {
      state, profilePendingImages: false, failPublishListener: false, retryError: "", retryAcceptedBeforeError: 0,
      holdEdits: false, failEditId: "",
      changeAfterEdit: null as { listingId: string; id?: string; revision?: string } | null,
    };
    const pendingEdits: (() => void)[] = [];
    // Generate a real, browser-decodable JPEG without fetching a fixture asset.
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 2;
    const context = canvas.getContext("2d")!;
    context.fillStyle = "#d8dfcd";
    context.fillRect(0, 0, 2, 2);
    const preview = canvas.toDataURL("image/jpeg");
    let callbackId = 0;
    const callbacks = new Map<number, (event: unknown) => void>();
    const listeners = new Map<number, { event: string; handler: number }>();
    const ai: AiStatus = {
      enabled: false, runtimeAvailable: true, modelReady: false, downloading: false,
      downloadedBytes: 0, totalBytes: 0, modelName: "Controlled local model",
    };
    let finishAi: ((status: AiStatus) => void) | undefined;
    let failAi: ((reason: string) => void) | undefined;
    function emitAi(values: Partial<AiStatus>) {
      Object.assign(ai, values);
      for (const [id, listener] of listeners) {
        if (listener.event === "local-ai-progress") callbacks.get(listener.handler)?.({ event: listener.event, id, payload: structuredClone(ai) });
      }
    }
    let scanId = "";
    let finishScan: ((state: AppState) => void) | undefined;
    let failScan: ((error: Error) => void) | undefined;
    let latest: ScanProgress;
    function emitProgress(values: Partial<ScanProgress>) {
      latest = { ...latest, ...values, scanId };
      for (const [id, listener] of listeners) {
        if (listener.event !== "scan-progress") continue;
        callbacks.get(listener.handler)?.({
          event: "scan-progress",
          id,
          payload: structuredClone(latest),
        });
      }
    }
    let latestPublish: PublishProgress;
    let finishPublish: ((response: PublishResponse) => void) | undefined;
    const queuedPublishEvents: (() => void)[] = [];
    function emitPublish(values: Partial<PublishProgress>) {
      const progress = { ...latestPublish, ...values };
      if (progress.batchId === latestPublish.batchId) latestPublish = progress;
      for (const [id, listener] of listeners) {
        if (listener.event !== "publish-progress") continue;
        callbacks.get(listener.handler)?.({ event: "publish-progress", id, payload: structuredClone(progress) });
      }
    }
    Object.assign(window, {
      isTauri: true,
      __published: published,
      __previewRequests: previewRequests,
      __openedUrls: openedUrls,
      __ipcCalls: ipcCalls,
      __fixtureControl: control,
      __editControl: {
        pending: () => pendingEdits.length,
        release: () => pendingEdits.shift()?.(),
      },
      __localAiControl: {
        status: ai,
        emit: emitAi,
        finish: () => {
          emitAi({ downloading: false, modelReady: true, downloadedBytes: ai.totalBytes, error: null });
          finishAi?.(structuredClone(ai));
          finishAi = failAi = undefined;
        },
        listeners: () => [...listeners.values()].filter((listener) => listener.event === "local-ai-progress").length,
      },
      __publishControl: {
        emit: emitPublish,
        queue: (values: Partial<PublishProgress>) => {
          const progress = structuredClone({ ...latestPublish, ...values });
          for (const [id, listener] of listeners) {
            if (listener.event !== "publish-progress") continue;
            const callback = callbacks.get(listener.handler)!;
            queuedPublishEvents.push(() => callback({ event: "publish-progress", id, payload: progress }));
          }
        },
        flushQueued: () => queuedPublishEvents.splice(0).forEach((dispatch) => dispatch()),
        listeners: () => [...listeners.values()].filter((listener) => listener.event === "publish-progress").length,
        finish: (statuses: PublishStatus[] = published.at(-1)!.map(({ id }) =>
          state.changes.find((change) => change.id === id)?.demo ? "demo" : "accepted")) => {
          const approvals = published.at(-1)!;
          if (statuses.length !== approvals.length) throw "One result is required per approval";
          const outcomes: PublishProgress["outcomes"] = approvals.map((approval, index) => {
            const change = state.changes.find((item) => item.id === approval.id)!;
            const status = statuses[index]!;
            return {
              id: ["demo", "held", "not-attempted"].includes(status) ? approval.id : `delivery-${approval.id}`,
              title: change.title, status,
              eventId: ["demo", "held", "not-attempted"].includes(status) ? null : `event-${approval.id}`,
              error: status === "failed" ? "Relay unavailable" : status === "pending-images" ? "Image server unavailable" : status === "rejected" ? "Relay refused listing" : null,
            };
          });
          const count = (status: PublishStatus) => statuses.filter((item) => item === status).length;
          const summary: PublishProgress = {
            batchId: latestPublish.batchId, phase: "complete", total: outcomes.length,
            processed: outcomes.filter((outcome) => !["held", "not-attempted"].includes(outcome.status)).length,
            accepted: count("accepted"), pendingImages: count("pending-images"), failed: count("failed"),
            rejected: count("rejected"), held: count("held"), notAttempted: count("not-attempted"),
            currentTitle: null, message: "", outcomes,
          };
          for (const [index, outcome] of outcomes.entries()) {
            if (["held", "not-attempted"].includes(outcome.status)) continue;
            const approval = approvals[index]!;
            if (outcome.status === "demo") {
              const draft = state.changes.find((change) => change.id === approval.id)!.draft;
              state.listings = state.listings.map((listing) => listing.id === draft.id ? structuredClone(draft) : listing);
              state.changes = state.changes.filter((change) => change.id !== approval.id);
              continue;
            }
            state.deliveries.unshift({ ...outcome, kind: "listing", status: outcome.status as "accepted" | "pending-images" | "failed" | "rejected" });
            if (outcome.status === "accepted") {
              state.changes = state.changes.filter((change) => change.id !== approval.id);
              state.listings.find((listing) => listing.id === approval.id)!.eventId = outcome.eventId;
            } else {
              state.changes.find((change) => change.id === approval.id)!.publicationBlocker = "pending-delivery";
            }
          }
          // Deliberately do not emit a terminal event: the command result is authoritative.
          finishPublish?.({ state: structuredClone(state), summary });
          finishPublish = undefined;
        },
      },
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
        listeners: () => [...listeners.values()].filter((listener) => listener.event === "scan-progress").length,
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
              !["scan-progress", "publish-progress", "local-ai-progress"].includes(args.event) ||
              args.target.kind !== "WebviewWindow" ||
              args.target.label !== "main"
            )
              throw "Incorrect event target";
            if (args.event === "publish-progress" && control.failPublishListener) throw "Live events unavailable";
            listeners.set(args.handler, { event: args.event, handler: args.handler });
            return args.handler;
          }
          if (command === "plugin:event|unlisten") {
            listeners.delete(args.eventId);
            return;
          }
          if (command === "local_ai_status") return structuredClone(ai);
          if (command === "set_local_ai_enabled") {
            ai.enabled = args.enabled;
            return structuredClone(ai);
          }
          if (command === "download_local_ai") {
            if (!ai.enabled || !ai.runtimeAvailable) throw "Explicit opt-in and runtime required";
            if (![...listeners.values()].some((listener) => listener.event === "local-ai-progress")) throw "Subscribe before downloading";
            emitAi({ downloading: true, downloadedBytes: 0, totalBytes: 2_500_000_000, error: null });
            return new Promise<AiStatus>((resolve, reject) => { finishAi = resolve; failAi = reject; });
          }
          if (command === "cancel_local_ai_download") {
            emitAi({ downloading: false, error: "Local AI operation cancelled." });
            failAi?.(ai.error!);
            finishAi = failAi = undefined;
            return structuredClone(ai);
          }
          if (command === "remove_local_ai") {
            emitAi({ modelReady: false, downloadedBytes: 0, error: null });
            return structuredClone(ai);
          }
          if (command === "scan_website") {
            if (![...listeners.values()].some((listener) => listener.event === "scan-progress"))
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
              interpreted: 0,
              interpretationTotal: 0,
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
            if (control.retryError && !control.retryAcceptedBeforeError) throw control.retryError;
            let retried = 0;
            for (const id of args.ids as string[]) {
              const delivery = state.deliveries.find((delivery) => delivery.id === id);
              if (!delivery) throw `Unknown delivery: ${id}`;
              delivery.status = "accepted";
              delivery.error = null;
              delivery.eventId ??= `retried-${delivery.id}-event`;
              if (delivery.kind === "listing") {
                const id = delivery.id.replace(/^delivery-/, "");
                state.changes = state.changes.filter((change) => change.id !== id);
                state.listings.find((listing) => listing.id === id)!.eventId = delivery.eventId;
              }
              retried++;
              if (control.retryError && retried >= control.retryAcceptedBeforeError) throw control.retryError;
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
            if (control.holdEdits) await new Promise<void>((resolve) => pendingEdits.push(resolve));
            if (listing.id === control.failEditId) throw "Private draft save failed";
            const change = state.changes.find(
              (c) => c.listingId === listing.id,
            )!;
            state.listings = state.listings.map((l) =>
              l.id === listing.id ? structuredClone(listing) : l,
            );
            Object.assign(change, {
              draft: structuredClone(listing),
              canPublish: !listing.price || (!!listing.price.amount && !!listing.price.currency),
              issues: [],
              revision: `reviewed-${listing.id}`,
            });
            if (control.changeAfterEdit) {
              const { listingId, ...values } = control.changeAfterEdit;
              Object.assign(state.changes.find((item) => item.listingId === listingId)!, values);
              control.changeAfterEdit = null;
            }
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
                       c.canPublish && c.fields.length > 0 && !c.publicationBlocker,
                  ),
              )
            )
              throw "Unsafe approval";
            if (!args.batchId || typeof args.batchId !== "string") throw "Missing batch ID";
            if (!control.failPublishListener && ![...listeners.values()].some((listener) => listener.event === "publish-progress"))
              throw "Progress listener must be registered before publishing";
            published.push(structuredClone(approvals));
            latestPublish = {
              batchId: args.batchId, phase: "preparing", total: approvals.length, processed: 0,
              accepted: 0, pendingImages: 0, failed: 0, rejected: 0, held: 0, notAttempted: approvals.length,
              currentTitle: null, message: "",
              outcomes: approvals.map((approval) => ({ id: approval.id, title: state.changes.find((change) => change.id === approval.id)!.title, status: "not-attempted", eventId: null, error: null })),
            };
            return new Promise<PublishResponse>((resolve) => { finishPublish = resolve; });
          }
          throw `Unexpected IPC command: ${command}`;
        },
      },
    });
  }, state);
});

for (const count of [2, 3, 55]) {
  test(`shared context completes only confirmed missing fields across all ${count} imports, including hidden search results`, async ({ page }) => {
    await page.goto("/");
    const original = await importedDrafts(page, count);
    await page.getByRole("checkbox", { name: "Include Imported property 1 in upload", exact: true }).check();
    await page.getByRole("textbox", { name: "Search title, location or reference", exact: true }).fill("Imported property 1");
    await expect(page.locator(`[data-listing-id="import-${count - 1}"]`)).toHaveCount(0);
    const panel = page.locator(".publication-overview .import-context");
    await expect(panel).not.toHaveAttribute("open");
    const context = await chooseImportContext(page);
    await expect(context.locator(".import-context-scope")).toHaveText(`${count} imported drafts with absent details across ${count} pending changes, including listings hidden by search.`);
    await expect(context.getByRole("list", { name: "Affected drafts and fields", exact: true }).getByRole("listitem")).toHaveCount(count);
    await expect(context.locator(".import-context-count")).toHaveText(`${count} drafts will receive the listed missing fields.`);
    const complete = context.getByRole("button", { name: `Complete ${count} private drafts`, exact: true });
    await expect(complete).toBeDisabled();
    expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "edit_listing"))).toEqual([]);
    await context.getByRole("checkbox").check();
    await complete.click();
    await expect(page.locator(".success-notice")).toContainText(`Shared details saved to ${count} private drafts. Nothing was published.`);
    const edits: Listing[] = await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "edit_listing").map(({ args }: { args: { listing: Listing } }) => args.listing));
    expect(edits).toEqual(original.map((draft) => ({ ...draft, facts: { ...draft.facts, jurisdiction: "BE-VLG", has_building: "true" } })));
    await expect(context.getByRole("checkbox")).not.toBeChecked();
    await expect(page.locator(".publication-readiness")).toHaveText(`${count} ready to publish`);
    await expect(page.locator('[data-listing-id="import-0"]')).toHaveClass(/selected/);
    expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["publish_changes", "publish_nip05", "save_profile", "retry_deliveries"].includes(command)))).toEqual([]);
    expect(await page.evaluate(() => (window as any).__fixtureControl.state.deliveries)).toEqual([]);
  });
}

test("shared context preserves explicit false, blank and conflicting values and fits narrow and desktop screens", async ({ page }) => {
  await page.goto("/");
  await importedDrafts(page, 3);
  const original: Listing[] = await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    state.changes[0]!.draft.facts.extension = ["Keep", "both"];
    state.changes[0]!.draft.warnings = ["No floor plan available"];
    state.changes[1]!.draft.facts.has_building = "false";
    Object.assign(state.changes[2]!.draft.facts, { jurisdiction: "BE-WAL", has_building: "" });
    state.listings = state.changes.map(({ draft }) => structuredClone(draft));
    return state.listings;
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  const panel = await chooseImportContext(page);
  await expect(panel.locator("[data-change-id]")).toHaveCount(2);
  await expect(panel.locator('[data-change-id="change-import-1"]')).not.toContainText("Existing building");
  await panel.locator(".import-context-skipped summary").click();
  await expect(panel.getByRole("list", { name: "Skipped drafts and reasons", exact: true })).toContainText("Existing country or region does not exactly match the chosen combination; nothing changed.");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await panel.scrollIntoViewIfNeeded();
    await expectNoHorizontalOverflow(panel);
    await expectNoHorizontalOverflow(panel.locator("form"));
    await expectNoHorizontalOverflow(page.locator("html"));
    for (const control of await panel.locator("select, button").all()) await expectNoHorizontalOverflow(control);
  }
  await panel.getByRole("checkbox").check();
  await panel.getByRole("button", { name: "Complete 2 private drafts", exact: true }).click();
  await expect(page.locator(".success-notice")).toContainText("Shared details saved to 2 private drafts");
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.listings)).toEqual([
    { ...original[0]!, facts: { ...original[0]!.facts, jurisdiction: "BE-VLG", has_building: "true" } },
    { ...original[1]!, facts: { ...original[1]!.facts, jurisdiction: "BE-VLG" } },
    original[2],
  ]);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
});

for (const failure of ["edit error", "stale revision", "changed id"]) {
  test(`shared context saves sequentially and stops after ${failure}, retaining completed private drafts`, async ({ page }) => {
    await page.goto("/");
    const original = await importedDrafts(page, 3);
    await page.evaluate((failure) => {
      const control = (window as any).__fixtureControl;
      control.holdEdits = true;
      if (failure === "edit error") control.failEditId = "import-1";
      else control.changeAfterEdit = {
        listingId: "import-1", ...(failure === "stale revision" ? { revision: "newer-import-revision" } : { id: "replacement-change" }),
      };
    }, failure);
    const panel = await chooseImportContext(page);
    await panel.getByRole("checkbox").check();
    await panel.getByRole("button", { name: "Complete 3 private drafts", exact: true }).click();
    await expect.poll(() => page.evaluate(() => (window as any).__editControl.pending())).toBe(1);
    await expect(panel.locator("form")).toHaveAttribute("aria-busy", "true");
    for (const control of await panel.locator("select, input, button").all()) await expect(control).toBeDisabled();
    await expect(page.getByRole("button", { name: "Refresh from Nostr", exact: true })).toBeDisabled();
    await expect(page.locator(".publication-overview-actions button")).toBeDisabled();
    await expect(page.locator(".busy-toast")).toContainText("Completing shared private draft details...");
    await panel.locator("form").evaluate((form) => form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
    expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "edit_listing"))).toHaveLength(1);
    await page.evaluate(() => (window as any).__editControl.release());
    if (failure === "edit error") {
      await expect.poll(() => page.evaluate(() => (window as any).__editControl.pending())).toBe(1);
      await expect(panel.locator("form")).toHaveAttribute("aria-busy", "true");
      await page.evaluate(() => (window as any).__editControl.release());
    }
    await expect(page.getByRole("alert")).toContainText(failure === "edit error"
      ? "Private draft save failed" : "A draft changed while saving. Review the current missing details before trying again.");
    await expect(page.locator(".success-notice")).toContainText("Shared details saved to 1");
    await expect(page.locator(".success-notice")).toContainText("Nothing was published.");
    await expect(panel.locator("form")).toHaveAttribute("aria-busy", "false");
    await expect(panel.getByRole("checkbox")).not.toBeChecked();
    await expect(panel.locator(".import-context-count")).toHaveText("2 drafts will receive the listed missing fields.");
    await expect(page.locator(".busy-toast")).toHaveCount(0);
    const edits: string[] = await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "edit_listing").map(({ args }: { args: { listing: Listing } }) => args.listing.id));
    expect(edits).toEqual(failure === "edit error" ? ["import-0", "import-1"] : ["import-0"]);
    expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "client_state"))).toHaveLength(failure === "edit error" ? 2 : 1);
    const drafts: Listing[] = await page.evaluate(() => (window as any).__fixtureControl.state.changes.map(({ draft }: { draft: Listing }) => draft));
    expect(drafts).toEqual([
      { ...original[0]!, facts: { ...original[0]!.facts, jurisdiction: "BE-VLG", has_building: "true" } },
      ...original.slice(1),
    ]);
    expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
    expect(await page.evaluate(() => (window as any).__fixtureControl.state.deliveries)).toEqual([]);
  });
}

test("AI suggestions disclose exact source quotes on cards and selected review, with a global assisted-draft count", async ({ page }) => {
  await page.goto("/");
  await importedDrafts(page, 3);
  const evidence = [
    "Local AI suggestion: bedrooms=3; source: Three bedrooms overlooking the garden.",
    "Local AI suggestion: living_area=125; source: Living area 125 m2.",
  ];
  await page.evaluate((evidence) => {
    const state = (window as any).__fixtureControl.state as AppState;
    state.changes[0]!.draft.warnings = [...evidence, "No floor plan available"];
    state.changes[1]!.draft.warnings = ["Local AI suggestion: bedrooms=2; source: Two bedrooms beside the canal."];
    state.changes[2]!.draft.warnings = ["No floor plan available"];
    state.listings = state.changes.map(({ draft }) => structuredClone(draft));
  }, evidence);
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  const note = page.locator(".publication-scan-warning");
  await expect(note).toHaveText("Local AI suggested fields for 2 listings. Review the source evidence before approving publication.");
  const first = page.locator('[data-listing-id="import-0"]');
  await first.getByText("Local AI suggestions and source evidence", { exact: true }).click();
  await expect(first.locator(".ai-evidence p")).toHaveText(evidence);
  await expect(first.locator(".ai-evidence")).not.toContainText("No floor plan available");
  const search = page.getByRole("textbox", { name: "Search title, location or reference", exact: true });
  await search.fill("Imported property 3");
  await expect(page.locator(".listing-card .ai-evidence")).toHaveCount(0);
  await expect(note).toContainText("2 listings");
  await search.fill("");
  await first.getByRole("checkbox").check();
  await page.locator('[data-listing-id="import-2"]').getByRole("checkbox").check();
  await page.getByRole("button", { name: "Review selected (2)", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.locator(".diff-card")).toHaveCount(2);
  await dialog.getByText("Local AI suggestions and source evidence", { exact: true }).click();
  await expect(dialog.locator(".ai-evidence p")).toHaveText(evidence);
  await expect(dialog).not.toContainText("Two bedrooms beside the canal");
  await expectNoHorizontalOverflow(dialog);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["edit_listing", "publish_changes", "publish_nip05", "save_profile"].includes(command)))).toEqual([]);
});

test("one click publishes all ready listings across filters and selections, with live progress and a persistent quiet success", async ({ page }, testInfo) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    state.nip05.setup = "not-started";
    state.changes[1]!.canPublish = true;
    state.changes[1]!.issues = [];
    state.changes[1]!.draft.price = { amount: "405000", currency: "EUR", frequency: null };
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await page.getByRole("checkbox", { name: "Include Garden house in upload" }).check();
  await page.getByRole("textbox", { name: "Search title, location or reference" }).fill("Existing");
  await expect(page.locator(".listing-card")).toHaveCount(1);
  await expect(page.locator(".publication-readiness")).toHaveText("2 ready to publish");
  await page.getByRole("button", { name: "Publish all 2 listings", exact: true }).click();
  const dialog = page.getByRole("dialog");
  const activity = dialog.locator(".publish-activity");
  await expect(dialog.getByRole("heading", { name: "Publishing your listings", exact: true })).toBeVisible();
  await expect(dialog.locator(".workflow-steps, .diff-card")).toHaveCount(0);
  await expect(activity.locator(".publish-stage")).toHaveText("Preparing your listings");
  await expect(dialog.getByRole("progressbar")).toHaveAttribute("value", "0");
  await expect(dialog.getByRole("progressbar")).toHaveAttribute("max", "2");
  await expect(dialog.getByRole("button")).toHaveCount(0);
  await expect(page.locator("main")).toHaveAttribute("inert");
  await expect.poll(() => page.evaluate(() => (window as any).__publishControl.listeners())).toBe(1);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([[
    { id: "one", revision: "revision-one" }, { id: "two", revision: "revision-two" },
  ]]);
  const command = await page.evaluate(() => (window as any).__ipcCalls.find(({ command }: { command: string }) => command === "publish_changes"));
  expect(command.args.batchId).toMatch(/^[\da-f-]{36}$/);
  expect(Object.keys(command.args).sort()).toEqual(["approvals", "batchId"]);
  await page.evaluate(() => (window as any).__publishControl.emit({ batchId: "unrelated-batch", phase: "complete", processed: 99, accepted: 99 }));
  await expect(activity.locator(".publish-attempt-count")).toHaveText("0 / 2 attempts processed");
  await page.evaluate(() => (window as any).__publishControl.emit({
    phase: "publishing", processed: 1, accepted: 1, notAttempted: 1, currentTitle: "Canal apartment",
  }));
  await expect(activity.locator(".publish-stage")).toHaveText("Sending listings to your relay");
  await expect(activity.locator(".publish-current strong")).toHaveText("Canal apartment");
  await expect(dialog.getByRole("progressbar")).toHaveJSProperty("position", 0.5);
  await expect(activity.locator(".publish-scan-line")).toHaveCSS("animation-name", "publish-scan");
  await page.keyboard.press("Escape");
  await page.locator(".modal-backdrop").click({ position: { x: 1, y: 1 } });
  await expect(activity).toBeVisible();
  await expectNoHorizontalOverflow(dialog);
  await expectNoHorizontalOverflow(activity);
  await page.screenshot({ path: testInfo.outputPath("publishing.png") });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect(activity.locator(".publish-scan-line")).toHaveCSS("animation-name", "none");
  await page.evaluate(() => (window as any).__publishControl.finish());
  await expect(dialog.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeVisible();
  await expect(activity.locator(".publish-success-count")).toHaveText("2 listings accepted by your relay.");
  await expect(activity.locator(".publish-attempt-count")).toHaveText("2 / 2 attempts processed");
  await expect(dialog.getByRole("progressbar")).toHaveCount(0);
  await expect(activity.locator(".publish-seal")).toBeVisible();
  await expect(page.locator('[class*="confetti"], canvas')).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: "Connect your domain (optional)", exact: true })).toBeVisible();
  await expect(page.locator(".verification-card")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => (window as any).__publishControl.listeners())).toBe(0);
  await page.evaluate(() => (window as any).__publishControl.emit({ phase: "failed", accepted: 0, message: "Late event" }));
  await expect(activity.locator(".publish-message")).toHaveCount(0);
  await dialog.getByText("Listing results (2)", { exact: true }).click();
  await expect(activity.locator(".publish-outcome-status")).toHaveText(["Published", "Published"]);
  await expectNoHorizontalOverflow(dialog);
  await expectNoHorizontalOverflow(activity);
  await page.screenshot({ path: testInfo.outputPath("published.png") });
  await dialog.getByRole("button", { name: "View listings", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.locator("main")).not.toHaveAttribute("inert");
  await page.getByRole("textbox", { name: "Search title, location or reference" }).fill("");
  await expect(page.locator(".listing-card")).toHaveCount(3);
  await expect(page.locator(".publication-overview")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["prepare_nip05", "check_nip05", "skip_nip05", "publish_nip05", "save_profile"].includes(command)))).toEqual([]);
});

test("bulk eligibility excludes blocked and unchanged drafts and works without live events", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => {
    const control = (window as any).__fixtureControl;
    control.failPublishListener = true;
    const state = control.state as AppState;
    const template = state.changes[0]!;
    for (const [id, title] of [["blocked", "Pending approved delivery"], ["unchanged", "No changed fields"]]) {
      const change = structuredClone(template);
      Object.assign(change, { id, listingId: id, title, revision: `revision-${id}` });
      Object.assign(change.draft, { id, title });
      if (id === "blocked") change.publicationBlocker = "pending-delivery";
      else change.fields = [];
      state.changes.push(change);
      state.listings.push(change.draft);
    }
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await expect(page.locator(".publication-readiness")).toContainText("1 ready to publish");
  await expect(page.locator(".publication-readiness")).toContainText("3 need attention");
  await page.getByRole("button", { name: "Publish 1 ready listing", exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  await expect(page.getByRole("dialog").getByRole("heading", { name: "Publishing your listings", exact: true })).toBeVisible();
  await page.evaluate(() => (window as any).__publishControl.finish());
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeVisible();
  expect(await page.evaluate(() => (window as any).__published)).toEqual([[{ id: "one", revision: "revision-one" }]]);
  await dialog.getByRole("button", { name: "View listings", exact: true }).click();
  await expect(page.locator(".publication-readiness")).toContainText("0 ready to publish");
  await expect(page.getByRole("button", { name: "Publish 0 ready listings", exact: true })).toBeDisabled();
});

test("partial results keep failed and image-pending deliveries visible and retry only their original deliveries", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    state.nip05.setup = "not-started";
    state.changes[1]!.canPublish = true;
    state.changes[1]!.issues = [];
    const change = structuredClone(state.changes[0]!);
    Object.assign(change, { id: "three", listingId: "three", title: "Riverside home", revision: "revision-three" });
    Object.assign(change.draft, { id: "three", title: "Riverside home" });
    state.changes.push(change);
    state.listings.push(change.draft);
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await page.getByRole("button", { name: "Publish all 3 listings", exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  // An optimistic live event must not override the final authoritative partial result.
  await page.evaluate(() => (window as any).__publishControl.emit({ phase: "publishing", processed: 3, accepted: 3, notAttempted: 0 }));
  await page.evaluate(() => (window as any).__publishControl.finish(["accepted", "failed", "pending-images"]));
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading", { name: "1 published, 2 need attention", exact: true })).toBeVisible();
  await expect(dialog.locator(".publish-outcome-status")).toHaveText(["Published", "Failed", "Images pending"]);
  await expect(dialog.locator(".publish-count-accepted dd")).toHaveText("1");
  await expect(dialog.locator(".publish-count-pendingImages dd")).toHaveText("1");
  await expect(dialog.locator(".publish-count-failedStatus dd")).toHaveText("1");
  await expect(dialog.getByText("Listings with pending images are not counted as published.", { exact: true })).toBeVisible();
  await expect(dialog.locator(".publish-seal")).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: "Connect your domain (optional)", exact: true })).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "retry_deliveries"))).toEqual([]);
  await expectNoHorizontalOverflow(dialog);
  await expectNoHorizontalOverflow(dialog.locator(".publish-activity"));
  await dialog.getByRole("button", { name: "Retry eligible deliveries (2)", exact: true }).click();
  await expect(dialog.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeVisible();
  await expect(dialog.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeFocused();
  await expect(dialog.locator(".publish-success-count")).toHaveText("3 listings accepted by your relay.");
  await expect(dialog.getByRole("button", { name: "Connect your domain (optional)", exact: true })).toBeVisible();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "retry_deliveries").map(({ args }: { args: unknown }) => args))).toEqual([{ ids: ["delivery-two", "delivery-three"] }]);
  expect(await page.evaluate(() => (window as any).__published)).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.deliveries.map(({ eventId }: { eventId: string }) => eventId).sort())).toEqual(["event-one", "event-three", "event-two"]);
  await dialog.getByRole("button", { name: "View listings", exact: true }).click();
  await expect(page.locator(".listing-card")).toHaveCount(4);
  await expect(page.locator(".verification-card")).toHaveCount(0);
});

test("a retry that accepts one delivery before failing preserves recovered results and retries only the remainder", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    state.nip05.setup = "not-started";
    state.changes[1]!.canPublish = true;
    state.changes[1]!.issues = [];
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await page.getByRole("button", { name: "Publish all 2 listings", exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  await page.evaluate(() => (window as any).__publishControl.finish(["failed", "pending-images"]));
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading", { name: "0 published, 2 need attention", exact: true })).toBeVisible();
  await page.evaluate(() => {
    const control = (window as any).__fixtureControl;
    control.retryError = "Retry interrupted after first delivery";
    control.retryAcceptedBeforeError = 1;
  });
  await dialog.getByRole("button", { name: "Retry eligible deliveries (2)", exact: true }).click();
  const partialHeading = dialog.getByRole("heading", { name: "1 published, 1 needs attention", exact: true });
  await expect(partialHeading).toBeVisible();
  await expect(partialHeading).toBeFocused();
  await expect(dialog.locator(".publish-outcome-status")).toHaveText(["Published", "Images pending"]);
  await expect(dialog.locator(".publish-count-accepted dd")).toHaveText("1");
  await expect(dialog.locator(".publish-count-pendingImages dd")).toHaveText("1");
  await expect(dialog.locator(".publish-count-failedStatus")).toHaveCount(0);
  await expect(dialog.locator(".publish-message")).toHaveText("Retry interrupted after first delivery");
  await expect(dialog.getByRole("button", { name: "Retry eligible delivery (1)", exact: true })).toBeEnabled();
  await expect(dialog.getByRole("button", { name: "Connect your domain (optional)", exact: true })).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.deliveries.map(({ id, status }: { id: string; status: string }) => ({ id, status })))).toEqual([
    { id: "delivery-two", status: "pending-images" }, { id: "delivery-one", status: "accepted" },
  ]);
  await page.evaluate(() => { (window as any).__fixtureControl.retryError = ""; });
  await dialog.getByRole("button", { name: "Retry eligible delivery (1)", exact: true }).click();
  const successHeading = dialog.getByRole("heading", { name: "Your portfolio is published", exact: true });
  await expect(successHeading).toBeVisible();
  await expect(successHeading).toBeFocused();
  await expect(dialog.locator(".publish-success-count")).toHaveText("2 listings accepted by your relay.");
  await expect(dialog.locator(".publish-message")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "retry_deliveries").map(({ args }: { args: unknown }) => args))).toEqual([
    { ids: ["delivery-one", "delivery-two"] }, { ids: ["delivery-two"] },
  ]);
  expect(await page.evaluate(() => (window as any).__published)).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.deliveries.map(({ eventId }: { eventId: string }) => eventId).sort())).toEqual(["event-one", "event-two"]);
});

test("failed retry keeps its error accessible inside the publication modal", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Publish 1 ready listing", exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  await page.evaluate(() => (window as any).__publishControl.finish(["failed"]));
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading", { name: "0 published, 1 needs attention", exact: true })).toBeVisible();
  await page.evaluate(() => { (window as any).__fixtureControl.retryError = "Retry connection failed"; });
  await dialog.getByRole("button", { name: "Retry eligible delivery (1)", exact: true }).click();
  await expect(dialog.getByRole("button", { name: "Retry eligible delivery (1)", exact: true })).toBeEnabled();
  await expect(dialog.locator(".publish-outcome-status")).toHaveText("Failed");
  expect(await page.evaluate(() => (window as any).__published)).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "retry_deliveries").map(({ args }: { args: unknown }) => args))).toEqual([{ ids: ["delivery-one"] }]);
  await expect(dialog).toContainText("Retry connection failed");
});

test("a callback queued before unlisten cannot replace the next batch's progress", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Publish 1 ready listing", exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  await page.evaluate(() => (window as any).__publishControl.queue({ phase: "failed", total: 0, message: "Stale previous batch" }));
  await page.evaluate(() => (window as any).__publishControl.finish());
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeVisible();
  await dialog.getByRole("button", { name: "View listings", exact: true }).click();
  await page.evaluate(() => {
    const change = (window as any).__fixtureControl.state.changes[0];
    change.canPublish = true;
    change.issues = [];
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await page.getByRole("button", { name: "Publish 1 listing", exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(2);
  await expect(dialog.getByRole("heading", { name: "Publishing your listings", exact: true })).toBeVisible();
  const batchIds: string[] = await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "publish_changes").map(({ args }: { args: { batchId: string } }) => args.batchId));
  expect(new Set(batchIds).size).toBe(2);
  await page.evaluate(() => (window as any).__publishControl.flushQueued());
  // Capture before resolving, but always let the native command settle and clean up.
  const title = await dialog.getByRole("heading").textContent();
  await page.evaluate(() => (window as any).__publishControl.finish());
  await expect(dialog.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeVisible();
  await expect.poll(() => page.evaluate(() => (window as any).__publishControl.listeners())).toBe(0);
  expect(title).toBe("Publishing your listings");
});

test("rejected, held and unattempted results are not retried as new publications", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    state.nip05.setup = "not-started";
    state.changes[1]!.canPublish = true;
    for (const id of ["three", "four"]) {
      const change = structuredClone(state.changes[0]!);
      Object.assign(change, { id, listingId: id, revision: `revision-${id}` });
      change.draft.id = id;
      state.changes.push(change);
      state.listings.push(change.draft);
    }
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await page.getByRole("button", { name: "Publish all 4 listings", exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  await page.evaluate(() => (window as any).__publishControl.finish(["accepted", "rejected", "held", "not-attempted"]));
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading", { name: "1 published, 3 need attention", exact: true })).toBeVisible();
  await expect(dialog.locator(".publish-outcome-status")).toHaveText(["Published", "Rejected", "Held for review", "Not attempted"]);
  await expect(dialog.getByRole("button", { name: /Retry eligible/ })).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: "Connect your domain (optional)", exact: true })).toHaveCount(0);
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__published)).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "retry_deliveries"))).toEqual([]);
});

for (const safeguard of ["locked", "terms", "no-ready"] as const) {
  test(`bulk publish remains disabled for ${safeguard}`, async ({ page }) => {
    await page.goto("/");
    await page.evaluate((safeguard) => {
      const state = (window as any).__fixtureControl.state as AppState;
      if (safeguard === "locked") state.identity.locked = true;
      if (safeguard === "terms") state.termsAccepted = false;
      if (safeguard === "no-ready") state.changes.forEach((change) => { change.canPublish = false; });
    }, safeguard);
    await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
    await expect(page.locator(".publication-overview-actions").getByRole("button", { name: /^Publish / })).toBeDisabled();
    expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
  });
}

test("in-app local AI requires opt-in, shows download progress, cancels and completes locally without publishing or cloud requests", async ({ page, baseURL }) => {
  const external: string[] = [];
  page.on("request", (request) => {
    if (/^https?:/.test(request.url()) && new URL(request.url()).origin !== new URL(baseURL!).origin) external.push(request.url());
  });
  await page.goto("/");
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  const dialog = page.getByRole("dialog");
  const ai = dialog.getByRole("region", { name: "Local AI interpretation", exact: true });
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Model not downloaded. Local AI is not ready.");
  await expect(ai).toContainText("listing text is not sent to an AI service");
  await expect(ai.getByRole("checkbox")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["set_local_ai_enabled", "download_local_ai"].includes(command)))).toEqual([]);
  await ai.getByRole("button", { name: "Enable and download model (2.5 GB)", exact: true }).click();
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Downloading model...");
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["set_local_ai_enabled", "download_local_ai"].includes(command)))).toEqual([
    { command: "set_local_ai_enabled", args: { enabled: true } }, { command: "download_local_ai", args: {} },
  ]);
  await page.evaluate(() => (window as any).__localAiControl.emit({ downloadedBytes: 625_000_000 }));
  await expect(ai.getByRole("progressbar")).toHaveAttribute("value", "625000000");
  await expect(ai.getByRole("progressbar")).toHaveAttribute("max", "2500000000");
  await expect(ai.getByRole("progressbar")).toHaveJSProperty("position", 0.25);
  await expect(ai.locator(".local-ai-bytes")).toHaveText("625,000,000 bytes / 2,500,000,000 bytes");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await ai.scrollIntoViewIfNeeded();
    await expectNoHorizontalOverflow(dialog);
    await expectNoHorizontalOverflow(ai);
    for (const action of await ai.getByRole("button").all()) await expectNoHorizontalOverflow(action);
  }
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__localAiControl.listeners())).toBe(0);
  expect(await page.evaluate(() => (window as any).__localAiControl.status.downloading)).toBe(true);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "cancel_local_ai_download"))).toEqual([]);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(ai.getByRole("progressbar")).toHaveJSProperty("position", 0.25);
  await ai.getByRole("button", { name: "Cancel download", exact: true }).click();
  await expect(ai.getByRole("progressbar")).toHaveCount(0);
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Model not downloaded. Local AI is not ready.");
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "cancel_local_ai_download"))).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__localAiControl.status.enabled)).toBe(true);
  await ai.getByRole("button", { name: "Retry model download (2.5 GB)", exact: true }).click();
  await expect(ai.getByRole("progressbar")).toBeVisible();
  await page.evaluate(() => (window as any).__localAiControl.finish());
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Ready. Local interpretation is enabled.");
  await expect(ai.getByRole("progressbar")).toHaveCount(0);
  const enabled = ai.getByRole("checkbox", { name: "Use local AI interpretation", exact: true });
  await expect(enabled).toBeChecked();
  await enabled.uncheck();
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Model ready. Local interpretation is off.");
  await enabled.check();
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Ready. Local interpretation is enabled.");
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_settings", "save_profile", "publish_changes", "publish_nip05", "scan_website"].includes(command)))).toEqual([]);
  expect(external).toEqual([]);
});

test("an already downloaded model stays off until explicitly enabled and can be removed separately", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => (window as any).__localAiControl.emit({ modelReady: true, enabled: false }));
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  const ai = page.getByRole("region", { name: "Local AI interpretation", exact: true });
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Model ready. Local interpretation is off.");
  const enabled = ai.getByRole("checkbox", { name: "Use local AI interpretation", exact: true });
  await expect(enabled).not.toBeChecked();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["set_local_ai_enabled", "download_local_ai"].includes(command)))).toEqual([]);
  await enabled.check();
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Ready. Local interpretation is enabled.");
  await ai.getByRole("button", { name: "Remove downloaded model", exact: true }).click();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "remove_local_ai"))).toEqual([]);
  await ai.getByRole("button", { name: "Keep model", exact: true }).click();
  await expect(enabled).toBeChecked();
  await ai.getByRole("button", { name: "Remove downloaded model", exact: true }).click();
  await ai.getByRole("button", { name: "Yes, remove model", exact: true }).click();
  await expect(ai.locator(".local-ai-readiness")).toHaveText("Model not downloaded. Local AI is not ready.");
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "remove_local_ai"))).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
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
  await expectContext(page, page.getByRole("heading", { name: "Your listings.", exact: true }));
  const garden = page.locator('[data-listing-id="one"]');
  const cover = garden.locator(".cover-photo img");
  await cover.scrollIntoViewIfNeeded();
  await expect(cover).toHaveAttribute("src", /^data:image\/jpeg;base64,/);
  await expect(cover).toHaveJSProperty("naturalWidth", 2);
  await expect(garden.locator(".cover-photo img")).toHaveCount(1);
  await expect(garden.locator(".cover-link")).toHaveCount(0);
  await expect(garden).not.toContainText("https://images.agency.be/house.jpg");
  await expect(garden).not.toContainText("second-photo.jpg");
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
  await expectContext(page, dialog.getByRole("heading", { name: "Your changes. Your decision.", exact: true }));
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
  await expect(preview.locator(".cover-link")).toHaveCount(0);
  await expect(preview).not.toContainText("https://images.agency.be/house.jpg");
  await expect(preview).not.toContainText("second-photo.jpg");
  expect(await page.evaluate(() => (window as any).__openedUrls)).toEqual([]);
  const requests: string[][] = await page.evaluate(
    () => (window as any).__previewRequests,
  );
  expect(requests.flat().filter((id) => id === "one")).toEqual(["one"]);
  expect(requests.every((ids) => ids.length > 0 && ids.length <= 24)).toBe(true);
  await expect(dialog.locator(".diff-row")).toHaveCount(0);
  await dialog
    .getByRole("button", { name: "Approve & publish", exact: true })
    .click();
  await expect(dialog.getByRole("heading", { name: "Publishing your listings", exact: true })).toBeVisible();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  await page.evaluate(() => (window as any).__publishControl.finish());
  await expect(dialog.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeVisible();
  await dialog.getByRole("button", { name: "View listings", exact: true }).click();
  await expect(dialog).toHaveCount(0);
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

test("selected invalid details can be corrected in place without losing the selection", async ({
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
  await expectContext(page, dialog.getByRole("heading", { name: "Your changes. Your decision.", exact: true }));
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
  await expectContext(page, dialog.getByRole("heading", { name: "Review listing details", exact: true }));
  await expect(dialog.locator('input[name="title"]')).toHaveValue("Canal apartment");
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
  await expect(page.locator(".workflow-steps, .journey-progress")).toHaveCount(0);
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
  await page.evaluate(() => (window as any).__publishControl.finish());
  await expect(dialog.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeVisible();
  await dialog.getByRole("button", { name: "View listings", exact: true }).click();
  await expect(
    page.locator('[data-listing-id="one"]').getByRole("checkbox"),
  ).not.toBeChecked();
  await expect(page.locator('[data-listing-id="extra"]')).toContainText(
    "Existing listing",
  );
});

test("unknown property details can be saved and published without a completion checklist", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    const change = state.changes[1]!;
    change.draft.facts = {};
    change.draft.price = null;
    change.draft.location = "";
    change.canPublish = true;
    change.issues = [];
    state.listings[1] = structuredClone(change.draft);
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await expect(page.locator('[data-listing-id="two"]')).toContainText("Unknown");
  await page.getByRole("checkbox", { name: "Include Canal apartment in upload" }).check();
  await page.getByRole("button", { name: "Review selected (1)", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("button", { name: "Approve & publish", exact: true })).toBeEnabled();
  await dialog.getByRole("button", { name: "Review details", exact: true }).click();
  await expect(dialog.locator(".editor-issues, .field-issue")).toHaveCount(0);
  await expect(dialog.getByText("Missing for publication", { exact: false })).toHaveCount(0);
  await expect(dialog.getByText("Publication checks", { exact: true })).toHaveCount(0);
  await expect(dialog.locator('select[name="has_building"]')).toHaveValue("");
  await expect(dialog.locator('select[name="has_building"] option[value=""]')).toHaveText("Unknown");
  await expectNoHorizontalOverflow(dialog);
  await dialog.getByRole("button", { name: "Save & return", exact: true }).click();
  const saved = await page.evaluate(() => (window as any).__fixtureControl.state.changes[1].draft as Listing);
  expect(saved.facts).toEqual({});
  expect(saved.price).toBeNull();
  await dialog.getByRole("button", { name: "Approve & publish", exact: true }).click();
  expect(await page.evaluate(() => (window as any).__published)).toEqual([[{ id: "two", revision: "reviewed-two" }]]);
  await page.evaluate(() => (window as any).__publishControl.finish());
});

test("first-run import is centered and compact after explicit profile publication", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    state.onboarded = false;
    state.termsAccepted = false;
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await page.locator(".topbar .wordmark").click();
  await page.getByRole("button", { name: "Continue", exact: true }).click();
  const setup = page.locator(".profile-setup");
  for (const field of ["name", "business", "website"]) {
    await expect(setup.locator(`input[name="${field}"]`)).toHaveValue(/\S/);
    await setup.getByRole("button", { name: "Continue", exact: true }).click();
  }
  await setup.getByRole("button", { name: "Skip image", exact: true }).click();
  await page.locator(".identity-handoff").getByRole("button", { name: "Continue to public review", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Review your public profile", exact: true })).toBeVisible();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "save_profile"))).toEqual([]);
  await page.getByRole("button", { name: "Accept terms & publish profile", exact: true }).click();
  const screen = page.locator(".import-screen");
  const card = screen.locator(".connect-card");
  const source = card.locator("details.import-source");
  const website = source.locator('input[name="source-url"]');
  const consent = card.getByRole("checkbox");
  const start = card.getByRole("button", { name: "Start import", exact: true });
  await expectContext(page, card.getByRole("heading", { name: "Import your listings", exact: true }));
  await expect(source).not.toHaveAttribute("open");
  await expect(source.locator(".import-source-domain")).toHaveText("agency.be");
  await expect(website).toHaveValue("https://agency.be");
  await expect(website).toBeHidden();
  await expect(consent).toHaveCount(1);
  await expect(consent).not.toBeChecked();
  await expect(start).toBeDisabled();
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectNoHorizontalOverflow(screen);
    await expectNoHorizontalOverflow(card);
    await expectNoHorizontalOverflow(page.locator("html"));
    const container = (await screen.boundingBox())!;
    const bounds = (await card.boundingBox())!;
    expect(bounds.width).toBeLessThanOrEqual(560);
    expect(Math.abs(bounds.x + bounds.width / 2 - container.x - container.width / 2)).toBeLessThanOrEqual(1);
    expect(Math.abs(bounds.y + bounds.height / 2 - container.y - container.height / 2)).toBeLessThanOrEqual(1);
  }
  await consent.check();
  await expect(start).toBeEnabled();
  await source.locator(":scope > summary").click();
  await website.fill("https://agency.be/first-import");
  await expect(consent).not.toBeChecked();
  await expect(start).toBeDisabled();
  await consent.check();
  await start.click();
  await expect(page.locator(".scan-progress")).toBeVisible();
  const scans = await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "scan_website"));
  expect(scans).toHaveLength(1);
  expect(scans[0].args.url).toBe("https://agency.be/first-import");
  await page.evaluate(() => (window as any).__scanControl.finish());
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
});

test("sync import keeps its source collapsed and editable, resetting consent before scanning the approved URL", async ({ page }) => {
  await page.goto("/");
  const before = await page.evaluate(() => structuredClone((window as any).__fixtureControl.state.profile));
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  const dialog = page.getByRole("dialog");
  const form = dialog.locator("form.listing-import-form");
  const source = form.locator("details.import-source");
  const website = source.locator('input[name="source-url"]');
  const consent = form.getByRole("checkbox");
  const start = form.getByRole("button", { name: "Start import", exact: true });
  await expect(dialog.getByRole("heading", { name: "Import your listings", exact: true })).toBeVisible();
  await expect(source).not.toHaveAttribute("open");
  await expect(source.locator(".import-source-domain")).toHaveText("agency.be");
  await expect(website).toHaveValue("https://agency.be");
  await expect(website).toBeHidden();
  await expect(consent).toHaveCount(1);
  await expect(consent).toHaveAttribute("required", "");
  await expect(start).toBeDisabled();
  await form.evaluate((form) => form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
  expect(await page.evaluate(() => (window as any).__scanControl.listeners())).toBe(0);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "scan_website"))).toEqual([]);
  await consent.check();
  await expect(start).toBeEnabled();
  await source.locator(":scope > summary").click();
  await expect(website).toBeVisible();
  await expect(website).toHaveAttribute("required", "");
  await website.fill("https://other-agency.be/listings?category=homes");
  await expect(source.locator(".import-source-domain")).toHaveText("other-agency.be");
  await expect(source.locator("summary")).not.toContainText("category=homes");
  await expect(consent).not.toBeChecked();
  await expect(start).toBeDisabled();
  await consent.check();
  await website.fill("https://other-agency.be:443/approved?category=homes");
  await expect(consent).not.toBeChecked();
  await expect(start).toBeDisabled();
  await consent.check();
  await form.evaluate((form) => {
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  });
  await expect(page.locator(".scan-progress")).toBeVisible();
  const scans = await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "scan_website"));
  expect(scans).toHaveLength(1);
  expect(scans[0].args.url).toBe("https://other-agency.be:443/approved?category=homes");
  expect(scans[0].args.scanId).toMatch(/^[\da-f-]{36}$/);
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.profile)).toEqual(before);
  await page.evaluate(() => (window as any).__scanControl.finish());
  await expect(dialog).toHaveCount(0);
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  await expect(dialog.getByRole("checkbox")).not.toBeChecked();
  await expect(dialog.getByRole("button", { name: "Start import", exact: true })).toBeDisabled();
  await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_nip05", "publish_changes"].includes(command)))).toEqual([]);
});

for (const url of ["not a URL", "http://agency.be", "https://agency.local", "https://127.0.0.1", "https://agency.be:8443", "https://user@agency.be", "https://agency.be/#top"]) {
  test(`invalid import source opens automatically and cannot start even with consent: ${url}`, async ({ page }) => {
    await page.goto("/");
    await page.getByRole("button", { name: "Sync website", exact: true }).click();
    const dialog = page.getByRole("dialog");
    const source = dialog.locator("details.import-source");
    const website = source.locator('input[name="source-url"]');
    const consent = dialog.getByRole("checkbox");
    const start = dialog.getByRole("button", { name: "Start import", exact: true });
    await source.locator(":scope > summary").click();
    await website.fill(url);
    await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
    await page.getByRole("button", { name: "Sync website", exact: true }).click();
    await expect(source).toHaveAttribute("open");
    await expect(website).toBeVisible();
    await expect(website).toHaveAttribute("aria-invalid", "true");
    await expect(dialog.getByRole("alert")).toContainText("Enter a public HTTPS website");
    await consent.check();
    await expect(start).toBeDisabled();
    await source.locator(":scope > summary").click();
    await expect(source).not.toHaveAttribute("open");
    await dialog.locator("form").evaluate((form) => form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
    await expect(source).toHaveAttribute("open");
    await expect(website).toBeFocused();
    expect(await page.evaluate(() => (window as any).__scanControl.listeners())).toBe(0);
    expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "scan_website"))).toEqual([]);
    await website.fill("https://agency.be:443/listings?category=homes");
    await expect(dialog.getByRole("alert")).toHaveCount(0);
    await expect(website).not.toHaveAttribute("aria-invalid");
    await expect(consent).not.toBeChecked();
    await expect(start).toBeDisabled();
    await consent.check();
    await expect(start).toBeEnabled();
    await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
    expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["scan_website", "save_profile", "publish_nip05", "publish_changes"].includes(command)))).toEqual([]);
  });
}

test("import copy and compact controls fit every supported language without starting a scan", async ({ page }) => {
  await page.goto("/");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    for (const [language, heading, cta] of [
      ["en", "Import your listings", "Start import"],
      ["nl", "Importeer je advertenties", "Import starten"],
      ["fr", "Importez vos annonces", "D\u00e9marrer l\u2019import"],
      ["de", "Importiere deine Angebote", "Import starten"],
    ] as const) {
      await page.locator(".language-picker").selectOption(language);
      await page.locator(".portfolio-actions .button.primary").click();
      const dialog = page.getByRole("dialog");
      const form = dialog.locator("form.listing-import-form");
      const start = form.getByRole("button", { name: cta, exact: true });
      await expect(dialog.getByRole("heading", { name: heading, exact: true })).toBeVisible();
      await expect(form).toHaveAttribute("lang", language);
      await expect(start).toBeDisabled();
      await expect(form.getByRole("checkbox")).toHaveCount(1);
      await expect(form.locator("details.import-source")).not.toHaveAttribute("open");
      expect((await dialog.boundingBox())!.width).toBeLessThanOrEqual(600);
      await expectNoHorizontalOverflow(dialog);
      await expectNoHorizontalOverflow(form);
      await form.getByRole("checkbox").check();
      await expect(start).toBeEnabled();
      await expectNoHorizontalOverflow(start);
      await page.keyboard.press("Escape");
      await expect(dialog).toHaveCount(0);
    }
  }
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["scan_website", "save_profile", "publish_nip05", "publish_changes"].includes(command)))).toEqual([]);
});

test("demo scan keeps review and successful completion without inventing relay deliveries", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await dialog.locator(".import-source > summary").click();
  await dialog.locator('input[name="source-url"]').fill("https://demo.screenestate.com");
  await dialog.getByRole("checkbox").check();
  await dialog.getByRole("button", { name: "Start import", exact: true }).click();
  await expect(page.locator(".scan-progress")).toBeVisible();
  await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    const change = state.changes[0]!;
    change.demo = true;
    change.draft.sourceUrl = "https://demo.screenestate.com/nl/property/one";
    state.changes = [change];
    state.listings = [structuredClone(change.draft)];
    state.nip05.setup = "not-started";
    (window as any).__scanControl.finish();
  });
  await expect(dialog).toHaveCount(0);
  await expect(page.locator(".publication-demo-note")).toContainText("Nothing is signed or sent");
  await page.getByRole("checkbox", { name: "Include Garden house in upload", exact: true }).check();
  await page.getByRole("button", { name: "Review selected (1)", exact: true }).click();
  await expect(dialog.locator(".batch-demo-note")).toBeVisible();
  await dialog.getByRole("button", { name: "Review details", exact: true }).click();
  await dialog.locator('input[name="title"]').fill("Reviewed demo house");
  await dialog.getByRole("button", { name: "Save & return", exact: true }).click();
  await dialog.getByRole("button", { name: "Approve & publish", exact: true }).click();
  await expect(dialog.locator(".publish-activity.is-running")).toBeVisible();
  await expect(dialog.locator(".publish-description")).toContainText("Demo listings are simulated");
  await page.evaluate(() => (window as any).__publishControl.finish());
  await expect(dialog.getByRole("heading", { name: "Demo complete", exact: true })).toBeVisible();
  await expect(dialog.locator(".publish-demo-count")).toHaveText("1 listing simulated.");
  await expect(dialog.locator(".publish-success-count:not(.publish-demo-count)")).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: "Connect your domain (optional)", exact: true })).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: /Retry eligible/ })).toHaveCount(0);
  await expectNoHorizontalOverflow(dialog);
  await dialog.locator(".publish-results > summary").click();
  await expect(dialog.locator(".status-demo")).toHaveText("Demo");
  const state = await page.evaluate(() => (window as any).__fixtureControl.state as AppState);
  expect(state.deliveries).toEqual([]);
  expect(state.changes).toEqual([]);
  expect(state.listings[0]!.eventId).toBeNull();
  expect(state.listings[0]!.title).toBe("Reviewed demo house");
  await dialog.getByRole("button", { name: "View listings", exact: true }).click();
  await expect(page.locator('[data-listing-id="one"]')).toContainText("Reviewed demo house");
});

test("mixed real and demo publication reports separate successful outcomes", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => {
    const state = (window as any).__fixtureControl.state as AppState;
    const demo = state.changes[1]!;
    demo.demo = true;
    demo.draft.sourceUrl = "https://demo.screenestate.com/property/two";
    demo.draft.price = null;
    demo.canPublish = true;
    demo.issues = [];
    state.listings[1] = structuredClone(demo.draft);
  });
  await page.getByRole("button", { name: "Refresh from Nostr", exact: true }).click();
  await page.getByRole("button", { name: "Publish all 2 listings", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.locator(".publish-activity.is-running")).toBeVisible();
  await page.evaluate(() => (window as any).__publishControl.finish());
  await expect(dialog.getByRole("heading", { name: "Publication complete", exact: true })).toBeVisible();
  await expect(dialog.locator(".publish-success-count:not(.publish-demo-count)")).toHaveText("1 listing accepted by your relay.");
  await expect(dialog.locator(".publish-demo-count")).toHaveText("1 listing simulated.");
  await expect(dialog.locator(".publish-demo-note")).toContainText("Nothing is signed or sent");
  await expectNoHorizontalOverflow(dialog);
  const state = await page.evaluate(() => (window as any).__fixtureControl.state as AppState);
  expect(state.deliveries).toHaveLength(1);
  expect(state.deliveries[0]!.id).toBe("delivery-one");
  expect(state.listings.find((listing) => listing.id === "two")!.eventId).toBeNull();
  expect(state.changes).toEqual([]);
});

test("postscan overview Publish button is not obscured by the selection bar", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  await page.getByRole("dialog").getByRole("checkbox").check();
  await page.getByRole("button", { name: "Start import", exact: true }).click();
  await expect(page.locator(".scan-progress")).toBeVisible();
  await page.evaluate(() => (window as any).__scanControl.finish());
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator(".approval-bar")).toBeVisible();
  const publish = page.locator(".publication-overview").getByRole("button", { name: "Publish 1 ready listing", exact: true });
  await expect(publish).toBeEnabled();
  await publish.scrollIntoViewIfNeeded();
  await expect.poll(() => publish.evaluate((element) => {
    const bounds = element.getBoundingClientRect();
    return element.contains(document.elementFromPoint(bounds.left + bounds.width / 2, bounds.top + bounds.height / 2));
  })).toBe(true);
  await publish.click();
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  await page.evaluate(() => (window as any).__publishControl.finish());
  await expect(page.locator(".publish-success-count")).toHaveText("1 listing accepted by your relay.");
});

test("scan animation shows real event stages, counters and current URLs, then cleans up", async ({
  page,
}, testInfo) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  const form = page.getByRole("dialog");
  await expect(form.getByRole("heading", { name: "Import your listings", exact: true })).toBeVisible();
  await expect(page.locator(".workflow-steps, .journey-progress")).toHaveCount(0);
  await expectNoHorizontalOverflow(form);
  await form.getByRole("checkbox").check();
  await form
    .getByRole("button", { name: "Start import", exact: true })
    .click();
  const progress = page.locator(".scan-progress");
  await expect(progress).toBeVisible();
  await expect(progress.locator(".scan-progress-heading h2")).toHaveText("Import your listings");
  await expect(form).toHaveClass(/scan-modal/);
  if (page.viewportSize()!.width > 720) expect((await form.boundingBox())!.width).toBeGreaterThan(600);
  await expect(page.locator(".workflow-steps, .journey-progress")).toHaveCount(0);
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
  await expect(progress.locator(".scan-progress-heading h2")).toHaveText("Import your listings");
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
  await page.evaluate(() => (window as any).__scanControl.emit({
    phase: "interpreting", interpreted: 1, interpretationTotal: 4,
    message: "Interpreting property details locally",
  }));
  await expect(progress.locator(".scan-stages li")).toHaveCount(5);
  await expect(progress.locator('.scan-stages [aria-current="step"]')).toContainText("Interpreting property details locally");
  await expect(progress.getByRole("progressbar")).toHaveAttribute("value", "1");
  await expect(progress.getByRole("progressbar")).toHaveAttribute("max", "4");
  await expect(progress.locator(".scan-extra-counts")).toContainText("Local interpretation attempts: 1 / 4");
  await progress.getByRole("button", { name: "Continue without local AI", exact: true }).click();
  await expect(progress.getByRole("button", { name: "Stopping local interpretation...", exact: true })).toBeDisabled();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "cancel_local_ai_download"))).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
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
  await expect(progress.locator(".scan-progress-heading h2")).toHaveText("Import your listings");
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
    .getByRole("button", { name: "Start import", exact: true })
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

test("first scan goes directly to review; domain setup is offered only after publishing and remains optional", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("checkbox", { name: "Include Garden house in upload" }).check();
  await page.evaluate(() => { (window as any).__fixtureControl.state.nip05.setup = "not-started"; });
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  await page.getByRole("dialog").getByRole("checkbox").check();
  await page.getByRole("button", { name: "Start import", exact: true }).click();
  await expect(page.locator(".scan-progress")).toBeVisible();
  await page.evaluate(() => (window as any).__scanControl.finish());
  const setup = page.locator(".verification-card");
  await expectContext(page, page.getByRole("heading", { name: "Your listings.", exact: true }));
  await expect(setup).toHaveCount(0);
  await expect(page.locator(".publication-overview")).toBeVisible();
  await expect(page.locator('[data-listing-id="one"]').getByRole("checkbox")).toBeChecked();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["prepare_nip05", "check_nip05", "skip_nip05", "publish_nip05", "publish_changes"].includes(command)))).toEqual([]);
  await page.getByRole("button", { name: "Publish 1 ready listing", exact: true }).click();
  const result = page.getByRole("dialog");
  await expect.poll(() => page.evaluate(() => (window as any).__published.length)).toBe(1);
  await page.evaluate(() => (window as any).__publishControl.finish());
  await expect(result.getByRole("heading", { name: "Your portfolio is published", exact: true })).toBeVisible();
  await result.getByRole("button", { name: "Connect your domain (optional)", exact: true }).click();
  await expect(setup).toBeVisible();
  await expectContext(page, setup.locator(".nip05-title"));
  await expect(setup.locator(".nip05-title")).toHaveText("Link your domain to your public key");
  await expect(result).toHaveCount(0);
  await expectHeadingAbove(setup.locator(".nip05-title"), setup.locator(".nip05-field").first());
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
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_nip05", "check_nip05", "skip_nip05"].includes(command)))).toEqual([]);
  await setup.getByRole("button", { name: "Check live mapping", exact: true }).click();
  await expect(setup.locator(".nip05-status")).toContainText("Domain matches / not published");
  await expect(setup.getByRole("button", { name: "Publish identifier", exact: true })).toBeEnabled();
  expect(await page.evaluate(() => (window as any).__published)).toHaveLength(1);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "publish_nip05"].includes(command)))).toEqual([]);
  await setup.getByRole("button", { name: "Continue to review", exact: true }).click();
  await expect(setup).toHaveCount(0);
  await expectContext(page, page.getByRole("heading", { name: "Your listings.", exact: true }));
  await expect(page.locator(".verification-badge")).toHaveText("NIP-05: Skipped / not verified");
  await expect(page.locator('[data-listing-id="one"]')).toHaveCount(1);
  await expect(page.locator('[data-listing-id="one"] .synced')).toBeVisible();
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.changes.map(({ id }: { id: string }) => id))).toEqual(["two"]);
  expect(await page.evaluate(() => (window as any).__fixtureControl.state.listings[0].images)).toHaveLength(2);
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => command === "skip_nip05"))).toHaveLength(1);
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  await page.getByRole("dialog").getByRole("checkbox").check();
  await page.getByRole("button", { name: "Start import", exact: true }).click();
  await expect(page.locator(".scan-progress")).toBeVisible();
  await page.evaluate(() => (window as any).__scanControl.finish());
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(setup).toHaveCount(0);
  await expectContext(page, page.getByRole("heading", { name: "Your listings.", exact: true }));
  expect(await page.evaluate(() => (window as any).__published)).toHaveLength(1);
});

test("the persistent header and page context fit portfolio and optional setup at 320, 390 and desktop widths", async ({ page }) => {
  await page.goto("/");
  const heading = page.locator(".portfolio-heading h1");
  const setup = page.locator(".verification-card");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await expectContext(page, heading);
    await expect(heading).toHaveText("Your listings.");
    await expect(heading).not.toHaveAttribute("tabindex");
    await expect(heading).not.toBeFocused();
    await expectHeadingAbove(heading, page.locator(".inventory-toolbar"));
    await expectNoHorizontalOverflow(page.locator(".portfolio"));
    await expect(page.locator(".verification-badge")).toHaveText("NIP-05: Skipped / not verified");
    await page.locator(".verification-badge").click();
    await expectContext(page, setup.locator(".nip05-title"));
    await expect(setup.locator(".nip05-title")).toHaveText("Link your domain to your public key");
    await expect(setup.locator(".nip05-title")).toHaveCSS("font-family", /Cormorant Garamond/);
    await expect(setup.locator(".nip05-title")).not.toHaveAttribute("tabindex");
    await expect(setup.locator(".nip05-title")).not.toBeFocused();
    await expectHeadingAbove(setup.locator(".nip05-title"), setup.locator(".nip05-field").first());
    await expectNoHorizontalOverflow(setup);
    await expect(page.locator(".topbar .wordmark")).toBeVisible();
    await expect(page.locator(".topbar .language-picker")).toBeVisible();
    await expect(page.locator(".nip05-field input")).toHaveCSS("color", "rgb(0, 0, 0)");
    await expect(page.locator(".nip05-primary")).toHaveCSS("color", "rgb(0, 0, 0)");
    await expectNoHorizontalOverflow(page.locator("html"));
    await page.getByRole("button", { name: "Skip for now", exact: true }).click();
    await expect(page.locator(".verification-card")).toHaveCount(0);
    await expectContext(page, heading);
    await expect(heading).not.toBeFocused();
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

test("editorial headings and translated inventory context fit narrow and wide sizes using local fonts", async ({ page, baseURL }) => {
  const externalTypography: string[] = [];
  page.on("request", (request) => {
    if (/^https?:/.test(request.url()) && ["font", "stylesheet"].includes(request.resourceType()) && new URL(request.url()).origin !== new URL(baseURL!).origin)
      externalTypography.push(request.url());
  });
  await page.goto("/");
  const heading = page.locator(".portfolio-heading h1");
  await expectContext(page, heading);
  expect(await page.evaluate(async () => {
    const fonts = await document.fonts.load('400 32px "Cormorant Garamond"');
    return fonts.length > 0 && fonts.every((font) => font.status === "loaded");
  })).toBe(true);
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    for (const [language, title, labels] of [
      ["en", "Your listings.", ["All listings", "To review"]],
      ["nl", "Jouw advertenties.", ["Alle advertenties", "Te controleren"]],
      ["fr", "Vos annonces.", ["Toutes les annonces", "\u00c0 v\u00e9rifier"]],
      ["de", "Deine Angebote.", ["Alle Angebote", "Zu pr\u00fcfen"]],
    ] as const) {
      await page.locator(".language-picker").selectOption(language);
      await expect(page.locator("html")).toHaveAttribute("lang", language);
      await expectContext(page, heading);
      await expect(heading).toHaveText(title);
      await expect(heading).toHaveCSS("font-family", /Cormorant Garamond/);
      await expect(heading).not.toHaveAttribute("tabindex");
      await expect(heading).not.toBeFocused();
      await expect(page.locator(".portfolio-heading .eyebrow")).toHaveText("Agency");
      await expect(page.locator(".portfolio-heading > div > p")).not.toBeEmpty();
      await expectHeadingAbove(heading, page.locator(".inventory-toolbar"));
      const filters = page.locator(".tabs button");
      await expect(filters).toContainText([...labels]);
      await expect(filters.locator("span")).toHaveText(["3", "2"]);
      await expect(filters.nth(0)).toHaveAttribute("aria-pressed", "true");
      await expect(filters.nth(1)).toHaveAttribute("aria-pressed", "false");
      for (const control of await page.locator(".portfolio-heading button, .tabs button, .search input, .language-picker").all()) {
        await expect(control).toHaveCSS("font-family", /sans-serif/);
        await expectNoHorizontalOverflow(control);
      }
      await expectNoHorizontalOverflow(page.locator(".portfolio-heading"));
      await expectNoHorizontalOverflow(page.locator(".inventory-toolbar"));
      await expectNoHorizontalOverflow(page.locator("html"));
    }
  }
  expect(externalTypography).toEqual([]);
});

test("inventory filters expose their active state and retain pointer and keyboard focus without focusing the title", async ({ page }) => {
  await page.goto("/");
  const heading = page.locator(".portfolio-heading h1");
  const all = page.locator(".tabs").getByRole("button", { name: /^All listings/ });
  const review = page.locator(".tabs").getByRole("button", { name: /^To review/ });
  await expectContext(page, heading);
  await expect(heading).not.toHaveAttribute("tabindex");
  await expect(heading).not.toBeFocused();
  await expect(all).toHaveAttribute("aria-pressed", "true");
  await expect(review).toHaveAttribute("aria-pressed", "false");
  await review.click();
  await expect(review).toBeFocused();
  await expect(review).toHaveAttribute("aria-pressed", "true");
  await expect(review).toHaveClass(/active/);
  await expect(all).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator(".listing-card")).toHaveCount(2);
  await expect(heading).not.toBeFocused();
  await all.click();
  await expect(all).toBeFocused();
  await expect(all).toHaveAttribute("aria-pressed", "true");
  await expect(review).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator(".listing-card")).toHaveCount(3);
  await page.keyboard.press("Tab");
  await expect(review).toBeFocused();
  await expect(review).toHaveCSS("outline-style", "solid");
  await page.keyboard.press("Enter");
  await expect(review).toBeFocused();
  await expect(review).toHaveAttribute("aria-pressed", "true");
  await expect(all).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator(".listing-card")).toHaveCount(2);
  await page.keyboard.press("Shift+Tab");
  await expect(all).toBeFocused();
  await page.keyboard.press("Space");
  await expect(all).toBeFocused();
  await expect(all).toHaveAttribute("aria-pressed", "true");
  await expect(review).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator(".listing-card")).toHaveCount(3);
  await expect(heading).not.toHaveAttribute("tabindex");
  await expect(heading).not.toBeFocused();
  expect(await page.evaluate(() => (window as any).__published)).toEqual([]);
});

test("scan dialogs still contain keyboard focus and restore it to the opener", async ({ page }) => {
  await page.goto("/");
  const opener = page.getByRole("button", { name: "Sync website", exact: true });
  await opener.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog");
  await expectContext(page, dialog.getByRole("heading", { name: "Import your listings", exact: true }));
  await expect(dialog).toHaveAttribute("aria-modal", "true");
  await expect(dialog).toHaveAttribute("aria-labelledby", "dialog-title");
  await expect(page.locator("main")).toHaveAttribute("inert");
  const close = dialog.getByRole("button", { name: "Close", exact: true });
  const cancel = dialog.getByRole("button", { name: "Cancel", exact: true });
  await expect(cancel).toHaveClass(/skip-button/);
  expect(await close.evaluate((button) => button.closest("form"))).toBeNull();
  expect(await cancel.evaluate((button) => button.closest("form"))).toBeNull();
  await expect(close).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(cancel).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(close).toBeFocused();
  await page.keyboard.press("Tab");
  const source = dialog.locator("details.import-source");
  const summary = source.locator(":scope > summary");
  const website = source.locator('input[name="source-url"]');
  const consent = dialog.getByRole("checkbox");
  const start = dialog.getByRole("button", { name: "Start import", exact: true });
  await expect(summary).toBeFocused();
  await expect(source).not.toHaveAttribute("open");
  await expect(website).toBeHidden();
  await page.keyboard.press("Tab");
  await expect(consent).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(summary).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(source).toHaveAttribute("open");
  await expect(summary).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(website).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Space");
  await expect(source).not.toHaveAttribute("open");
  await page.keyboard.press("Tab");
  await expect(consent).toBeFocused();
  await expect(start).toBeDisabled();
  await page.keyboard.press("Space");
  await expect(consent).toBeChecked();
  await expect(start).toBeEnabled();
  await page.keyboard.press("Tab");
  await expect(start).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(page.locator("main")).not.toHaveAttribute("inert");
  await expect(opener).toBeFocused();
  await expect(page.locator(".portfolio-heading h1")).not.toHaveAttribute("tabindex");
  await expect(page.locator(".portfolio-heading h1")).not.toBeFocused();
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["scan_website", "publish_changes"].includes(command)))).toEqual([]);
});

test("editorial profile and scan headings introduce their forms at 320, 390 and desktop widths", async ({ page }, testInfo) => {
  await page.goto("/");
  for (const width of [320, 390, 1440]) {
    await page.setViewportSize({ width, height: 1000 });
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("button", { name: "Brokerage profile", exact: true }).click();
    const dialog = page.getByRole("dialog");
    const profileHeading = dialog.getByRole("heading", { name: "Public profile", exact: true });
    await expectContext(page, profileHeading);
    await expect(profileHeading).toHaveCSS("font-family", /Cormorant Garamond/);
    await expectHeadingAbove(profileHeading, dialog.locator("form"));
    await expect(dialog.locator('input[name="name"]')).toHaveValue("Broker");
    await expect(dialog.locator('input[name="name"]')).toHaveCSS("font-family", /sans-serif/);
    await expect(dialog.getByRole("button", { name: "Publish updated profile", exact: true })).toHaveCSS("font-family", /sans-serif/);
    await expectNoHorizontalOverflow(dialog);
    await expectNoHorizontalOverflow(dialog.locator("form"));
    if (width === 1440) expect((await dialog.boundingBox())!.width).toBeGreaterThan(600);
    if (width === 320) await page.screenshot({ path: testInfo.outputPath("minimal-profile.png") });
    await dialog.getByRole("button", { name: "Close", exact: true }).click();
    await page.getByRole("button", { name: "Sync website", exact: true }).click();
    const scan = page.getByRole("dialog");
    const scanHeading = scan.getByRole("heading", { name: "Import your listings", exact: true });
    await expectContext(page, scanHeading);
    await expect(scanHeading).toHaveCSS("font-family", /Cormorant Garamond/);
    await expectHeadingAbove(scanHeading, scan.locator("form"));
    await expect(scan).toHaveClass(/import-modal/);
    expect((await scan.boundingBox())!.width).toBeLessThanOrEqual(600);
    await expect(scan.locator("details.import-source")).not.toHaveAttribute("open");
    await scan.locator(".import-source > summary").click();
    await expect(scan.locator('input[name="source-url"]')).toHaveCSS("font-family", /sans-serif/);
    await expect(scan.getByRole("button", { name: "Start import", exact: true })).toHaveCSS("font-family", /sans-serif/);
    await expectNoHorizontalOverflow(scan);
    await expectNoHorizontalOverflow(scan.locator("form"));
    await scan.getByRole("button", { name: "Cancel", exact: true }).click();
    await expectNoHorizontalOverflow(page.locator("html"));
  }
  expect(await page.evaluate(() => (window as any).__ipcCalls.filter(({ command }: { command: string }) => ["save_profile", "scan_website", "publish_changes"].includes(command)))).toEqual([]);
});

test("page context and black text remain readable without mobile or modal overflow", async ({
  page,
}) => {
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
    ".selection-summary span",
  ]) {
    await expect(page.locator(selector).first()).toHaveCSS(
      "color",
      "rgb(0, 0, 0)",
    );
  }
  await expectContext(page, page.getByRole("heading", { name: "Your listings.", exact: true }));
  await expectNoHorizontalOverflow(page.locator("html"));
  await page.getByRole("button", { name: "Sync website", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expectContext(page, dialog.getByRole("heading", { name: "Import your listings", exact: true }));
  await dialog.locator(".import-source > summary").click();
  const website = dialog.locator('input[name="source-url"]');
  await website.fill("");
  await expect(website).toHaveCSS("color", "rgb(0, 0, 0)");
  await expect(website).toHaveAttribute("aria-invalid", "true");
  const start = dialog.getByRole("button", { name: "Start import", exact: true });
  await expect(start).toBeDisabled();
  await expect(start).toHaveCSS("color", "rgb(0, 0, 0)");
  await expect(start).toHaveCSS("opacity", "0.55");
  await expectNoHorizontalOverflow(dialog);
  expect(
    await dialog.evaluate((element) => {
      const bounds = element.getBoundingClientRect();
      return bounds.top >= 0 && bounds.bottom <= innerHeight;
    }),
  ).toBe(true);
});
