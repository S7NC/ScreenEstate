import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import App from "./App.vue";
import * as api from "./api";
import {
  defaultSettings,
  type AppState,
  type Listing,
  type ScanProgress,
} from "./types";

vi.mock("./api", () => ({
  __v_isRef: false,
  available: () => true,
  checkForUpdates: vi.fn(),
  state: vi.fn(),
  createIdentity: vi.fn(),
  login: vi.fn(),
  unlock: vi.fn(),
  exportKey: vi.fn(),
  saveProfile: vi.fn(),
  saveSettings: vi.fn(),
  scan: vi.fn(),
  onScanProgress: vi.fn(),
  load: vi.fn(),
  loadPreviews: vi.fn(),
  selectProfilePicture: vi.fn(),
  prepareNip05: vi.fn(),
  exportNip05: vi.fn(),
  checkNip05: vi.fn(),
  skipNip05: vi.fn(),
  publishNip05: vi.fn(),
  edit: vi.fn(),
  discard: vi.fn(),
  publish: vi.fn(),
  retry: vi.fn(),
  cancelProfileUpload: vi.fn(),
  logout: vi.fn(),
  openExternal: vi.fn(),
}));
const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value));
function listing(id: string, title: string): Listing {
  return {
    id,
    eventId: null,
    reference: id,
    title,
    description: `${title} from the agency website.`,
    location: "Gent, BE",
    price: { amount: "395000", currency: "EUR", frequency: null },
    images: [],
    facts: {
      category: "residential",
      transaction: "sale",
      country: "BE",
      jurisdiction: "BE-VLG",
      has_building: "true",
      subtype: "house",
      reference: id,
      price_basis: "total",
    },
    language: "nl",
    sourceUrl: `https://agency.be/property/${id}`,
    updatedAt: null,
    warnings: [],
  };
}
function fixture(): AppState {
  const rows = [
    listing("one", "Garden house"),
    listing("two", "Canal apartment"),
    { ...listing("extra", "Existing listing"), eventId: "original-event" },
  ];
  return {
    languageChosen: true,
    nip05: { setup: "skipped", identifier: null, checkedAt: null, status: "unchecked", message: null },
    identity: {
      publicKey: "a".repeat(64),
      npub: "npub-only",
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
    listings: rows,
    scan: null,
    changes: rows.slice(0, 2).map((draft) => ({
      id: draft.id,
      listingId: draft.id,
      title: draft.title,
      kind: "new",
      fields: [
        { field: "title", before: "", after: JSON.stringify(draft.title) },
      ],
      draft,
      revision: `revision-${draft.id}`,
      canPublish: true,
      issues: [],
    })),
    deliveries: [],
    previews: {},
  };
}
let data: AppState;
let wrapper: VueWrapper;
const button = (
  text: string,
  scope: VueWrapper | ReturnType<VueWrapper["find"]> = wrapper,
) => scope.findAll("button").find((b) => b.text() === text)!;
const card = (id: string) => wrapper.find(`[data-listing-id="${id}"]`);
async function open() {
  wrapper = mount(App);
  await flushPromises();
}
async function check(id: string, value = true) {
  await card(id).find('input[type="checkbox"]').setValue(value);
}
async function review() {
  await button(
    `Review selected (${wrapper.findAll(".listing-card.selected").length})`,
  ).trigger("click");
}
async function beginScan() {
  await button("Sync website").trigger("click");
  const dialog = wrapper.find('[role="dialog"]');
  expect(dialog.find("h2").text()).toBe("Import Listing Scan");
  await dialog.find('input[type="checkbox"]').setValue(true);
  await dialog.find("form").trigger("submit");
  await flushPromises();
}
function freshAccount() {
  data.identity = { publicKey: null, npub: null, locked: false, keyExported: false };
  data.profile = null;
  data.onboarded = false;
  data.termsAccepted = false;
  data.listings = [];
  data.changes = [];
  data.nip05.setup = "not-started";
}

beforeEach(() => {
  vi.resetAllMocks();
  data = fixture();
  vi.mocked(api.state).mockImplementation(async () => clone(data));
  vi.mocked(api.load).mockImplementation(async () => clone(data));
  vi.mocked(api.loadPreviews).mockImplementation(async () => clone(data));
  vi.mocked(api.onScanProgress).mockResolvedValue(() => {});
  vi.mocked(api.saveSettings).mockImplementation(async (settings) => {
    data.settings = clone(settings);
    data.languageChosen = true;
    return clone(data);
  });
  vi.mocked(api.prepareNip05).mockImplementation(async (identifier) => ({
    identifier,
    url: `https://${identifier.split("@")[1]}/.well-known/nostr.json`,
    json: JSON.stringify({ names: { [identifier.split("@")[0]!]: data.identity.publicKey } }, null, 2),
  }));
  vi.mocked(api.skipNip05).mockImplementation(async () => {
    data.nip05 = { setup: "skipped", identifier: null, checkedAt: null, status: "unchecked", message: null };
    return clone(data);
  });
});

describe("welcome and account setup", () => {
  it.each([ ["nl-BE", "nl"], ["fr-BE", "fr"], ["de-DE", "de"], ["en-GB", "en"] ])(
    "suggests %s on first use without saving until Continue", async (locale, expected) => {
      freshAccount();
      data.languageChosen = false;
      data.settings.language = "nl";
      vi.spyOn(navigator, "languages", "get").mockReturnValue([locale!]);
      vi.spyOn(navigator, "language", "get").mockReturnValue(locale!);
      await open();
      expect((wrapper.find(".welcome-language select").element as HTMLSelectElement).value).toBe(expected);
      expect(document.documentElement.lang).toBe(expected);
      expect(api.saveSettings).not.toHaveBeenCalled();
      await wrapper.find(".welcome-actions button").trigger("click");
      await flushPromises();
      expect(api.saveSettings).toHaveBeenCalledExactlyOnceWith({ ...data.settings, language: expected });
      expect(data.languageChosen).toBe(true);
    },
  );
  it("keeps saved Dutch even when device preferences suggest French", async () => {
    freshAccount();
    data.languageChosen = true;
    data.settings.language = "nl";
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr-BE"]);
    await open();
    expect(wrapper.find(".welcome-screen h1").text()).toBe("Welkom!");
    expect((wrapper.find(".welcome-language select").element as HTMLSelectElement).value).toBe("nl");
    expect(api.saveSettings).not.toHaveBeenCalled();
  });
  it("allows a suggested language to be overridden and keeps that choice after a save failure", async () => {
    freshAccount();
    data.languageChosen = false;
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr-BE"]);
    vi.mocked(api.saveSettings).mockRejectedValueOnce(new Error("Offline"));
    await open();
    await wrapper.find(".welcome-language select").setValue("de");
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect((wrapper.find(".welcome-language select").element as HTMLSelectElement).value).toBe("de");
    expect(data.languageChosen).toBe(false);
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(data.settings.language).toBe("de");
    expect(data.languageChosen).toBe(true);
  });
  it("persists the selected language before showing the full-page identity step", async () => {
    freshAccount();
    let finish!: (state: AppState) => void;
    vi.mocked(api.saveSettings).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    expect(wrapper.find(".welcome-screen h1").text()).toBe("Welcome!");
    expect(wrapper.find(".topbar .language-picker").exists()).toBe(false);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.findAll(".welcome-language option").map((option) => option.text()))
      .toEqual(["English", "Nederlands", "Français", "Deutsch"]);
    await wrapper.find(".welcome-language select").setValue("fr");
    expect(wrapper.find(".welcome-screen h1").text()).toBe("Bienvenue !");
    await wrapper.find(".welcome-actions button").trigger("click");
    expect(api.saveSettings).toHaveBeenCalledExactlyOnceWith({ ...data.settings, language: "fr" });
    expect(wrapper.find(".welcome-screen").exists()).toBe(true);
    expect(wrapper.find(".welcome-language select").attributes("disabled")).toBeDefined();
    data.settings.language = "fr";
    finish(clone(data));
    await flushPromises();
    expect(wrapper.find(".welcome-screen").exists()).toBe(false);
    expect(wrapper.find("main > .journey-progress > .workflow-setup").exists()).toBe(true);
    expect(wrapper.find(".workflow-current").text()).toBe("Étape 1 sur 3");
    expect(wrapper.find(".wizard-card .workflow-steps").exists()).toBe(false);
    expect(wrapper.findAll(".workflow-list li")).toHaveLength(3);
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
  });

  it("stays on welcome with the chosen language when persistence fails and allows retry", async () => {
    freshAccount();
    vi.mocked(api.saveSettings).mockRejectedValueOnce(new Error("Settings could not be saved"));
    await open();
    await wrapper.find(".welcome-language select").setValue("de");
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="alert"]').text()).toContain("Settings could not be saved");
    expect(wrapper.find(".welcome-screen h1").text()).toBe("Willkommen!");
    expect((wrapper.find(".welcome-language select").element as HTMLSelectElement).value).toBe("de");
    expect(wrapper.find(".wizard-card").exists()).toBe(false);
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(api.saveSettings).toHaveBeenCalledTimes(2);
    expect(data.settings.language).toBe("de");
    expect(wrapper.find(".workflow-current").text()).toBe("Schritt 1 von 3");
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("keeps account choices local and requires profile review, key backup and every consent before approval", async () => {
    freshAccount();
    vi.mocked(api.createIdentity).mockImplementation(async () => {
      data.identity = { publicKey: "a".repeat(64), npub: "npub-fixture", locked: false, keyExported: false };
      return clone(data);
    });
    vi.mocked(api.exportKey).mockImplementation(async () => {
      data.identity.keyExported = true;
      return true;
    });
    vi.mocked(api.saveProfile).mockImplementation(async (profile, acceptTerms) => {
      data.profile = clone(profile);
      data.termsAccepted = acceptTerms;
      data.onboarded = true;
      return clone(data);
    });
    await open();
    expect(api.saveSettings).not.toHaveBeenCalled();
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.login).not.toHaveBeenCalled();
    await button("Continue").trigger("click");
    await flushPromises();
    expect(wrapper.find(".workflow-current").text()).toBe("Step 1 of 3");
    expect(wrapper.findAll(".workflow-name").map((item) => item.text()))
      .toEqual(["Account", "Public profile", "Review & publish"]);
    expect(wrapper.find(".account-heading h2").text()).toBe("Create your account");
    expect(wrapper.findAll(".segmented button").map((item) => item.text()))
      .toEqual(["New account", "Use an existing key"]);
    expect(button("New account").attributes("aria-pressed")).toBe("true");
    await button("Use an existing key").trigger("click");
    expect(button("Use an existing key").attributes("aria-pressed")).toBe("true");
    expect(wrapper.find('textarea[name="secret"]').attributes("required")).toBeDefined();
    expect(button("Log in").exists()).toBe(true);
    await button("New account").trigger("click");
    expect(wrapper.find('textarea[name="secret"]').exists()).toBe(false);
    expect(wrapper.find(".new-key-panel button").text()).toBe("Create account");
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.login).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.saveSettings).toHaveBeenCalledOnce();
    await wrapper.find(".new-key-panel button").trigger("click");
    await flushPromises();
    expect(api.createIdentity).toHaveBeenCalledOnce();
    expect(wrapper.find(".workflow-current").text()).toBe("Step 2 of 3");
    expect(wrapper.find(".account-heading h2").text()).toBe("Public profile");
    expect(wrapper.findAll(".profile-section-heading").map((item) => item.text()))
      .toEqual(["Business details", "Contact details", "Profile image optional"]);
    for (const name of ["name", "business"]) {
      const input = wrapper.find(`input[name="${name}"]`);
      expect(input.attributes("required")).toBeDefined();
      expect((input.element as HTMLInputElement).checkValidity()).toBe(false);
      await input.setValue(name === "name" ? "Fixture broker" : "Fixture agency");
      expect((input.element as HTMLInputElement).checkValidity()).toBe(true);
    }
    for (const name of ["website", "phone", "picture"])
      expect(wrapper.find(`input[name="${name}"]`).attributes("required")).toBeUndefined();
    expect(api.saveProfile).not.toHaveBeenCalled();
    await wrapper.find(".wizard-card form").trigger("submit");
    expect(wrapper.find(".account-heading h2").text()).toBe("Review & publish");
    expect(wrapper.find(".workflow-current").text()).toBe("Step 3 of 3");
    expect(wrapper.findAll('.terms input[type="checkbox"]')).toHaveLength(3);
    const approve = button("Publish brokerage profile");
    expect(approve.attributes("disabled")).toBeDefined();
    for (const input of wrapper.findAll('.terms input[type="checkbox"]')) {
      await input.setValue(true);
      expect(approve.attributes("disabled")).toBeDefined();
    }
    expect(api.exportKey).not.toHaveBeenCalled();
    await button("Save private key .txt").trigger("click");
    await flushPromises();
    expect(api.exportKey).toHaveBeenCalledOnce();
    expect(approve.attributes("disabled")).toBeUndefined();
    for (const input of wrapper.findAll('.terms input[type="checkbox"]')) {
      await input.setValue(false);
      expect(approve.attributes("disabled")).toBeDefined();
      await input.setValue(true);
      expect(approve.attributes("disabled")).toBeUndefined();
    }
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    await approve.trigger("click");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith({
      name: "Fixture broker", businessName: "Fixture agency", website: "", phone: "", picture: null,
    }, true, null);
    expect(wrapper.find(".connect-card h2").text()).toBe("Import Listing Scan");
    expect(api.scan).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("logs in with an existing key only on submission and clears the secret fields", async () => {
    freshAccount();
    vi.mocked(api.login).mockImplementation(async () => {
      data.identity = { publicKey: "b".repeat(64), npub: "npub-existing-fixture", locked: false, keyExported: true };
      return clone(data);
    });
    await open();
    await button("Continue").trigger("click");
    await flushPromises();
    await button("Use an existing key").trigger("click");
    await wrapper.find('textarea[name="secret"]').setValue("fixture-secret-not-a-real-key");
    await wrapper.find('input[name="passphrase"]').setValue("fixture-passphrase");
    expect(api.login).not.toHaveBeenCalled();
    await wrapper.find(".wizard-card form").trigger("submit");
    await flushPromises();
    expect(api.login).toHaveBeenCalledExactlyOnceWith("fixture-secret-not-a-real-key", "fixture-passphrase");
    expect(wrapper.find(".account-heading h2").text()).toBe("Public profile");
    await button("Back").trigger("click");
    expect((wrapper.find('textarea[name="secret"]').element as HTMLTextAreaElement).value).toBe("");
    expect((wrapper.find('input[name="passphrase"]').element as HTMLInputElement).value).toBe("");
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("bypasses welcome for returning brokerages and preserves the header and skipped badge", async () => {
    await open();
    expect(wrapper.find(".welcome-screen").exists()).toBe(false);
    expect(wrapper.find(".topbar .wordmark").exists()).toBe(true);
    expect(wrapper.find(".topbar .business-label").text()).toBe("Agency");
    expect(wrapper.find(".topbar .language-picker").exists()).toBe(true);
    expect(wrapper.find("main > .journey-progress > .workflow-steps .workflow-current").text()).toBe("Step 3 of 4");
    expect(wrapper.find(".portfolio .workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".verification-badge").text()).toBe("NIP-05: Skipped / not verified");
    expect(wrapper.findAll(".workflow-list li")[1]!.classes()).toContain("skipped");
    expect(api.saveSettings).not.toHaveBeenCalled();
  });

  it("resumes an unfinished brokerage profile without showing welcome or creating another identity", async () => {
    data.onboarded = false;
    await open();
    expect(wrapper.find(".welcome-screen").exists()).toBe(false);
    expect(wrapper.find(".workflow-current").text()).toBe("Step 2 of 3");
    expect((wrapper.find('input[name="name"]').element as HTMLInputElement).value).toBe("Broker");
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.saveSettings).not.toHaveBeenCalled();
  });
});

describe("optional domain identity after scanning", () => {
  async function firstScan() {
    data.nip05.setup = "not-started";
    data.listings[0]!.images = ["https://images.agency.be/first.jpg", "https://images.agency.be/second.jpg"];
    vi.mocked(api.scan).mockImplementation(async () => clone(data));
    await open();
    await check("one");
    await beginScan();
    expect(wrapper.find(".verification-card").exists()).toBe(true);
    expect(wrapper.find("main > .journey-progress .workflow-current").text()).toBe("Step 2 of 4");
    expect(wrapper.find(".verification-card .workflow-steps").exists()).toBe(false);
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
  }

  it("generates current-key JSON and exports locally without checking, publishing or changing state", async () => {
    vi.mocked(api.exportNip05).mockResolvedValue(false);
    await firstScan();
    const before = clone(data);
    await button("Generate file").trigger("click");
    await flushPromises();
    expect(api.prepareNip05).toHaveBeenCalledExactlyOnceWith("agency@agency.be");
    expect(JSON.parse((wrapper.find(".nip05-json").element as HTMLTextAreaElement).value))
      .toEqual({ names: { agency: data.identity.publicKey } });
    expect(wrapper.find(".nip05-json").attributes("readonly")).toBeDefined();
    expect(wrapper.find(".nip05-status").text()).toContain("Not checked / not verified");
    await button("Export JSON").trigger("click");
    await flushPromises();
    expect(api.exportNip05).toHaveBeenCalledExactlyOnceWith("agency@agency.be");
    expect(api.checkNip05).not.toHaveBeenCalled();
    expect(api.skipNip05).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(data).toEqual(before);
  });

  it("keeps a live match unpublished until separate approval and persists skipping on continue", async () => {
    vi.mocked(api.checkNip05).mockImplementation(async (identifier) => {
      data.nip05 = { setup: "not-started", identifier, checkedAt: Math.floor(Date.now() / 1000) - 1, status: "match", message: null };
      return clone(data);
    });
    await firstScan();
    expect(button("Publish identifier").attributes("disabled")).toBeDefined();
    await button("Check live mapping").trigger("click");
    await flushPromises();
    expect(api.checkNip05).toHaveBeenCalledExactlyOnceWith("agency@agency.be");
    expect(wrapper.find(".nip05-status").text()).toContain("Domain matches / not published");
    expect(button("Publish identifier").attributes("disabled")).toBeUndefined();
    expect(data.profile?.nip05).toBeUndefined();
    expect(api.publishNip05).not.toHaveBeenCalled();
    await button("Continue to review").trigger("click");
    await flushPromises();
    expect(api.skipNip05).toHaveBeenCalledOnce();
    expect(wrapper.find(".verification-badge").text()).toContain("Skipped / not verified");
    expect(wrapper.find(".workflow-current").text()).toBe("Step 3 of 4");
    expect(card("one").classes()).toContain("selected");
    expect(data.changes.map(({ id }) => id)).toEqual(["one", "two"]);
    expect(data.listings[0]!.images).toHaveLength(2);
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("skips explicitly, keeps the selected drafts and does not prompt again on the next scan", async () => {
    await firstScan();
    await button("Skip for now").trigger("click");
    await flushPromises();
    expect(api.skipNip05).toHaveBeenCalledOnce();
    expect(data.nip05.setup).toBe("skipped");
    expect(wrapper.find(".verification-card").exists()).toBe(false);
    expect(card("one").classes()).toContain("selected");
    await beginScan();
    expect(api.scan).toHaveBeenCalledTimes(2);
    expect(wrapper.find(".verification-card").exists()).toBe(false);
    expect(card("one").classes()).toContain("selected");
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
  });

  it("does not leave optional setup when persisting a skip fails", async () => {
    vi.mocked(api.skipNip05).mockRejectedValue(new Error("Skip could not be saved"));
    await firstScan();
    await button("Skip for now").trigger("click");
    await flushPromises();
    expect(wrapper.find(".verification-card").exists()).toBe(true);
    expect(wrapper.find('[role="alert"]').text()).toContain("Skip could not be saved");
    expect(data.nip05.setup).toBe("not-started");
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("publishes a checked identifier only on its explicit button and continues without marking it skipped", async () => {
    await firstScan();
    data.nip05 = { setup: "not-started", identifier: "agency@agency.be", checkedAt: Math.floor(Date.now() / 1000) - 1, status: "match", message: null };
    vi.mocked(api.checkNip05).mockImplementation(async () => clone(data));
    vi.mocked(api.publishNip05).mockImplementation(async (identifier) => {
      data.profile!.nip05 = identifier;
      data.nip05.setup = "configured";
      return clone(data);
    });
    await button("Check live mapping").trigger("click");
    await flushPromises();
    expect(api.publishNip05).not.toHaveBeenCalled();
    await button("Publish identifier").trigger("click");
    await flushPromises();
    expect(api.publishNip05).toHaveBeenCalledExactlyOnceWith("agency@agency.be");
    expect(wrapper.find(".nip05-status").text()).toContain("Domain linked to profile");
    await button("Continue to review").trigger("click");
    await flushPromises();
    expect(api.skipNip05).not.toHaveBeenCalled();
    expect(wrapper.find(".verification-badge").text()).toContain("Domain linked to profile");
    expect(card("one").classes()).toContain("selected");
    expect(api.publish).not.toHaveBeenCalled();
  });
});

describe("real scan activity", () => {
  const progress = (
    scanId: string,
    values: Partial<ScanProgress> = {},
  ): ScanProgress => ({
    scanId,
    phase: "page",
    currentUrl: "https://agency.be/property/one",
    sitemapsRead: 2,
    pagesDiscovered: 7,
    pagesScanned: 3,
    listingPages: 2,
    uniqueListings: 0,
    errors: 0,
    thumbnailsProcessed: 0,
    thumbnailsTotal: 0,
    complete: null,
    message: "Reading property page",
    lastError: null,
    ...values,
  });

  it("subscribes before scanning, uses real counters, ignores stale events and cleans up on success", async () => {
    let update!: (p: ScanProgress) => void;
    let finish!: (state: AppState) => void;
    const stop = vi.fn();
    vi.mocked(api.onScanProgress).mockImplementation(async (handler) => {
      update = handler;
      return stop;
    });
    vi.mocked(api.scan).mockReturnValue(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    await open();
    await beginScan();
    expect(api.onScanProgress).toHaveBeenCalledOnce();
    expect(
      vi.mocked(api.onScanProgress).mock.invocationCallOrder[0],
    ).toBeLessThan(vi.mocked(api.scan).mock.invocationCallOrder[0]!);
    const [url, id] = vi.mocked(api.scan).mock.calls[0]!;
    expect(url).toBe("https://agency.be");
    expect(id).toMatch(/^[a-f0-9-]{36}$/);
    expect(wrapper.find(".scan-progress").exists()).toBe(true);
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import Listing Scan");
    update(
      progress("old-scan", {
        currentUrl: "https://wrong.be/ignored",
        pagesScanned: 999,
      }),
    );
    await flushPromises();
    expect(wrapper.find(".scan-progress").text()).not.toContain("wrong.be");
    update(progress(id));
    await flushPromises();
    expect(wrapper.find(".scan-current-stage").text()).toContain(
      "Reading property pages",
    );
    expect(wrapper.find("progress").attributes("value")).toBe("3");
    expect(wrapper.find("progress").attributes("max")).toBe("7");
    expect(wrapper.find(".scan-current-page").text()).toContain(
      "/property/one",
    );
    update(progress(id, { pagesDiscovered: 11, pagesScanned: 4 }));
    await flushPromises();
    expect(wrapper.find("progress").attributes("value")).toBe("4");
    expect(wrapper.find("progress").attributes("max")).toBe("11");
    expect(wrapper.find(".scan-progress").text()).not.toMatch(/\d+%/);
    finish(clone(data));
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(wrapper.find(".scan-progress").exists()).toBe(false);
    expect(wrapper.find(".busy-toast").exists()).toBe(false);
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("limits activity history and unregisters when the view is destroyed", async () => {
    let update!: (p: ScanProgress) => void;
    let finish!: (state: AppState) => void;
    const stop = vi.fn();
    vi.mocked(api.onScanProgress).mockImplementation(async (handler) => {
      update = handler;
      return stop;
    });
    vi.mocked(api.scan).mockReturnValue(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    await open();
    await beginScan();
    const id = vi.mocked(api.scan).mock.calls[0]![1];
    for (let i = 0; i < 12; i++)
      update(
        progress(id, {
          currentUrl: `https://agency.be/property/${i}`,
          pagesScanned: i,
          pagesDiscovered: 20,
        }),
      );
    await flushPromises();
    expect(wrapper.findAll(".scan-activity li")).toHaveLength(6);
    expect(wrapper.findAll(".scan-activity li")[0]!.text()).toContain("/11");
    wrapper.unmount();
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    finish(clone(data));
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
  });

  it("removes the progress view after failure without hiding the previous inventory or error", async () => {
    let fail!: (error: Error) => void;
    const stop = vi.fn();
    vi.mocked(api.onScanProgress).mockResolvedValue(stop);
    vi.mocked(api.scan).mockReturnValue(
      new Promise((_resolve, reject) => {
        fail = reject;
      }),
    );
    await open();
    await beginScan();
    fail(new Error("Source request failed"));
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(wrapper.find(".scan-progress").exists()).toBe(false);
    expect(wrapper.find('[role="alert"]').text()).toContain(
      "Source request failed",
    );
    expect(wrapper.findAll(".listing-card")).toHaveLength(3);
    expect(wrapper.find(".busy-toast").exists()).toBe(false);
  });

  it("still scans with an honest indeterminate view if live events are unavailable", async () => {
    let finish!: (state: AppState) => void;
    vi.mocked(api.onScanProgress).mockRejectedValue(
      new Error("Event permission unavailable"),
    );
    vi.mocked(api.scan).mockReturnValue(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    await open();
    await beginScan();
    expect(api.scan).toHaveBeenCalledOnce();
    expect(wrapper.find(".scan-progress").text()).toContain(
      "Live activity updates are unavailable",
    );
    expect(wrapper.find("progress").attributes("value")).toBeUndefined();
    expect(
      wrapper.findAll(".scan-counters strong").map((c) => c.text()),
    ).toEqual(["—", "—", "—", "—"]);
    finish(clone(data));
    await flushPromises();
    expect(wrapper.find(".scan-progress").exists()).toBe(false);
  });

  it("does not start a native scan after unmounting during listener registration", async () => {
    let registered!: (stop: () => void) => void;
    const stop = vi.fn();
    vi.mocked(api.onScanProgress).mockReturnValue(
      new Promise((resolve) => {
        registered = resolve;
      }),
    );
    await open();
    await beginScan();
    expect(api.scan).not.toHaveBeenCalled();
    wrapper.unmount();
    registered(stop);
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(api.scan).not.toHaveBeenCalled();
  });
});
afterEach(() => {
  if (wrapper?.exists()) wrapper.unmount();
  vi.restoreAllMocks();
});

describe("visible, selected-only listing review", () => {
  it("checking and unchecking visibly updates the card and count, without publishing", async () => {
    await open();
    await check("one");
    expect(card("one").classes()).toContain("selected");
    expect(card("one").text()).toContain("Selected for upload");
    expect(wrapper.find(".selection-summary").text()).toContain("1 selected");
    expect(
      button("Review selected (1)").attributes("disabled"),
    ).toBeUndefined();
    expect(card("two").classes()).not.toContain("selected");
    expect(card("extra").find('input[type="checkbox"]').exists()).toBe(false);
    await check("one", false);
    expect(card("one").classes()).not.toContain("selected");
    expect(wrapper.find(".selection-summary").text()).toContain("0 selected");
    expect(button("Review selected (0)").attributes("disabled")).toBeDefined();
    expect(api.publish).not.toHaveBeenCalled();
  });
  it("Clear selection clears a partial selection rather than selecting all", async () => {
    await open();
    await check("one");
    await button("Clear selection").trigger("click");
    expect(wrapper.findAll(".listing-card.selected")).toHaveLength(0);
    expect(wrapper.findAll('input[type="checkbox"]:checked')).toHaveLength(0);
  });
  it("bulk selection includes only visible pending listings", async () => {
    await open();
    await wrapper.find(".search input").setValue("Canal");
    await button("Select visible listings").trigger("click");
    await wrapper.find(".search input").setValue("");
    expect(card("two").classes()).toContain("selected");
    expect(card("one").classes()).not.toContain("selected");
    expect(card("extra").classes()).not.toContain("selected");
  });
  it("makes an existing selection outside the search visible in the summary", async () => {
    await open();
    await check("one");
    await wrapper.find(".search input").setValue("Canal");
    expect(wrapper.find(".hidden-selection").text()).toBe(
      "1 selected outside this view",
    );
    await button("Clear selection").trigger("click");
    expect(wrapper.find(".hidden-selection").exists()).toBe(false);
  });
  it("lets incomplete listings be selected for review but blocks final publication", async () => {
    data.listings[0]!.price = null;
    Object.assign(data.changes[0]!, {
      canPublish: false,
      issues: ["Review required: price or explicit on-request terms"],
    });
    await open();
    expect(
      card("one").find('input[type="checkbox"]').attributes("disabled"),
    ).toBeUndefined();
    await check("one");
    await review();
    const dialog = wrapper.find('[role="dialog"]');
    expect(dialog.text()).toContain("Complete the required details");
    expect(dialog.text()).toContain("Review required: price");
    expect(dialog.text()).not.toContain("Canal apartment");
    expect(
      button("Approve & publish", dialog).attributes("disabled"),
    ).toBeDefined();
    expect(api.publish).not.toHaveBeenCalled();
  });
  it("keeps selection while correcting missing data and approves the new revision only", async () => {
    data.listings[0]!.price = null;
    Object.assign(data.changes[0]!, {
      canPublish: false,
      issues: ["Unresolved asking price"],
    });
    vi.mocked(api.edit).mockImplementation(async (draft) => {
      data.listings[0] = clone(draft);
      Object.assign(data.changes[0]!, {
        draft: clone(draft),
        canPublish: true,
        issues: [],
        revision: "corrected-revision",
      });
      return clone(data);
    });
    vi.mocked(api.publish).mockImplementation(async (approved) => {
      data.changes = data.changes.filter(
        (c) => !approved.some((a) => a.id === c.id),
      );
      return clone(data);
    });
    await open();
    await check("one");
    await review();
    await button("Review details", wrapper.find('[role="dialog"]')).trigger(
      "click",
    );
    expect(wrapper.find(".editor-issues").text()).toContain(
      "Unresolved asking price",
    );
    expect(
      (wrapper.find('input[name="currency"]').element as HTMLInputElement)
        .value,
    ).toBe("");
    await wrapper.find('input[name="amount"]').setValue("405000");
    await wrapper.find('input[name="currency"]').setValue("EUR");
    expect(button("Save & return").exists()).toBe(true);
    await wrapper.find(".editor-form").trigger("submit");
    await flushPromises();
    expect(api.edit).toHaveBeenCalledOnce();
    expect(card("one").classes()).toContain("selected");
    const approve = button(
      "Approve & publish",
      wrapper.find('[role="dialog"]'),
    );
    expect(approve.attributes("disabled")).toBeUndefined();
    expect(api.publish).not.toHaveBeenCalled();
    await approve.trigger("click");
    await flushPromises();
    expect(api.publish).toHaveBeenCalledExactlyOnceWith([
      { id: "one", revision: "corrected-revision" },
    ]);
  });
  it("publishes exactly the checked revisions and leaves unchecked/existing listings alone", async () => {
    vi.mocked(api.publish).mockImplementation(async (approved) => {
      data.changes = data.changes.filter(
        (c) => !approved.some((a) => a.id === c.id),
      );
      return clone(data);
    });
    await open();
    await check("two");
    await review();
    expect(wrapper.find('[role="dialog"]').text()).not.toContain(
      "Garden house",
    );
    await button("Approve & publish", wrapper.find('[role="dialog"]')).trigger(
      "click",
    );
    await flushPromises();
    expect(api.publish).toHaveBeenCalledExactlyOnceWith([
      { id: "two", revision: "revision-two" },
    ]);
    expect(card("extra").text()).toContain("Existing listing");
    expect(card("one").find('input[type="checkbox"]').exists()).toBe(true);
  });
  it("keeps held listings selected and does not report a held batch as published", async () => {
    vi.mocked(api.publish).mockImplementation(async () => {
      Object.assign(data.changes[0]!, {
        canPublish: false,
        issues: ["Remote revision changed"],
      });
      return clone(data);
    });
    await open();
    await check("one");
    await review();
    await button("Approve & publish", wrapper.find('[role="dialog"]')).trigger(
      "click",
    );
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect(wrapper.text()).toContain(
      "Some selected listings are still pending or need review",
    );
    expect(card("one").classes()).toContain("selected");
    expect(
      button("Approve & publish", wrapper.find('[role="dialog"]')).attributes(
        "disabled",
      ),
    ).toBeDefined();
  });
  it("saves a draft and moves to the next visible listing without silently selecting it", async () => {
    vi.mocked(api.edit).mockImplementation(async (draft) => {
      data.listings[0] = clone(draft);
      data.changes[0]!.draft = clone(draft);
      return clone(data);
    });
    await open();
    await button("Review details", card("one")).trigger("click");
    expect(wrapper.find(".review-navigation").text()).toContain(
      "Listing 1 of 2",
    );
    await wrapper.find('input[name="title"]').setValue("Reviewed garden house");
    await wrapper.find(".editor-form").trigger("submit");
    await flushPromises();
    expect(wrapper.find(".review-navigation").text()).toContain(
      "Listing 2 of 2",
    );
    expect(
      (wrapper.find('input[name="title"]').element as HTMLInputElement).value,
    ).toBe("Canal apartment");
    expect(api.publish).not.toHaveBeenCalled();
    expect(wrapper.find(".selection-summary").text()).toContain("0 selected");
  });
});

describe("first-photo preview requests", () => {
  const first = "https://images.agency.be/first.jpg";
  const second = "https://images.agency.be/second.jpg";
  function withCover() {
    data.listings[0]!.images = [first, second];
  }
  it("loads covers in bounded batches beyond the first 24 listings", async () => {
    data.listings = Array.from({ length: 30 }, (_, i) => ({
      ...listing(`cover-${i}`, `Property ${i}`),
      images: [`https://images.agency.be/${i}.jpg`, second],
    }));
    data.changes = [];
    vi.mocked(api.loadPreviews).mockImplementation(async (ids) => {
      for (const id of ids) data.previews[id] = `data:image/jpeg;base64,${id}`;
      return clone(data);
    });
    await open();
    expect(vi.mocked(api.loadPreviews).mock.calls.map(([ids]) => ids.length)).toEqual([24, 6]);
    expect(wrapper.findAll(".listing-card .cover-photo img")).toHaveLength(30);
    expect(card("cover-29").find("img").attributes("src")).toBe(
      "data:image/jpeg;base64,cover-29",
    );
    expect(data.listings[29]!.images).toHaveLength(2);
    expect(api.publish).not.toHaveBeenCalled();
  });
  it("shows just the first link and allows a failed cover request to be retried", async () => {
    withCover();
    vi.mocked(api.loadPreviews).mockReset()
      .mockRejectedValueOnce(new Error("Image unavailable"))
      .mockImplementationOnce(async () => {
        data.previews.one = "data:image/jpeg;base64,cover";
        return clone(data);
      });
    await open();
    expect(card("one").findAll(".cover-link")).toHaveLength(1);
    expect(card("one").find(".cover-link").text()).toContain(first);
    expect(card("one").text()).not.toContain(second);
    expect(card("one").text()).toContain("Preview unavailable");
    await card("one").find(".cover-link").trigger("click");
    expect(api.openExternal).toHaveBeenCalledWith(first);
    await button("Retry", card("one")).trigger("click");
    await flushPromises();
    expect(api.loadPreviews).toHaveBeenNthCalledWith(1, ["one"]);
    expect(api.loadPreviews).toHaveBeenNthCalledWith(2, ["one"]);
    expect(card("one").find("img").attributes("src")).toBe("data:image/jpeg;base64,cover");
  });
  it("does not replace a newer draft or its changed cover with a late preview response", async () => {
    withCover();
    let resolve!: (value: AppState) => void;
    const stale = clone(data);
    stale.previews.one = "data:image/jpeg;base64,old-cover";
    vi.mocked(api.loadPreviews).mockImplementationOnce(() =>
      new Promise((done) => { resolve = done; }),
    );
    vi.mocked(api.loadPreviews).mockImplementation(async () => {
      data.previews.one = "data:image/jpeg;base64,new-cover";
      return clone(data);
    });
    vi.mocked(api.edit).mockImplementation(async (draft) => {
      data.listings[0] = clone(draft);
      data.changes[0]!.draft = clone(draft);
      data.changes[0]!.revision = "new-revision";
      return clone(data);
    });
    await open();
    await check("one");
    await button("Review details", card("one")).trigger("click");
    await wrapper.find('input[name="title"]').setValue("Updated garden house");
    await wrapper.find('textarea[name="images"]').setValue(`${second}\n${first}`);
    await wrapper.find(".editor-form").trigger("submit");
    await flushPromises();
    resolve(stale);
    await flushPromises();
    expect(card("one").text()).toContain("Updated garden house");
    expect(card("one").classes()).toContain("selected");
    expect(card("one").find("img").attributes("src")).toBe("data:image/jpeg;base64,new-cover");
    expect(api.loadPreviews).toHaveBeenCalledTimes(2);
    expect(api.publish).not.toHaveBeenCalled();
  });
  it("does not fetch cached covers or listings without a photo", async () => {
    withCover();
    data.previews.one = "data:image/jpeg;base64,cached";
    await open();
    expect(api.loadPreviews).not.toHaveBeenCalled();
    expect(card("one").find("img").attributes("src")).toBe(data.previews.one);
    expect(card("two").text()).toContain("No photo provided");
  });
  it("reloads a visible cached cover if a later state response no longer contains it", async () => {
    withCover();
    data.previews.one = "data:image/jpeg;base64,cached";
    vi.mocked(api.load).mockImplementation(async () => {
      data.previews = {};
      return clone(data);
    });
    vi.mocked(api.loadPreviews).mockImplementation(async () => {
      data.previews.one = "data:image/jpeg;base64,reloaded";
      return clone(data);
    });
    await open();
    expect(api.loadPreviews).not.toHaveBeenCalled();
    await button("Refresh from Nostr").trigger("click");
    await flushPromises();
    expect(api.loadPreviews).toHaveBeenCalledExactlyOnceWith(["one"]);
    expect(card("one").find("img").attributes("src")).toBe(data.previews.one);
  });
});

describe("profile image approval", () => {
  const attachment = { id: "local-picture", name: "brokerage.png", preview: "data:image/png;base64,aGVsbG8=" };
  async function choosePicture() {
    await button("Upload an image").trigger("click");
    await button("Choose an image").trigger("click");
    await flushPromises();
    expect(api.selectProfilePicture).toHaveBeenCalledOnce();
    expect(wrapper.find(".picture-preview").text()).toContain("brokerage.png");
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  }
  beforeEach(() => {
    vi.mocked(api.selectProfilePicture).mockResolvedValue(clone(attachment));
  });

  it("retains the signup attachment across wizard steps and passes it only when the profile is approved", async () => {
    data.onboarded = false;
    data.termsAccepted = false;
    vi.mocked(api.saveProfile).mockImplementation(async (profile, acceptTerms) => {
      data.profile = clone(profile);
      data.onboarded = true;
      data.termsAccepted = acceptTerms;
      return clone(data);
    });
    await open();
    await choosePicture();
    await wrapper.find(".wizard-card form").trigger("submit");
    expect(wrapper.find(".workflow-current").text()).toBe("Step 3 of 3");
    expect(api.saveProfile).not.toHaveBeenCalled();
    await button("Back").trigger("click");
    expect(wrapper.find(".picture-preview").text()).toContain("brokerage.png");
    await wrapper.find(".wizard-card form").trigger("submit");
    for (const input of wrapper.findAll('.terms input[type="checkbox"]')) await input.setValue(true);
    await button("Publish brokerage profile").trigger("click");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith(data.profile, true, attachment.id);
    expect(wrapper.find(".connect-card").exists()).toBe(true);
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("passes the selected local attachment as the third editor-save argument only on approval", async () => {
    vi.mocked(api.saveProfile).mockImplementation(async () => clone(data));
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    expect(wrapper.find(".modal h2").text()).toBe("Public profile");
    await choosePicture();
    await wrapper.find('.modal input[name="name"]').setValue("Approved broker");
    expect(api.saveProfile).not.toHaveBeenCalled();
    await wrapper.find(".modal form").trigger("submit");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith({ ...data.profile, name: "Approved broker" }, false, attachment.id);
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
  });

  it("clears the local attachment when an image link is chosen and explicitly saves null", async () => {
    vi.mocked(api.saveProfile).mockImplementation(async () => clone(data));
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await choosePicture();
    await button("Use an image link").trigger("click");
    await wrapper.find('input[name="picture"]').setValue("https://agency.be/logo.png");
    expect(wrapper.find(".picture-preview").exists()).toBe(false);
    expect(api.saveProfile).not.toHaveBeenCalled();
    await wrapper.find(".modal form").trigger("submit");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith({ ...data.profile, picture: "https://agency.be/logo.png" }, false, null);
  });

  it("drops consumed attachment tokens and preserves the accepted picture when retrying delivery", async () => {
    const submitted = clone(data.profile);
    vi.mocked(api.saveProfile).mockImplementation(async () => {
      data.deliveries = [{ id: "profile-images", kind: "profile", title: "Broker profile", status: "pending-images", error: "Image server unavailable", eventId: null }];
      data.profile!.picture = "https://blossom.vastgoed.net/approved.jpg";
      return clone(data);
    });
    vi.mocked(api.retry).mockImplementation(async () => {
      data.deliveries[0]!.status = "accepted";
      data.deliveries[0]!.error = null;
      return clone(data);
    });
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await choosePicture();
    await wrapper.find(".modal form").trigger("submit");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith(submitted, false, attachment.id);
    expect(wrapper.find('.modal .inline-warning').text()).toContain("Image server unavailable");
    expect(wrapper.find(".picture-preview").exists()).toBe(false);
    expect(button("Publish updated profile").attributes("disabled")).toBeDefined();
    await button("Retry approved profile").trigger("click");
    await flushPromises();
    expect(api.retry).toHaveBeenCalledExactlyOnceWith(["profile-images"]);
    expect(api.saveProfile).toHaveBeenCalledOnce();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect(wrapper.find(".picture-preview").exists()).toBe(false);
    expect(wrapper.find('.modal [role="status"]').text()).toContain("Further edits still need your approval");
    expect(api.publish).not.toHaveBeenCalled();
    vi.mocked(api.saveProfile).mockImplementation(async () => clone(data));
    await wrapper.find('.modal input[name="name"]').setValue("Further edit");
    await wrapper.find('.modal form').trigger("submit");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenLastCalledWith(
      { ...data.profile, name: "Further edit" }, false, null,
    );
  });
  it("resumes pending signup picture delivery at the final setup step after restart", async () => {
    data.onboarded = false;
    data.termsAccepted = true;
    data.deliveries = [{ id: "pending-avatar", kind: "profile", title: "Broker profile", status: "pending-images", error: "Image server refused the upload", eventId: "pending-avatar" }];
    await open();
    expect(wrapper.find(".workflow-current").text()).toBe("Step 3 of 3");
    expect(wrapper.find(".inline-warning").text()).toContain("Image server refused");
    expect(button("Retry approved profile").exists()).toBe(true);
    expect(wrapper.find(".portfolio").exists()).toBe(false);
  });
  it("can stop a refused signup image upload without silently publishing a replacement", async () => {
    data.onboarded = false;
    data.deliveries = [{ id: "pending-avatar", kind: "profile", title: "Broker profile", status: "pending-images", error: "Image server refused the upload", eventId: "pending-avatar" }];
    vi.mocked(api.cancelProfileUpload).mockImplementation(async () => {
      data.deliveries[0]!.status = "cancelled-images";
      data.onboarded = true;
      return clone(data);
    });
    await open();
    await button("Stop image upload").trigger("click");
    await flushPromises();
    expect(api.cancelProfileUpload).toHaveBeenCalledExactlyOnceWith("pending-avatar");
    expect(wrapper.find(".connect-card").exists()).toBe(true);
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });
  it("can stop an image upload in the editor and approve a replacement URL separately", async () => {
    data.profile!.picture = "https://blossom.vastgoed.net/refused.jpg";
    data.deliveries = [{ id: "pending-avatar", kind: "profile", title: "Broker profile", status: "pending-images", error: "Image server refused the upload", eventId: "pending-avatar" }];
    vi.mocked(api.cancelProfileUpload).mockImplementation(async () => {
      data.deliveries[0]!.status = "cancelled-images";
      return clone(data);
    });
    vi.mocked(api.saveProfile).mockImplementation(async () => clone(data));
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await button("Stop image upload", wrapper.find(".modal")).trigger("click");
    await flushPromises();
    await wrapper.find('.modal input[name="picture"]').setValue("https://agency.be/logo.jpg");
    expect(api.saveProfile).not.toHaveBeenCalled();
    await wrapper.find('.modal form').trigger("submit");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith(
      { ...data.profile, picture: "https://agency.be/logo.jpg" }, false, null,
    );
  });
});

describe("truthful profile delivery results", () => {
  function failedProfile(status: "failed" | "rejected" = "failed") {
    return {
      id: "profile-event",
      kind: "profile" as const,
      title: "Broker profile",
      status,
      error: status === "failed" ? "Relay disconnected; delivery uncertain" : "Profile refused by relay",
      eventId: "profile-event",
    };
  }
  async function onboarding() {
    data.onboarded = false;
    data.termsAccepted = false;
    await open();
    expect(wrapper.find('.workflow-setup [aria-current="step"]').text()).toContain("Public profile");
    await wrapper.find(".wizard-card form").trigger("submit");
    for (const input of wrapper.findAll('.terms input[type="checkbox"]'))
      await input.setValue(true);
  }
  it("keeps failed signup delivery visible and retries its exact ID before advancing", async () => {
    vi.mocked(api.saveProfile).mockImplementation(async () => {
      data.deliveries = [failedProfile()];
      return clone(data);
    });
    vi.mocked(api.retry).mockImplementation(async () => {
      data.deliveries[0]!.status = "accepted";
      data.deliveries[0]!.error = null;
      data.onboarded = true;
      data.termsAccepted = true;
      return clone(data);
    });
    await onboarding();
    await button("Publish brokerage profile").trigger("click");
    await flushPromises();
    expect(wrapper.find(".inline-warning").text()).toContain("Relay disconnected");
    expect(button("Publish brokerage profile").attributes("disabled")).toBeDefined();
    expect(wrapper.find(".connect-card").exists()).toBe(false);
    await button("Retry approved profile").trigger("click");
    await flushPromises();
    expect(api.retry).toHaveBeenCalledExactlyOnceWith(["profile-event"]);
    expect(api.saveProfile).toHaveBeenCalledOnce();
    expect(wrapper.find('.workflow-steps [aria-current="step"]').text()).toContain("Connect");
    expect(wrapper.find(".connect-card").exists()).toBe(true);
  });
  it("shows a rejected signup reason without automatically retrying or claiming success", async () => {
    vi.mocked(api.saveProfile).mockImplementation(async () => {
      data.deliveries = [failedProfile("rejected")];
      return clone(data);
    });
    await onboarding();
    await button("Publish brokerage profile").trigger("click");
    await flushPromises();
    expect(wrapper.find(".inline-warning").text()).toContain("Profile refused by relay");
    expect(wrapper.find(".inline-warning").text()).toContain("Review the reason");
    expect(wrapper.find(".inline-warning button").exists()).toBe(false);
    expect(button("Publish brokerage profile").attributes("disabled")).toBeUndefined();
    expect(wrapper.find(".connect-card").exists()).toBe(false);
    expect(api.retry).not.toHaveBeenCalled();
  });
  it("keeps the profile editor open when IPC succeeds but its delivery fails", async () => {
    vi.mocked(api.saveProfile).mockImplementation(async () => {
      data.deliveries = [failedProfile()];
      return clone(data);
    });
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await wrapper.find('.modal form').trigger("submit");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').text()).toContain("Relay disconnected");
    expect(button("Publish updated profile").attributes("disabled")).toBeDefined();
    expect(button("Retry approved profile").exists()).toBe(true);
  });
  it("keeps a relay rejection visible when retrying from the profile editor", async () => {
    data.deliveries = [failedProfile()];
    vi.mocked(api.retry).mockImplementation(async () => {
      data.deliveries = [failedProfile("rejected")];
      return clone(data);
    });
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await button("Retry approved profile").trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').text()).toContain("Profile refused by relay");
    expect(wrapper.find('.modal .inline-warning button').exists()).toBe(false);
  });
  it("preserves further form edits after delivering the previously approved profile", async () => {
    data.deliveries = [failedProfile()];
    vi.mocked(api.retry).mockImplementation(async () => {
      data.deliveries[0]!.status = "accepted";
      data.deliveries[0]!.error = null;
      return clone(data);
    });
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    const name = wrapper.find('.modal input[name="name"]');
    await name.setValue("Further unpublished edits");
    await button("Retry approved profile").trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect((wrapper.find('.modal input[name="name"]').element as HTMLInputElement).value).toBe("Further unpublished edits");
    expect(wrapper.find('.modal [role="status"]').text()).toContain("Further edits still need your approval");
    expect(api.saveProfile).not.toHaveBeenCalled();
  });
  it("shows connection errors inside the profile dialog without losing its form", async () => {
    vi.mocked(api.saveProfile).mockRejectedValue(new Error("Relay WebSocket connection failed"));
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await wrapper.find('.modal form').trigger("submit");
    await flushPromises();
    expect(wrapper.find('.modal [role="alert"]').text()).toContain("Relay WebSocket connection failed");
    expect(wrapper.find('.modal form').exists()).toBe(true);
  });
  it("does not let historical rejections hide a newly accepted profile", async () => {
    data.deliveries = [failedProfile("rejected")];
    vi.mocked(api.saveProfile).mockImplementation(async () => {
      data.deliveries.unshift({ ...failedProfile(), id: "accepted-profile", status: "accepted", error: null });
      return clone(data);
    });
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await wrapper.find('.modal form').trigger("submit");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
  });
  it("does not show an old rejection after a successful metadata-matching no-op save", async () => {
    data.deliveries = [failedProfile("rejected")];
    vi.mocked(api.saveProfile).mockImplementation(async () => clone(data));
    await open();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await wrapper.find('.modal form').trigger("submit");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    expect(wrapper.find('.modal .inline-warning').exists()).toBe(false);
    expect(wrapper.find('.delivery-results').text()).toContain("Profile refused by relay");
  });
});
