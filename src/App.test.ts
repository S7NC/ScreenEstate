import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import App from "./App.vue";
import PublishActivity from "./PublishActivity.vue";
import IdentityHandoff from "./IdentityHandoff.vue";
import ListingImport from "./ListingImport.vue";
import * as api from "./api";
import * as localAi from "./local-ai-api";
import { translate } from "./i18n";
import { profileSetupCopy } from "./profile-setup-copy";
import { identityHandoffCopy } from "./identity-handoff-copy";
import {
  defaultSettings,
  type AppState,
  type Listing,
  type Language,
  type PublishProgress,
  type PublishResponse,
  type ScanProgress,
} from "./types";

vi.mock("./api", () => ({
  __v_isRef: false,
  available: vi.fn(),
  checkForUpdates: vi.fn(),
  state: vi.fn(),
  createIdentity: vi.fn(),
  revealIdentity: vi.fn(),
  abandonPendingIdentity: vi.fn(),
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
  onPublishProgress: vi.fn(),
  retry: vi.fn(),
  cancelProfileUpload: vi.fn(),
  logout: vi.fn(),
  openExternal: vi.fn(),
}));
vi.mock("./local-ai-api", () => ({
  available: () => true,
  status: vi.fn(),
  onProgress: vi.fn(),
  setEnabled: vi.fn(),
  download: vi.fn(),
  cancelDownload: vi.fn(),
  remove: vi.fn(),
}));
const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value));
function publishSummary(
  batchId: string,
  outcomes: PublishProgress["outcomes"],
  values: Partial<PublishProgress> = {},
): PublishProgress {
  const count = (status: PublishProgress["outcomes"][number]["status"]) =>
    outcomes.filter((outcome) => outcome.status === status).length;
  return {
    batchId,
    phase: "complete",
    total: outcomes.length,
    processed: outcomes.filter((outcome) => !["held", "not-attempted"].includes(outcome.status)).length,
    accepted: count("accepted"),
    pendingImages: count("pending-images"),
    failed: count("failed"),
    rejected: count("rejected"),
    held: count("held"),
    notAttempted: count("not-attempted"),
    currentTitle: null,
    message: "",
    outcomes,
    ...values,
  };
}
function acceptedPublication(
  approved: { id: string; revision: string }[],
  batchId: string,
): PublishResponse {
  const outcomes = approved.map(({ id }) => ({
    id,
    title: data.changes.find((change) => change.id === id)!.title,
    status: "accepted" as const,
    eventId: `event-${id}`,
    error: null,
  }));
  data.changes = data.changes.filter((change) => !approved.some(({ id }) => id === change.id));
  data.deliveries.push(...outcomes.map((outcome) => ({ ...outcome, kind: "listing" as const })));
  return { state: clone(data), summary: publishSummary(batchId, outcomes) };
}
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
    previewErrors: {},
  };
}
let data: AppState;
let wrapper: VueWrapper;
const button = (
  text: string,
  scope: VueWrapper | ReturnType<VueWrapper["find"]> = wrapper,
) => scope.findAll("button").find((b) => b.text() === text)!;
const card = (id: string) => wrapper.find(`[data-listing-id="${id}"]`);
async function open(attachTo?: HTMLElement) {
  wrapper = mount(App, { attachTo });
  await flushPromises();
}
async function check(id: string, value = true) {
  await card(id).find('input[type="checkbox"]').setValue(value);
}
async function review() {
  await button(
    `Review selected (${wrapper.findAll(".listing-card.selected").length})`,
  ).trigger("click");
  expect(wrapper.find('[role="dialog"] h2').text()).toBe("Your changes. Your decision.");
  expect(wrapper.find(".workflow-steps").exists()).toBe(false);
}
async function profilePictureStep() {
  for (const name of ["name", "business", "website"]) {
    expect(wrapper.find(`.profile-setup input[name="${name}"]`).exists()).toBe(true);
    await wrapper.find(".profile-setup").trigger("submit");
  }
  expect(wrapper.find(".profile-setup-counter").text()).toBe("Profile 4 of 4");
}
function handoffButton(key: Parameters<typeof identityHandoffCopy>[1]) {
  return wrapper.findComponent(IdentityHandoff).findAll("button").find((item) =>
    item.text().replace(/\u2192$/, "").trim() === identityHandoffCopy("en", key))!;
}
async function publicProfileReview() {
  expect(wrapper.find(".identity-handoff h2").text()).toBe(identityHandoffCopy("en", "heading"));
  await handoffButton("continue").trigger("click");
  expect(wrapper.find(".account-heading h2").text()).toBe(translate("en", "keyTitle"));
}
async function beginScan() {
  await button("Sync website").trigger("click");
  const dialog = wrapper.find('[role="dialog"].import-modal');
  expect(dialog.find("h2").text()).toBe("Import your listings");
  expect(wrapper.find(".workflow-steps").exists()).toBe(false);
  expect(dialog.findAll('input[type="checkbox"]')).toHaveLength(1);
  expect(dialog.find("details.import-source").attributes("open")).toBeUndefined();
  expect(dialog.find('details.import-source input[name="source-url"]').exists()).toBe(true);
  expect(dialog.find('button[type="submit"]').text()).toBe("Start import");
  await dialog.find('input[name="consent"]').setValue(true);
  await dialog.find("form.listing-import-form").trigger("submit");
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
  vi.mocked(api.available).mockReturnValue(true);
  vi.mocked(api.state).mockImplementation(async () => clone(data));
  vi.mocked(api.createIdentity).mockImplementation(async () => {
    data.identity = { publicKey: "c".repeat(64), npub: "npub-new-fixture", locked: false, keyExported: false };
    return clone(data);
  });
  vi.mocked(api.load).mockImplementation(async () => clone(data));
  vi.mocked(api.loadPreviews).mockImplementation(async () => clone(data));
  vi.mocked(api.onScanProgress).mockResolvedValue(() => {});
  vi.mocked(api.onPublishProgress).mockResolvedValue(() => {});
  vi.mocked(localAi.status).mockResolvedValue({
    enabled: false, runtimeAvailable: true, modelReady: false, downloading: false,
    downloadedBytes: 0, totalBytes: 0, modelName: "Fixture local model",
  });
  vi.mocked(localAi.onProgress).mockResolvedValue(() => {});
  vi.mocked(localAi.cancelDownload).mockResolvedValue({
    enabled: false, runtimeAvailable: true, modelReady: false, downloading: false,
    downloadedBytes: 0, totalBytes: 0, modelName: "Fixture local model",
  });
  vi.mocked(api.publish).mockImplementation(async (approved, batchId) => acceptedPublication(approved, batchId));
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
    "suggests %s on first use without saving until Get started", async (locale, expected) => {
      freshAccount();
      data.languageChosen = false;
      data.settings.language = "nl";
      vi.spyOn(navigator, "languages", "get").mockReturnValue([locale!]);
      vi.spyOn(navigator, "language", "get").mockReturnValue(locale!);
      await open();
      expect(wrapper.find(".topbar .language-picker").isVisible()).toBe(true);
      expect((wrapper.find(".language-picker").element as HTMLSelectElement).value).toBe(expected);
      expect(wrapper.findAll("select")).toHaveLength(1);
      expect(wrapper.findAll(".language-picker option").map((option) => option.text()))
        .toEqual(["English", "Nederlands", "Français", "Deutsch"]);
      expect(wrapper.find(".welcome-language").exists()).toBe(false);
      expect(wrapper.find(".welcome-actions button").text()).toBe(translate(expected as Language, "getStarted"));
      expect(document.documentElement.lang).toBe(expected);
      expect(api.saveSettings).not.toHaveBeenCalled();
      expect(api.createIdentity).not.toHaveBeenCalled();
      await wrapper.find(".welcome-actions button").trigger("click");
      await flushPromises();
      expect(api.saveSettings).toHaveBeenCalledExactlyOnceWith({ ...data.settings, language: expected });
      expect(data.languageChosen).toBe(true);
      expect(api.createIdentity).toHaveBeenCalledOnce();
      expect(vi.mocked(api.saveSettings).mock.invocationCallOrder[0])
        .toBeLessThan(vi.mocked(api.createIdentity).mock.invocationCallOrder[0]!);
    },
  );
  it("keeps saved Dutch even when device preferences suggest French", async () => {
    freshAccount();
    data.languageChosen = true;
    data.settings.language = "nl";
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr-BE"]);
    await open();
    expect(wrapper.find(".welcome-screen h1").text()).toBe("Welkom!");
    expect((wrapper.find(".language-picker").element as HTMLSelectElement).value).toBe("nl");
    expect(api.saveSettings).not.toHaveBeenCalled();
  });
  it("allows a suggested language to be overridden and keeps that choice after a save failure", async () => {
    freshAccount();
    data.languageChosen = false;
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr-BE"]);
    vi.mocked(api.saveSettings).mockRejectedValueOnce(new Error("Offline"));
    await open();
    await wrapper.find(".language-picker").setValue("de");
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect((wrapper.find(".language-picker").element as HTMLSelectElement).value).toBe("de");
    expect(data.languageChosen).toBe(false);
    expect(api.createIdentity).not.toHaveBeenCalled();
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(data.settings.language).toBe("de");
    expect(data.languageChosen).toBe(true);
  });
  it("persists the selected language before creating an identity and opening profile setup", async () => {
    freshAccount();
    let finish!: (state: AppState) => void;
    vi.mocked(api.saveSettings).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    expect(wrapper.find(".welcome-screen h1").text()).toBe("Welcome!");
    expect(wrapper.find(".topbar .language-picker").isVisible()).toBe(true);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".welcome-language").exists()).toBe(false);
    expect(wrapper.findAll("select")).toHaveLength(1);
    expect(wrapper.findAll(".language-picker option").map((option) => option.text()))
      .toEqual(["English", "Nederlands", "Français", "Deutsch"]);
    await wrapper.find(".language-picker").setValue("fr");
    expect(wrapper.find(".welcome-screen h1").text()).toBe("Bienvenue !");
    await wrapper.find(".welcome-actions button").trigger("click");
    expect(api.saveSettings).toHaveBeenCalledExactlyOnceWith({ ...data.settings, language: "fr" });
    expect(wrapper.find(".welcome-screen").exists()).toBe(true);
    expect(wrapper.find(".topbar .language-picker").isVisible()).toBe(true);
    expect(wrapper.find(".language-picker").attributes("disabled")).toBeDefined();
    expect(wrapper.find(".welcome-actions button").attributes("disabled")).toBeDefined();
    expect(wrapper.find("button.header-login").attributes("disabled")).toBeDefined();
    expect(api.createIdentity).not.toHaveBeenCalled();
    await wrapper.find(".welcome-actions button").trigger("click");
    await wrapper.find("button.header-login").trigger("click");
    expect(api.saveSettings).toHaveBeenCalledOnce();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    data.settings.language = "fr";
    data.languageChosen = true;
    finish(clone(data));
    await flushPromises();
    expect(wrapper.find(".welcome-screen").exists()).toBe(false);
    expect(wrapper.find(".profile-setup h2").text()).toBe(profileSetupCopy("fr", "nameHeading"));
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".profile-setup").exists()).toBe(true);
    expect(api.createIdentity).toHaveBeenCalledOnce();
    expect(vi.mocked(api.saveSettings).mock.invocationCallOrder[0])
      .toBeLessThan(vi.mocked(api.createIdentity).mock.invocationCallOrder[0]!);
    expect(data.identity).toMatchObject({ publicKey: "c".repeat(64), keyExported: false });
    expect(data.termsAccepted).toBe(false);
    expect(data.onboarded).toBe(false);
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
  });

  it("stays on welcome with the chosen language when persistence fails and allows retry", async () => {
    freshAccount();
    vi.mocked(api.saveSettings).mockRejectedValueOnce(new Error("Settings could not be saved"));
    await open();
    await wrapper.find(".language-picker").setValue("de");
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="alert"]').text()).toContain("Settings could not be saved");
    expect(wrapper.find(".welcome-screen h1").text()).toBe("Willkommen!");
    expect((wrapper.find(".language-picker").element as HTMLSelectElement).value).toBe("de");
    expect(wrapper.find(".wizard-card").exists()).toBe(false);
    expect(data.identity.publicKey).toBeNull();
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.login).not.toHaveBeenCalled();
    expect(wrapper.find(".welcome-actions button").attributes("disabled")).toBeUndefined();
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(api.saveSettings).toHaveBeenCalledTimes(2);
    expect(data.settings.language).toBe("de");
    expect(wrapper.find(".profile-setup h2").text()).toBe(profileSetupCopy("de", "nameHeading"));
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(api.createIdentity).toHaveBeenCalledOnce();
    expect(vi.mocked(api.saveSettings).mock.invocationCallOrder[1])
      .toBeLessThan(vi.mocked(api.createIdentity).mock.invocationCallOrder[0]!);
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("creates locally, requires a native backup, and accepts terms only on explicit public profile approval", async () => {
    freshAccount();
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
    expect(wrapper.find(".welcome-actions button").text()).toBe("Get started");
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(wrapper.find(".profile-setup-counter").text()).toBe("Profile 1 of 4");
    expect(wrapper.find(".profile-setup-progress").exists()).toBe(false);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".segmented").exists()).toBe(false);
    expect(wrapper.find(".new-key-panel").exists()).toBe(false);
    expect(wrapper.find('textarea[name="secret"]').exists()).toBe(false);
    expect(wrapper.find("button.header-login").exists()).toBe(false);
    expect(api.login).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.saveSettings).toHaveBeenCalledOnce();
    expect(api.createIdentity).toHaveBeenCalledOnce();
    expect(data.termsAccepted).toBe(false);
    expect(data.identity.keyExported).toBe(false);
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(wrapper.find(".profile-setup h2").text()).toBe("Start with your name.");
    for (const name of ["name", "business"]) {
      const input = wrapper.find(`input[name="${name}"]`);
      expect(input.attributes("required")).toBeDefined();
      expect((input.element as HTMLInputElement).checkValidity()).toBe(false);
      await input.setValue(name === "name" ? "Fixture broker" : "Fixture agency");
      expect((input.element as HTMLInputElement).checkValidity()).toBe(true);
      await wrapper.find(".profile-setup").trigger("submit");
    }
    expect(wrapper.find('.profile-setup input[name="website"]').attributes("required")).toBeDefined();
    await wrapper.find(".profile-setup").trigger("submit");
    expect(wrapper.find('.profile-setup input[name="website"]').attributes("aria-invalid")).toBe("true");
    expect(wrapper.find(".terms").exists()).toBe(false);
    await wrapper.find('input[name="website"]').setValue("agency.be");
    await wrapper.find(".profile-setup").trigger("submit");
    expect(wrapper.find(".profile-setup-counter").text()).toBe("Profile 4 of 4");
    expect(wrapper.find('input[name="phone"]').exists()).toBe(false);
    expect(api.saveProfile).not.toHaveBeenCalled();
    await button("Skip image").trigger("click");
    expect(wrapper.find(".identity-handoff h2").text()).toBe(identityHandoffCopy("en", "heading"));
    expect(wrapper.find(".profile-setup").exists()).toBe(false);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".terms").exists()).toBe(false);
    expect(wrapper.find(".account-heading").exists()).toBe(false);
    expect(identityHandoffCopy("en", "continue")).toBe("Continue to public review");
    expect(handoffButton("continue").attributes("disabled")).toBeDefined();
    await handoffButton("continue").trigger("click");
    expect(wrapper.find(".account-heading").exists()).toBe(false);
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.revealIdentity).not.toHaveBeenCalled();
    await handoffButton("backup").trigger("click");
    await flushPromises();
    expect(api.exportKey).toHaveBeenCalledOnce();
    expect(api.state).toHaveBeenCalledTimes(2);
    expect(handoffButton("continue").attributes("disabled")).toBeUndefined();
    expect(wrapper.find(".account-heading").exists()).toBe(false);
    await publicProfileReview();
    expect(wrapper.find(".identity-handoff").exists()).toBe(false);
    expect(wrapper.findAll('.terms input[type="checkbox"]')).toHaveLength(0);
    expect(wrapper.findAll(".terms p").map((statement) => statement.text())).toEqual([
      translate("en", "termsAsIs"), translate("en", "termsOwnership"), translate("en", "termsCc0"),
    ]);
    expect(wrapper.find(".profile-approval-summary").text()).toContain("Fixture broker");
    expect(wrapper.find(".profile-approval-summary").text()).toContain("Fixture agency");
    expect(wrapper.find(".profile-approval-summary").text()).toContain("https://agency.be");
    expect(wrapper.find(".profile-approval-summary").text()).toContain(data.identity.npub);
    const approve = button("Accept terms & publish profile");
    expect(approve.attributes("disabled")).toBeUndefined();
    expect(data.termsAccepted).toBe(false);
    expect(data.onboarded).toBe(false);
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    await approve.trigger("click");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith({
      name: "Fixture broker", businessName: "Fixture agency", website: "https://agency.be", phone: "", picture: null,
    }, true, null);
    expect(wrapper.find(".import-screen > .connect-card h2").text()).toBe("Import your listings");
    expect(api.scan).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("keeps creation failures on welcome and creates a single identity on explicit retry", async () => {
    freshAccount();
    vi.mocked(api.createIdentity).mockRejectedValueOnce(new Error("Identity could not be created"));
    await open();
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(api.saveSettings).toHaveBeenCalledOnce();
    expect(api.createIdentity).toHaveBeenCalledOnce();
    expect(data.identity.publicKey).toBeNull();
    expect(wrapper.find(".welcome-screen").exists()).toBe(true);
    expect(wrapper.find('[role="alert"]').text()).toContain("Identity could not be created");
    expect(wrapper.find(".profile-setup").exists()).toBe(false);
    expect(wrapper.find(".welcome-actions button").text()).toBe("Get started");
    expect(wrapper.find(".welcome-actions button").attributes("disabled")).toBeUndefined();
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(api.saveSettings).toHaveBeenCalledTimes(2);
    expect(api.createIdentity).toHaveBeenCalledTimes(2);
    expect(vi.mocked(api.saveSettings).mock.invocationCallOrder[1])
      .toBeLessThan(vi.mocked(api.createIdentity).mock.invocationCallOrder[1]!);
    expect(wrapper.find(".profile-setup").exists()).toBe(true);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(data.identity.keyExported).toBe(false);
    expect(data.termsAccepted).toBe(false);
    expect(api.login).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it.each([false, true])("retries failed initialization before starting, preserving an existing key: %s", async (existing) => {
    if (!existing) freshAccount();
    else data.onboarded = false;
    data.settings.language = "nl";
    data.settings.profileRelayUrl = "wss://profiles.example.org";
    const savedSettings = clone(data.settings);
    vi.mocked(api.state).mockRejectedValueOnce(new Error("State unavailable"))
      .mockRejectedValueOnce(new Error("State still unavailable"));
    await open();
    expect(api.state).toHaveBeenCalledTimes(2);
    expect(wrapper.find('[role="alert"]').text()).toContain("State unavailable");
    expect(wrapper.find(".welcome-actions button").attributes("disabled")).toBeUndefined();
    expect(api.createIdentity).not.toHaveBeenCalled();
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(api.state).toHaveBeenCalledTimes(3);
    expect(api.saveSettings).toHaveBeenCalledExactlyOnceWith(savedSettings);
    expect((wrapper.find(".language-picker").element as HTMLSelectElement).value).toBe("nl");
    expect(wrapper.find(".profile-setup").exists()).toBe(true);
    expect(api.createIdentity).toHaveBeenCalledTimes(existing ? 0 : 1);
    if (existing) expect((wrapper.find('input[name="name"]').element as HTMLInputElement).value).toBe("Broker");
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("preserves an explicit language choice while retrying initialization", async () => {
    freshAccount();
    data.settings.language = "nl";
    vi.mocked(api.state).mockRejectedValueOnce(new Error("State unavailable"))
      .mockRejectedValueOnce(new Error("State still unavailable"));
    await open();
    await wrapper.find(".language-picker").setValue("fr");
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(api.saveSettings).toHaveBeenCalledExactlyOnceWith({ ...data.settings, language: "fr" });
    expect((wrapper.find(".language-picker").element as HTMLSelectElement).value).toBe("fr");
    expect(api.createIdentity).toHaveBeenCalledOnce();
  });

  it("returns from the first profile field to welcome and repeatedly resumes the same draft and identity", async () => {
    freshAccount();
    await open();
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    const identity = clone(data.identity);
    const fields = [["name", "Draft broker"], ["business", "Draft agency"], ["website", "https://draft.agency.be"]];
    for (const [name, value] of fields) {
      await wrapper.find(`.profile-setup input[name="${name}"]`).setValue(value);
      await wrapper.find(".profile-setup").trigger("submit");
    }
    for (let i = 0; i < 4; i++) await wrapper.find(".profile-setup-back").trigger("click");
    expect(wrapper.find(".welcome-screen").exists()).toBe(true);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".topbar .language-picker").isVisible()).toBe(true);
    expect(wrapper.find("button.header-login").exists()).toBe(false);
    expect(wrapper.find(".welcome-actions button").text()).toBe("Continue");
    expect(data.identity).toEqual(identity);
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect(wrapper.find(".profile-setup h2").text()).toBe("Start with your name.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    for (const [name, value] of fields) {
      expect((wrapper.find(`.profile-setup input[name="${name}"]`).element as HTMLInputElement).value).toBe(value);
      await wrapper.find(".profile-setup").trigger("submit");
    }
    for (let i = 0; i < 4; i++) await wrapper.find(".profile-setup-back").trigger("click");
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    expect((wrapper.find('.profile-setup input[name="name"]').element as HTMLInputElement).value).toBe("Draft broker");
    expect(api.saveSettings).toHaveBeenCalledTimes(3);
    expect(api.createIdentity).toHaveBeenCalledOnce();
    expect(data.identity).toEqual(identity);
    expect(api.login).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(data.termsAccepted).toBe(false);
  });

  it("keeps the header language selector visible and login disabled while initial state loads", async () => {
    freshAccount();
    let finish!: (state: AppState) => void;
    vi.mocked(api.state).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    await open();
    expect(wrapper.find(".welcome-screen").exists()).toBe(true);
    expect(wrapper.find(".topbar .language-picker").isVisible()).toBe(true);
    expect(wrapper.findAll("select")).toHaveLength(1);
    expect(wrapper.find(".welcome-language").exists()).toBe(false);
    expect(wrapper.find("button.header-login").attributes("disabled")).toBeDefined();
    await wrapper.find("button.header-login").trigger("click");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    finish(clone(data));
    await flushPromises();
    expect(wrapper.find(".topbar .language-picker").isVisible()).toBe(true);
    expect(wrapper.find("button.header-login").attributes("disabled")).toBeUndefined();
    expect(api.saveSettings).not.toHaveBeenCalled();
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.login).not.toHaveBeenCalled();
  });

  it("disables login and Get started when the native API is unavailable", async () => {
    freshAccount();
    vi.mocked(api.available).mockReturnValue(false);
    await open();
    expect(wrapper.find(".topbar .language-picker").isVisible()).toBe(true);
    expect(wrapper.find("button.header-login").text()).toBe("Log in");
    expect(wrapper.find("button.header-login").attributes("disabled")).toBeDefined();
    expect(wrapper.find(".welcome-actions button").attributes("disabled")).toBeDefined();
    await wrapper.find("button.header-login").trigger("click");
    await wrapper.find(".welcome-actions button").trigger("click");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(api.saveSettings).not.toHaveBeenCalled();
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.login).not.toHaveBeenCalled();
  });

  it.each(["en", "nl", "fr", "de"] as const)("opens login from the localized %s header without saving or creating anything", async (language) => {
    freshAccount();
    await open();
    await wrapper.find(".language-picker").setValue(language);
    const before = clone(data);
    expect(wrapper.find("button.header-login").text()).toBe(translate(language, "login"));
    expect(wrapper.find(".welcome-actions button").text()).toBe(translate(language, "getStarted"));
    await wrapper.find("button.header-login").trigger("click");
    const dialog = wrapper.find('[role="dialog"]');
    expect(dialog.exists()).toBe(true);
    if (language === "en") expect(dialog.find("h2").text()).toBe("Use an existing identity key");
    expect(dialog.find('textarea[name="secret"]').attributes("required")).toBeDefined();
    expect(dialog.find('input[name="passphrase"]').attributes("type")).toBe("password");
    expect(dialog.find('input[name="passphrase"]').attributes("required")).toBeUndefined();
    expect(button(translate(language, "login"), dialog).exists()).toBe(true);
    expect(wrapper.find(".welcome-screen").exists()).toBe(true);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".segmented").exists()).toBe(false);
    expect(wrapper.find(".new-key-panel").exists()).toBe(false);
    expect(api.saveSettings).not.toHaveBeenCalled();
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.login).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(data).toEqual(before);
  });

  it.each(["Close", "Cancel", "Escape"])("clears both login fields on %s without effects", async (dismiss) => {
    freshAccount();
    await open();
    await wrapper.find("button.header-login").trigger("click");
    const dialog = wrapper.find('[role="dialog"]');
    await dialog.find('textarea[name="secret"]').setValue("fixture-secret-not-a-real-key");
    await dialog.find('input[name="passphrase"]').setValue("fixture-passphrase");
    if (dismiss === "Escape") document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    else if (dismiss === "Close") await dialog.find('button[aria-label="Close"]').trigger("click");
    else await button("Cancel", dialog).trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    await wrapper.find("button.header-login").trigger("click");
    expect((wrapper.find('textarea[name="secret"]').element as HTMLTextAreaElement).value).toBe("");
    expect((wrapper.find('input[name="passphrase"]').element as HTMLInputElement).value).toBe("");
    expect(api.saveSettings).not.toHaveBeenCalled();
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.login).not.toHaveBeenCalled();
  });

  it("clears submitted login fields and persists the selected language before calling login", async () => {
    freshAccount();
    let finish!: (state: AppState) => void;
    vi.mocked(api.saveSettings).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    vi.mocked(api.login).mockImplementation(async () => {
      data.identity = { publicKey: "b".repeat(64), npub: "npub-existing-fixture", locked: false, keyExported: true };
      return clone(data);
    });
    await open();
    await wrapper.find(".language-picker").setValue("fr");
    await wrapper.find("button.header-login").trigger("click");
    await wrapper.find('textarea[name="secret"]').setValue("fixture-secret-not-a-real-key");
    await wrapper.find('input[name="passphrase"]').setValue("fixture-passphrase");
    expect(api.login).not.toHaveBeenCalled();
    await wrapper.find('[role="dialog"] form').trigger("submit");
    expect(api.saveSettings).toHaveBeenCalledExactlyOnceWith({ ...data.settings, language: "fr" });
    expect(api.login).not.toHaveBeenCalled();
    expect((wrapper.find('textarea[name="secret"]').element as HTMLTextAreaElement).value).toBe("");
    expect((wrapper.find('input[name="passphrase"]').element as HTMLInputElement).value).toBe("");
    expect(button(translate("fr", "login"), wrapper.find('[role="dialog"]')).attributes("disabled")).toBeDefined();
    data.settings.language = "fr";
    data.languageChosen = true;
    finish(clone(data));
    await flushPromises();
    expect(api.login).toHaveBeenCalledExactlyOnceWith("fixture-secret-not-a-real-key", "fixture-passphrase");
    expect(vi.mocked(api.saveSettings).mock.invocationCallOrder[0])
      .toBeLessThan(vi.mocked(api.login).mock.invocationCallOrder[0]!);
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(wrapper.find(".welcome-screen").exists()).toBe(false);
    expect(wrapper.find(".profile-setup").exists()).toBe(true);
    expect(wrapper.find(".profile-setup h2").text()).toBe(profileSetupCopy("fr", "nameHeading"));
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect((wrapper.find(".language-picker").element as HTMLSelectElement).value).toBe("fr");
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it.each(["settings", "login"] as const)("keeps %s failures inline in login, clears secrets and permits an explicit retry", async (failure) => {
    freshAccount();
    vi.mocked(api.login).mockImplementation(async () => {
      data.identity = { publicKey: "b".repeat(64), npub: "npub-existing-fixture", locked: false, keyExported: true };
      return clone(data);
    });
    if (failure === "settings") vi.mocked(api.saveSettings).mockRejectedValueOnce(new Error("Settings unavailable"));
    else vi.mocked(api.login).mockRejectedValueOnce(new Error("Identity login failed"));
    await open();
    await wrapper.find("button.header-login").trigger("click");
    const dialog = wrapper.find('[role="dialog"]');
    await dialog.find('textarea[name="secret"]').setValue("fixture-secret-not-a-real-key");
    await dialog.find('input[name="passphrase"]').setValue("fixture-passphrase");
    await dialog.find("form").trigger("submit");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect(dialog.find('[role="alert"]').text()).toContain(failure === "settings" ? "Settings unavailable" : "Identity login failed");
    expect((dialog.find('textarea[name="secret"]').element as HTMLTextAreaElement).value).toBe("");
    expect((dialog.find('input[name="passphrase"]').element as HTMLInputElement).value).toBe("");
    expect(button("Log in", dialog).attributes("disabled")).toBeUndefined();
    if (failure === "settings") expect(api.login).not.toHaveBeenCalled();
    else expect(api.login).toHaveBeenCalledExactlyOnceWith("fixture-secret-not-a-real-key", "fixture-passphrase");
    expect(data.identity.publicKey).toBeNull();
    await dialog.find('textarea[name="secret"]').setValue("fixture-retry-secret");
    await dialog.find("form").trigger("submit");
    await flushPromises();
    expect(api.saveSettings).toHaveBeenCalledTimes(2);
    expect(api.login).toHaveBeenCalledTimes(failure === "settings" ? 1 : 2);
    expect(api.login).toHaveBeenLastCalledWith("fixture-retry-secret", "");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper.find(".profile-setup").exists()).toBe(true);
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it.each([
    { label: "completed account", onboarded: true, termsAccepted: true, pending: null, target: "listings" },
    { label: "unfinished profile", onboarded: false, termsAccepted: false, pending: null, target: "profile" },
    { label: "missing terms", onboarded: true, termsAccepted: false, pending: null, target: "profile" },
    { label: "accepted terms without pending delivery", onboarded: false, termsAccepted: true, pending: null, target: "profile" },
    { label: "pending profile delivery", onboarded: false, termsAccepted: true, pending: "pending-images" as const, target: "review" },
    { label: "failed profile delivery", onboarded: false, termsAccepted: true, pending: "failed" as const, target: "review" },
    { label: "rejected profile delivery", onboarded: false, termsAccepted: true, pending: "rejected" as const, target: "review" },
    { label: "pending delivery without terms", onboarded: false, termsAccepted: false, pending: "pending-images" as const, target: "profile" },
  ])("routes a submitted login for $label to $target without automatic publication", async ({ onboarded, termsAccepted, pending, target }) => {
    const account = fixture();
    account.identity = { publicKey: "b".repeat(64), npub: "npub-existing-fixture", locked: false, keyExported: true };
    account.onboarded = onboarded;
    account.termsAccepted = termsAccepted;
    if (pending) account.deliveries = [{ id: "pending-profile", kind: "profile", title: "Broker profile", status: pending, eventId: "pending-profile", error: "Approved profile needs attention" }];
    freshAccount();
    vi.mocked(api.login).mockImplementation(async () => { data = clone(account); return clone(data); });
    await open();
    await wrapper.find("button.header-login").trigger("click");
    await wrapper.find('textarea[name="secret"]').setValue("fixture-secret-not-a-real-key");
    await wrapper.find('[role="dialog"] form').trigger("submit");
    await flushPromises();
    expect(api.saveSettings).toHaveBeenCalledExactlyOnceWith(account.settings);
    expect(api.login).toHaveBeenCalledExactlyOnceWith("fixture-secret-not-a-real-key", "");
    expect(vi.mocked(api.saveSettings).mock.invocationCallOrder[0])
      .toBeLessThan(vi.mocked(api.login).mock.invocationCallOrder[0]!);
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(wrapper.find("button.header-login").exists()).toBe(false);
    expect(wrapper.find(".welcome-screen").exists()).toBe(false);
    expect(wrapper.find(".portfolio").exists()).toBe(target === "listings");
    expect(wrapper.find(".profile-setup").exists()).toBe(target === "profile");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    if (target === "listings") expect(wrapper.find(".portfolio-heading h1").text()).toBe("Your listings.");
    else {
      expect(wrapper.find(target === "review" ? ".account-heading h2" : ".profile-setup h2").text())
        .toBe(target === "review" ? translate("en", "keyTitle") : "Start with your name.");
      if (target === "profile") expect((wrapper.find('input[name="name"]').element as HTMLInputElement).value).toBe("Broker");
      else expect(wrapper.find(".inline-warning").text()).toContain("Approved profile needs attention");
    }
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.retry).not.toHaveBeenCalled();
    expect(api.scan).not.toHaveBeenCalled();
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(wrapper.find(".identity-handoff").exists()).toBe(false);
    expect(data.termsAccepted).toBe(termsAccepted);
  });

  it.each([false, true])("reconciles an activated identity after login response failure, completed: %s", async (completed) => {
    const identity = fixture();
    identity.onboarded = completed;
    identity.termsAccepted = completed;
    freshAccount();
    vi.mocked(api.login).mockImplementation(async () => {
      data = clone(identity);
      throw new Error("Login response unavailable");
    });
    await open();
    await wrapper.find("button.header-login").trigger("click");
    await wrapper.find('textarea[name="secret"]').setValue("fixture-secret-not-a-real-key");
    await wrapper.find('[role="dialog"] form').trigger("submit");
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(wrapper.find("button.header-login").exists()).toBe(false);
    expect(wrapper.find('[role="alert"]').text()).toContain("Login response unavailable");
    expect(wrapper.find(".portfolio").exists()).toBe(completed);
    if (!completed) expect((wrapper.find('input[name="name"]').element as HTMLInputElement).value).toBe("Broker");
    expect(api.login).toHaveBeenCalledOnce();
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
    expect(wrapper.find("button.header-login").exists()).toBe(false);
    expect(wrapper.find(".portfolio-heading h1").text()).toBe("Your listings.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".verification-badge").text()).toBe("NIP-05: Skipped / not verified");
    expect(api.saveSettings).not.toHaveBeenCalled();
  });

  it("resumes an unfinished brokerage profile without showing welcome or creating another identity", async () => {
    data.onboarded = false;
    await open();
    expect(wrapper.find(".welcome-screen").exists()).toBe(false);
    expect(wrapper.find(".profile-setup h2").text()).toBe("Start with your name.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect((wrapper.find('input[name="name"]').element as HTMLInputElement).value).toBe("Broker");
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.saveSettings).not.toHaveBeenCalled();
  });
});

describe("identity handoff parent integration", () => {
  it.each(["cancelled", "failed"] as const)("keeps a %s backup on handoff without accepting terms or publishing", async (result) => {
    data.onboarded = false;
    data.termsAccepted = false;
    data.identity.keyExported = false;
    if (result === "cancelled") vi.mocked(api.exportKey).mockResolvedValue(false);
    else vi.mocked(api.exportKey).mockRejectedValue(new Error("Backup could not be saved"));
    await open();
    await profilePictureStep();
    await button("Skip image").trigger("click");
    await handoffButton("backup").trigger("click");
    await flushPromises();
    expect(api.exportKey).toHaveBeenCalledOnce();
    expect(api.state).toHaveBeenCalledOnce();
    expect(data.identity.keyExported).toBe(false);
    expect(handoffButton("continue").attributes("disabled")).toBeDefined();
    expect(wrapper.find(".account-heading").exists()).toBe(false);
    expect(data.termsAccepted).toBe(false);
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
  });

  it.each(["unbacked", "locked", "busy"] as const)("guards the parent's handoff continue event when %s", async (blocked) => {
    data.onboarded = false;
    data.termsAccepted = false;
    data.identity.keyExported = blocked !== "unbacked";
    data.identity.locked = blocked === "locked";
    let finish!: (saved: boolean) => void;
    vi.mocked(api.exportKey).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    await profilePictureStep();
    await button("Skip image").trigger("click");
    if (blocked === "busy") await handoffButton("backup").trigger("click");
    expect(handoffButton("continue").attributes("disabled")).toBeDefined();
    wrapper.findComponent(IdentityHandoff).vm.$emit("continue");
    await flushPromises();
    expect(wrapper.findComponent(IdentityHandoff).exists()).toBe(true);
    expect(wrapper.find(".account-heading").exists()).toBe(false);
    expect(data.termsAccepted).toBe(false);
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    if (blocked === "busy") {
      finish(false);
      await flushPromises();
    }
  });

  it("keeps explicit reveal results out of parent state, persistence, and the public approval summary", async () => {
    data.onboarded = false;
    data.termsAccepted = false;
    const before = clone(data);
    // Deliberately fake private details, returned only by the explicit reveal API.
    const details = {
      publicKey: data.identity.publicKey!, npub: data.identity.npub!,
      nsec: `nsec1${"q".repeat(58)}`,
      recoveryPhrase: Array.from({ length: 24 }, (_, index) => `fixture${String.fromCharCode(97 + index)}`).join(" "),
    };
    vi.mocked(api.revealIdentity).mockResolvedValue(details);
    vi.mocked(api.saveProfile).mockImplementation(async (profile, acceptTerms) => {
      data.profile = clone(profile);
      data.termsAccepted = acceptTerms;
      data.onboarded = true;
      return clone(data);
    });
    const persist = vi.spyOn(Storage.prototype, "setItem");
    await open();
    await profilePictureStep();
    await button("Skip image").trigger("click");
    expect(api.revealIdentity).not.toHaveBeenCalled();
    await handoffButton("reveal").trigger("click");
    await flushPromises();
    expect(api.revealIdentity).toHaveBeenCalledExactlyOnceWith(before.identity.publicKey);
    expect(wrapper.find('[data-testid="private-key"]').text()).toBe(details.nsec);
    expect(wrapper.findComponent(IdentityHandoff).props("identity")).toEqual(before.identity);
    expect((wrapper.vm as unknown as { state: AppState }).state).toEqual(before);
    expect(data).toEqual(before);
    await publicProfileReview();
    const summary = wrapper.find(".profile-approval-summary");
    expect(summary.text()).toContain(before.profile!.name);
    expect(summary.text()).toContain(before.profile!.businessName);
    expect(summary.text()).toContain(before.profile!.website);
    expect(summary.text()).toContain(before.identity.npub);
    expect(wrapper.find('[data-testid="private-key"]').exists()).toBe(false);
    expect(wrapper.html()).not.toContain(details.nsec);
    for (const word of details.recoveryPhrase.split(" ")) expect(wrapper.html()).not.toContain(word);
    expect(api.revealIdentity).toHaveBeenCalledOnce();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(data.termsAccepted).toBe(false);
    await button(translate("en", "finishOnboarding")).trigger("click");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith({ ...before.profile, picture: null }, true, null);
    const approved = { ...before, termsAccepted: true, onboarded: true };
    expect((wrapper.vm as unknown as { state: AppState }).state).toEqual(approved);
    expect(data).toEqual(approved);
    expect(persist).not.toHaveBeenCalled();
    expect(api.saveSettings).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
  });

  it.each(["pending-images", "failed", "rejected"] as const)("resumes accepted terms with a %s profile at public review without a new publication", async (status) => {
    data.onboarded = false;
    data.deliveries = [{ id: "approved-profile", kind: "profile", title: "Broker profile", status, eventId: "signed-profile", error: "Approved profile needs attention" }];
    await open();
    expect(wrapper.find(".account-heading h2").text()).toBe(translate("en", "keyTitle"));
    expect(wrapper.find(".profile-approval-summary").text()).toContain(data.identity.npub);
    expect(wrapper.find(".identity-handoff").exists()).toBe(false);
    expect(wrapper.find(".profile-setup").exists()).toBe(false);
    expect(wrapper.findAll('.terms input[type="checkbox"]')).toHaveLength(0);
    expect(wrapper.find(".inline-warning").text()).toContain("Approved profile needs attention");
    expect(button(translate("en", "finishOnboarding")).element.matches(":disabled")).toBe(status !== "rejected");
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(api.exportKey).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.retry).not.toHaveBeenCalled();
  });

  it.each(["unbacked", "locked", "pending", "busy"] as const)("blocks public profile approval when %s", async (blocked) => {
    data.onboarded = false;
    data.identity.keyExported = blocked !== "unbacked";
    data.identity.locked = blocked === "locked";
    data.deliveries = [{ id: "approved-profile", kind: "profile", title: "Broker profile", status: blocked === "pending" ? "failed" : "rejected", eventId: "signed-profile", error: "Profile needs attention" }];
    let finish!: (state: AppState) => void;
    vi.mocked(api.saveProfile).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    const approve = button(translate("en", "finishOnboarding"));
    if (blocked === "busy") await approve.trigger("click");
    expect(approve.attributes("disabled")).toBeDefined();
    await approve.trigger("click");
    expect(api.saveProfile).toHaveBeenCalledTimes(blocked === "busy" ? 1 : 0);
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.retry).not.toHaveBeenCalled();
    if (blocked === "busy") {
      finish(clone(data));
      await flushPromises();
    }
  });

  it("does not abandon pending creation automatically and abandons it only on an explicit action", async () => {
    freshAccount();
    data.identity.creationPending = true;
    vi.mocked(api.abandonPendingIdentity).mockImplementation(async () => {
      delete data.identity.creationPending;
      return clone(data);
    });
    await open();
    expect(api.abandonPendingIdentity).not.toHaveBeenCalled();
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(api.login).not.toHaveBeenCalled();
    const abandon = wrapper.findAll("button").find((item) => /abandon/i.test(item.text()));
    expect(abandon).toBeDefined();
    await abandon!.trigger("click");
    await flushPromises();
    expect(api.abandonPendingIdentity).toHaveBeenCalledExactlyOnceWith();
    expect(data.identity.creationPending).not.toBe(true);
    expect(data.identity.publicKey).toBeNull();
    expect(wrapper.find(".welcome-screen").exists()).toBe(true);
    expect(api.createIdentity).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });
});

describe("page heading and focus contracts", () => {
  let host: HTMLElement;
  beforeEach(() => {
    host = document.createElement("div");
    document.body.append(host);
  });
  afterEach(() => {
    if (wrapper?.exists()) wrapper.unmount();
    host.remove();
  });

  function expectPageHeading(selector: string, text: string) {
    expect(wrapper.find(selector).text()).toBe(text);
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".profile-setup-progress").exists()).toBe(false);
    const headings = wrapper.findAll("main h1, main h2, main h3, main h4, main h5, main h6");
    expect(headings.length).toBeGreaterThan(0);
    for (const heading of headings) {
      expect(heading.attributes("tabindex")).toBeUndefined();
      expect(heading.attributes("autofocus")).toBeUndefined();
      expect(document.activeElement).not.toBe(heading.element);
    }
  }

  it("never focuses or makes welcome and onboarding headings focusable, while keeping field autofocus and text counters", async () => {
    freshAccount();
    const focus = vi.spyOn(HTMLElement.prototype, "focus");
    await open(host);
    expectPageHeading(".welcome-screen h1", "Welcome!");
    await wrapper.find(".welcome-actions button").trigger("click");
    await flushPromises();
    const fields = [
      ["name", "Fixture broker", "Start with your name."],
      ["business", "Fixture agency", "Your business, by name."],
      ["website", "agency.be", "A place to find you."],
    ] as const;
    for (const [index, [name, value, heading]] of fields.entries()) {
      expectPageHeading(".profile-setup h2", heading);
      expect(wrapper.find(".profile-setup-counter").text()).toBe(`Profile ${index + 1} of 4`);
      const input = wrapper.find(`.profile-setup input[name="${name}"]`);
      expect(document.activeElement).toBe(input.element);
      await input.setValue(value);
      await wrapper.find(".profile-setup").trigger("submit");
      await flushPromises();
    }
    expectPageHeading(".profile-setup h2", "Give it a familiar face.");
    const counter = wrapper.find(".profile-setup-counter");
    expect(counter.text()).toBe("Profile 4 of 4");
    expect(counter.attributes()).toMatchObject({ role: "status", "aria-live": "polite", "aria-atomic": "true" });
    expect(document.activeElement).toBe(wrapper.find(".profile-fields .picture-actions button:not(:disabled)").element);
    await button("Skip image").trigger("click");
    await flushPromises();
    expectPageHeading(".identity-handoff h2", identityHandoffCopy("en", "heading"));
    expect(api.revealIdentity).not.toHaveBeenCalled();
    vi.mocked(api.exportKey).mockImplementation(async () => {
      data.identity.keyExported = true;
      return true;
    });
    await handoffButton("backup").trigger("click");
    await flushPromises();
    await publicProfileReview();
    expectPageHeading(".account-heading h2", translate("en", "keyTitle"));
    await button("Back").trigger("click");
    await flushPromises();
    expectPageHeading(".identity-handoff h2", identityHandoffCopy("en", "heading"));
    await handoffButton("back").trigger("click");
    await flushPromises();
    expectPageHeading(".profile-setup h2", "Start with your name.");
    expect(document.activeElement).toBe(wrapper.find('.profile-setup input[name="name"]').element);
    await wrapper.find(".profile-setup-back").trigger("click");
    await flushPromises();
    expectPageHeading(".welcome-screen h1", "Welcome!");
    expect(focus.mock.contexts.some((element) => element instanceof HTMLHeadingElement)).toBe(false);
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("never focuses or makes listings and domain headings focusable when entering or leaving optional verification", async () => {
    const focus = vi.spyOn(HTMLElement.prototype, "focus");
    await open(host);
    expectPageHeading(".portfolio-heading h1", "Your listings.");
    await wrapper.find(".verification-badge").trigger("click");
    await flushPromises();
    expectPageHeading(".verification-card h2", "Link your domain to your public key");
    await button("Skip for now").trigger("click");
    await flushPromises();
    expectPageHeading(".portfolio-heading h1", "Your listings.");
    expect(wrapper.find(".verification-badge").text()).toBe("NIP-05: Skipped / not verified");
    expect(focus.mock.contexts.some((element) => element instanceof HTMLHeadingElement)).toBe(false);
    expect(api.checkNip05).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("keeps focus on listing filters and exposes their selected state through aria-pressed", async () => {
    await open(host);
    const filters = wrapper.findAll(".tabs button");
    expect(filters.map((filter) => filter.attributes("aria-pressed"))).toEqual(["true", "false"]);
    for (const index of [1, 0, 1]) {
      const filter = filters[index]!;
      (filter.element as HTMLButtonElement).focus();
      await filter.trigger("click");
      await flushPromises();
      expect(document.activeElement).toBe(filter.element);
      expect(filters.map((item) => item.attributes("aria-pressed")))
        .toEqual(filters.map((_, position) => String(position === index)));
      expect(wrapper.findAll(".listing-card")).toHaveLength(index === 0 ? 3 : 2);
      expectPageHeading(".portfolio-heading h1", "Your listings.");
    }
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("preserves login form autofocus, the dialog focus trap and focus restoration", async () => {
    freshAccount();
    await open(host);
    const opener = wrapper.find("button.header-login");
    (opener.element as HTMLButtonElement).focus();
    await opener.trigger("click");
    await flushPromises();
    const dialog = wrapper.find('[role="dialog"]');
    expect(dialog.find("h2").text()).toBe("Use an existing identity key");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    const secret = dialog.find('textarea[name="secret"]');
    expect(secret.attributes("autofocus")).toBeDefined();
    expect(document.activeElement).toBe(secret.element);
    const controls = dialog.findAll("button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), summary");
    // jsdom has no layout; make the dialog controls visible to the focus trap.
    for (const control of controls) {
      vi.spyOn(control.element, "getClientRects").mockReturnValue({ length: 1 } as DOMRectList);
    }
    const first = controls[0]!.element as HTMLElement;
    const last = controls.at(-1)!.element as HTMLElement;
    last.focus();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", cancelable: true }));
    expect(document.activeElement).toBe(first);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, cancelable: true }));
    expect(document.activeElement).toBe(last);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(document.activeElement).toBe(opener.element);
    expectPageHeading(".welcome-screen h1", "Welcome!");
  });
});

describe("optional domain identity after first publishing", () => {
  async function firstPublication() {
    data.nip05.setup = "not-started";
    data.listings[0]!.images = ["https://images.agency.be/first.jpg", "https://images.agency.be/second.jpg"];
    data.changes.push({
      ...clone(data.changes[0]!), id: "extra-update", listingId: "extra", kind: "update",
      title: "Existing listing", draft: clone(data.listings[2]!), revision: "extra-revision",
    });
    vi.mocked(api.scan).mockImplementation(async () => clone(data));
    await open();
    await beginScan();
    expect(wrapper.find(".verification-card").exists()).toBe(false);
    expect(wrapper.find(".portfolio").exists()).toBe(true);
    expect(wrapper.find(".portfolio-heading h1").text()).toBe("Your listings.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(api.publish).not.toHaveBeenCalled();
    await check("extra");
    await review();
    expect(wrapper.find('[role="dialog"] h2').text()).toBe("Your changes. Your decision.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    await button("Approve & publish", wrapper.find('[role="dialog"]')).trigger("click");
    await flushPromises();
    expect(button("Connect your domain (optional)").exists()).toBe(true);
    await button("View listings").trigger("click");
    await check("one");
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await button("Brokerage profile").trigger("click");
    await wrapper.find(".modal .verification-badge").trigger("click");
    expect(wrapper.find(".verification-card").exists()).toBe(true);
    expect(wrapper.find(".verification-card h2").text()).toBe("Link your domain to your public key");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(api.publish).toHaveBeenCalledExactlyOnceWith([{ id: "extra-update", revision: "extra-revision" }], expect.any(String));
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
  }

  it("generates current-key JSON and exports locally without checking, publishing or changing state", async () => {
    vi.mocked(api.exportNip05).mockResolvedValue(false);
    await firstPublication();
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
    await firstPublication();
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
    expect(wrapper.find(".portfolio-heading h1").text()).toBe("Your listings.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(card("one").classes()).toContain("selected");
    expect(data.changes.map(({ id }) => id)).toEqual(["one", "two"]);
    expect(data.listings[0]!.images).toHaveLength(2);
    expect(api.publish).toHaveBeenCalledOnce();
  });

  it("skips explicitly, keeps the selected drafts and does not prompt again on the next scan", async () => {
    await firstPublication();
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
    expect(api.publish).toHaveBeenCalledOnce();
    expect(api.publishNip05).not.toHaveBeenCalled();
  });

  it("does not leave optional setup when persisting a skip fails", async () => {
    vi.mocked(api.skipNip05).mockRejectedValue(new Error("Skip could not be saved"));
    await firstPublication();
    await button("Skip for now").trigger("click");
    await flushPromises();
    expect(wrapper.find(".verification-card").exists()).toBe(true);
    expect(wrapper.find('[role="alert"]').text()).toContain("Skip could not be saved");
    expect(data.nip05.setup).toBe("not-started");
    expect(api.publish).toHaveBeenCalledOnce();
  });

  it("publishes a checked identifier only on its explicit button and continues without marking it skipped", async () => {
    await firstPublication();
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
    expect(api.publish).toHaveBeenCalledOnce();
  });
});

describe("shared listing import parent integration", () => {
  it.each(["first-run", "modal"] as const)("uses the same consent and source form in the %s import", async (view) => {
    if (view === "first-run") data.onboarded = false;
    vi.mocked(api.saveProfile).mockImplementation(async () => {
      data.onboarded = true;
      return clone(data);
    });
    vi.mocked(api.scan).mockImplementation(async () => clone(data));
    await open();
    if (view === "first-run") {
      await profilePictureStep();
      await button("Skip image").trigger("click");
      await publicProfileReview();
      await button(translate("en", "finishOnboarding")).trigger("click");
      await flushPromises();
    } else await button("Sync website").trigger("click");
    const scope = wrapper.find(view === "first-run" ? ".import-screen > .connect-card" : ".import-modal");
    expect(scope.find("h2").text()).toBe("Import your listings");
    expect(scope.findComponent(ListingImport).exists()).toBe(true);
    expect(scope.findAll("form.listing-import-form")).toHaveLength(1);
    expect(scope.findAll('input[type="checkbox"]')).toHaveLength(1);
    const source = scope.find('details.import-source input[name="source-url"]');
    expect(scope.find("details.import-source").attributes("open")).toBeUndefined();
    expect(source.element).toHaveProperty("value", "https://agency.be");
    const consent = scope.find('input[name="consent"]');
    expect(consent.element).toHaveProperty("checked", false);
    const start = scope.find('button[type="submit"]');
    expect(start.text()).toBe("Start import");
    expect(start.attributes("disabled")).toBeDefined();
    scope.findComponent(ListingImport).vm.$emit("submit");
    await flushPromises();
    expect(api.scan).not.toHaveBeenCalled();
    expect(api.onScanProgress).not.toHaveBeenCalled();
    await consent.setValue(true);
    expect(start.attributes("disabled")).toBeUndefined();
    await source.setValue("https://other-agency.be/listings");
    expect(consent.element).toHaveProperty("checked", false);
    expect(start.attributes("disabled")).toBeDefined();
    await scope.find("form.listing-import-form").trigger("submit");
    expect(api.scan).not.toHaveBeenCalled();
    await consent.setValue(true);
    await scope.find("form.listing-import-form").trigger("submit");
    await flushPromises();
    expect(api.scan).toHaveBeenCalledExactlyOnceWith("https://other-agency.be/listings", expect.any(String));
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.onPublishProgress).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
  });

  it.each(["http://agency.be", "not a website", "https://"])("guards the parent submit event for invalid source %s even with consent", async (url) => {
    await open();
    await button("Sync website").trigger("click");
    const importer = wrapper.findComponent(ListingImport);
    await importer.find('input[name="source-url"]').setValue(url);
    await importer.find('input[name="consent"]').setValue(true);
    expect(importer.find('button[type="submit"]').attributes("disabled")).toBeDefined();
    importer.vm.$emit("submit");
    await flushPromises();
    expect(api.onScanProgress).not.toHaveBeenCalled();
    expect(api.scan).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("rejects a locked identity at the parent scan boundary", async () => {
    data.identity.locked = true;
    await open();
    expect(button("Sync website").attributes("disabled")).toBeDefined();
    // Exercise the scan guard independently of the disabled entry-point control.
    (wrapper.vm as unknown as { openScan: () => void }).openScan();
    await flushPromises();
    const importer = wrapper.findComponent(ListingImport);
    importer.vm.$emit("update:consent", true);
    importer.vm.$emit("submit");
    await flushPromises();
    expect(importer.find('button[type="submit"]').attributes("disabled")).toBeDefined();
    expect(api.onScanProgress).not.toHaveBeenCalled();
    expect(api.scan).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("snapshots the consented source before listener registration and rejects duplicate or busy submissions", async () => {
    let registered!: (stop: () => void) => void;
    let finish!: (state: AppState) => void;
    const stop = vi.fn();
    vi.mocked(api.onScanProgress).mockReturnValue(new Promise((resolve) => { registered = resolve; }));
    vi.mocked(api.scan).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    await beginScan();
    expect(api.onScanProgress).toHaveBeenCalledOnce();
    expect(api.scan).not.toHaveBeenCalled();
    const app = wrapper.vm as unknown as { sourceUrl: string; sourceOwned: boolean; scan: () => Promise<void> };
    await app.scan();
    expect(api.onScanProgress).toHaveBeenCalledOnce();
    // Simulate a model replacement while listener registration is awaiting native IPC.
    app.sourceUrl = "https://changed-agency.be/listings";
    await flushPromises();
    expect(app.sourceOwned).toBe(false);
    registered(stop);
    await flushPromises();
    expect(api.scan).toHaveBeenCalledExactlyOnceWith("https://agency.be", expect.any(String));
    app.sourceOwned = true;
    await app.scan();
    expect(api.onScanProgress).toHaveBeenCalledOnce();
    expect(api.scan).toHaveBeenCalledOnce();
    finish(clone(data));
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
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
    interpreted: 0,
    interpretationTotal: 0,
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
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import your listings");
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
    update(progress(id, { phase: "interpreting", interpreted: 2, interpretationTotal: 5 }));
    await flushPromises();
    expect(wrapper.findAll(".scan-stages li")).toHaveLength(5);
    expect(wrapper.find('.scan-stages [aria-current="step"]').text()).toContain("Interpreting property details locally");
    expect(wrapper.find("progress").attributes("value")).toBe("2");
    expect(wrapper.find("progress").attributes("max")).toBe("5");
    await button("Continue without local AI").trigger("click");
    await flushPromises();
    expect(localAi.cancelDownload).toHaveBeenCalledOnce();
    expect(wrapper.find(".scan-progress").exists()).toBe(true);
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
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

describe("demo publication feedback", () => {
  it("shows backend demo notices before approval and waits for an authoritative demo-only result", async () => {
    data.nip05.setup = "not-started";
    for (const change of data.changes) change.demo = true;
    let finish!: (response: PublishResponse) => void;
    vi.mocked(api.publish).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    expect(wrapper.find(".publication-demo-note").text()).toContain("Nothing is signed or sent");
    expect(wrapper.find(".publication-overview").text()).not.toContain("bring your portfolio online");
    await check("one");
    await check("two");
    await review();
    expect(wrapper.findAll(".diff-card .badge").filter((badge) => badge.text() === "Demo")).toHaveLength(2);
    expect(wrapper.find(".batch-demo-note").text()).toContain("no images are uploaded");
    expect(wrapper.find('[role="dialog"]').text()).not.toContain("will be signed");
    await button("Approve & publish", wrapper.find('[role="dialog"]')).trigger("click");
    await flushPromises();
    expect(wrapper.find(".publish-description").text()).toContain("only real listings are sent");
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(false);
    const initial = wrapper.findComponent(PublishActivity).props("progress");
    expect(initial).toMatchObject({ phase: "preparing", processed: 0, accepted: 0 });
    expect(initial.outcomes.every(({ status, eventId }) => status === "not-attempted" && eventId === null)).toBe(true);
    const [approved, batchId] = vi.mocked(api.publish).mock.calls[0]!;
    const outcomes = approved.map(({ id }) => ({ id, title: data.changes.find((change) => change.id === id)!.title, status: "demo" as const, eventId: null, error: null }));
    data.changes = [];
    finish({ state: clone(data), summary: publishSummary(batchId, outcomes) });
    await flushPromises();
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(true);
    expect(wrapper.find(".publish-heading h2").text()).toBe("Demo complete");
    expect(wrapper.find(".publish-demo-count").text()).toBe("2 listings simulated.");
    expect(wrapper.find(".publish-activity").text()).not.toContain("accepted by your relay");
    expect(wrapper.findAll(".publish-actions button").map((item) => item.text())).toEqual(["View listings"]);
    expect(wrapper.findComponent(PublishActivity).props("progress").outcomes).toEqual(outcomes);
    await button("View listings").trigger("click");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(wrapper.find(".delivery-results").exists()).toBe(false);
    expect(data.deliveries).toEqual([]);
    expect(data.listings.slice(0, 2).every(({ eventId }) => eventId === null)).toBe(true);
    expect(api.retry).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
  });

  it("celebrates mixed publication with distinct real and demo counts", async () => {
    data.changes[1]!.demo = true;
    data.nip05.setup = "not-started";
    vi.mocked(api.publish).mockImplementation(async (_approved, batchId) => {
      const outcomes: PublishProgress["outcomes"] = data.changes.map(({ id, title, demo }) => ({
        id, title, status: demo ? "demo" : "accepted", eventId: demo ? null : `event-${id}`, error: null,
      }));
      data.deliveries = [{ ...outcomes[0]!, status: "accepted", kind: "listing" }];
      data.changes = [];
      return { state: clone(data), summary: publishSummary(batchId, outcomes) };
    });
    await open();
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(true);
    expect(wrapper.find(".publish-heading h2").text()).toBe("Publication complete");
    expect(wrapper.findAll(".publish-success-count").map((count) => count.text())).toEqual([
      "1 listing accepted by your relay.", "1 listing simulated.",
    ]);
    expect(wrapper.findAll(".publish-outcome-status").map((status) => status.text())).toEqual(["Published", "Demo"]);
    expect(button("Connect your domain (optional)").exists()).toBe(true);
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.retry).not.toHaveBeenCalled();
    expect(data.deliveries).toHaveLength(1);
  });

  it("keeps mixed partial demos resolved and preserves their null IDs through an explicit real-only retry", async () => {
    data.changes[1]!.demo = true;
    data.changes.push({ ...clone(data.changes[0]!), id: "extra", listingId: "extra", title: "Existing listing", draft: clone(data.listings[2]!) });
    const demoOutcome = { id: "two", title: "Canal apartment", status: "demo" as const, eventId: null, error: null };
    vi.mocked(api.publish).mockImplementation(async (_approved, batchId) => {
      const outcomes: PublishProgress["outcomes"] = [
        { id: "one", title: "Garden house", status: "accepted", eventId: "event-one", error: null },
        clone(demoOutcome),
        { id: "extra", title: "Existing listing", status: "failed", eventId: "event-extra", error: "Offline" },
      ];
      data.deliveries = outcomes.filter((outcome) => outcome.status !== "demo").map((outcome) => ({
        ...outcome, status: outcome.status as "accepted" | "failed", kind: "listing",
      }));
      data.changes = [];
      return { state: clone(data), summary: publishSummary(batchId, outcomes) };
    });
    vi.mocked(api.retry).mockImplementation(async (ids) => {
      for (const delivery of data.deliveries) {
        if (ids.includes(delivery.id)) { delivery.status = "accepted"; delivery.error = null; }
      }
      return clone(data);
    });
    await open();
    await button("Publish all 3 listings").trigger("click");
    await flushPromises();
    expect(wrapper.find(".publish-heading h2").text()).toBe("1 published, 1 needs attention");
    expect(wrapper.find(".publish-count-accepted dd").text()).toBe("1");
    expect(wrapper.find(".publish-count-demo dd").text()).toBe("1");
    expect(wrapper.find(".publish-count-failedStatus dd").text()).toBe("1");
    expect(api.retry).not.toHaveBeenCalled();
    // The parent also filters IDs rather than relying solely on the activity button.
    wrapper.findComponent(PublishActivity).vm.$emit("retry", ["one", "two", "extra"]);
    await flushPromises();
    expect(api.retry).toHaveBeenCalledExactlyOnceWith(["extra"]);
    expect(wrapper.findComponent(PublishActivity).props("progress")).toMatchObject({ phase: "complete", accepted: 2, processed: 3 });
    expect(wrapper.findComponent(PublishActivity).props("progress").outcomes[1]).toEqual(demoOutcome);
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(true);
    expect(wrapper.findAll(".publish-success-count").map((count) => count.text())).toEqual([
      "2 listings accepted by your relay.", "1 listing simulated.",
    ]);
    expect(wrapper.find(".publish-retry-note").exists()).toBe(false);
    expect(data.deliveries.map(({ eventId }) => eventId)).toEqual(["event-one", "event-extra"]);
    expect(api.publish).toHaveBeenCalledOnce();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
  });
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
  it("excludes selected pending deliveries from readiness and explains their publication blocker in review", async () => {
    data.changes[0]!.publicationBlocker = "pending-delivery";
    data.deliveries = [{ id: "approved-one", kind: "listing", title: "Garden house", status: "pending-images", eventId: "signed-one", error: "Image upload pending" }];
    await open();
    await check("one");
    expect(card("one").classes()).toContain("selected");
    expect(wrapper.find(".selection-readiness").text()).toContain("0 ready");
    expect(wrapper.find(".selection-readiness").text()).toContain("1 need details");
    await check("two");
    expect(wrapper.find(".selection-readiness").text()).toContain("1 ready");
    expect(wrapper.find(".selection-readiness").text()).toContain("1 need details");
    await check("two", false);
    expect(wrapper.find(".selection-readiness").text()).toContain("0 ready");
    await review();
    const dialog = wrapper.find('[role="dialog"]');
    expect(dialog.findAll(".diff-card")).toHaveLength(1);
    expect(dialog.find(".diff-card h3").text()).toContain("Garden house");
    expect(dialog.find(".diff-card .inline-warning").text()).toBe(
      "An approved delivery is already pending. Retry that delivery before publishing a new revision.",
    );
    const approve = button("Approve & publish", dialog);
    expect(approve.attributes("disabled")).toBeDefined();
    expect(approve.attributes("aria-describedby")).toBe("batch-blockers");
    await approve.trigger("click");
    await flushPromises();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.onPublishProgress).not.toHaveBeenCalled();
    expect(api.retry).not.toHaveBeenCalled();
    expect(card("one").classes()).toContain("selected");
  });
  it("keeps selection while correcting invalid data and approves the new revision only", async () => {
    data.listings[0]!.price = { amount: "405000", currency: "", frequency: null };
    Object.assign(data.changes[0]!, {
      canPublish: false,
      issues: ["Price requires an exact nonnegative decimal and an uppercase three-letter currency"],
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
    await open();
    await check("one");
    await review();
    await button("Review details", wrapper.find('[role="dialog"]')).trigger(
      "click",
    );
    expect(wrapper.find(".editor-issues").exists()).toBe(false);
    expect(wrapper.find('[data-publication-field="amount"] .field-issue').text()).toContain(
      "Price requires an exact nonnegative decimal",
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
    ], expect.any(String));
  });
  it("publishes exactly the checked revisions and leaves unchecked/existing listings alone", async () => {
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
    ], expect.any(String));
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(true);
    await button("View listings").trigger("click");
    expect(card("extra").text()).toContain("Existing listing");
    expect(card("one").find('input[type="checkbox"]').exists()).toBe(true);
  });
  it("keeps held listings selected and does not report a held batch as published", async () => {
    vi.mocked(api.publish).mockImplementation(async (_approved, batchId) => {
      Object.assign(data.changes[0]!, {
        canPublish: false,
        issues: ["Remote revision changed"],
      });
      return {
        state: clone(data),
        summary: publishSummary(batchId, [{ id: "one", title: "Garden house", status: "held", eventId: null, error: "Remote revision changed" }]),
      };
    });
    await open();
    await check("one");
    await review();
    await button("Approve & publish", wrapper.find('[role="dialog"]')).trigger(
      "click",
    );
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect(wrapper.find(".publish-heading h2").text()).toBe("0 published, 1 needs attention");
    expect(wrapper.find(".publish-results").text()).toContain("Remote revision changed");
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(false);
    expect(card("one").classes()).toContain("selected");
    await button("Close", wrapper.find(".publish-activity")).trigger("click");
    await review();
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

describe("shared import context integration", () => {
  function importedDrafts(count: number) {
    const template = clone(data.changes[0]!);
    const drafts = Array.from({ length: count }, (_, index) => {
      const draft = listing(`import-${index}`, `Imported property ${index + 1}`);
      delete draft.facts.jurisdiction;
      delete draft.facts.has_building;
      draft.facts.category = index % 2 ? "land" : "residential";
      draft.facts.offered_scope = index % 3 ? "unit" : "project";
      return draft;
    });
    data.listings = [...clone(drafts), data.listings[2]!];
    data.changes = drafts.map((draft) => ({
      ...clone(template), id: `change-${draft.id}`, listingId: draft.id, title: draft.title,
      draft, revision: `revision-${draft.id}`, canPublish: false,
      issues: ["Missing jurisdiction", "Missing has_building"],
    }));
    return clone(drafts);
  }
  function save(draft: Listing) {
    data.listings = data.listings.map((item) => item.id === draft.id ? clone(draft) : item);
    const change = data.changes.find((item) => item.listingId === draft.id)!;
    Object.assign(change, {
      draft: clone(draft), revision: `completed-${draft.id}`, canPublish: true, issues: [],
    });
    return clone(data);
  }
  async function choose(building = "true") {
    const panel = wrapper.find(".publication-overview .import-context");
    await panel.find('[name="country"]').setValue("BE");
    await panel.find('[name="jurisdiction"]').setValue("BE-VLG");
    await panel.find('[name="has_building"]').setValue(building);
    return panel;
  }
  function expectPrivateOnly() {
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.onPublishProgress).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.retry).not.toHaveBeenCalled();
    expect(data.deliveries).toEqual([]);
  }

  it.each([2, 3, 55])("confirms missing fields across all %s mixed imports, including hidden drafts, without publishing", async (count) => {
    const original = importedDrafts(count);
    const existing = clone(data.listings.at(-1)!);
    vi.mocked(api.edit).mockImplementation(async (draft) => save(draft));
    await open();
    const panel = wrapper.find(".publication-overview .import-context");
    expect(panel.attributes("open")).toBeUndefined();
    for (const select of panel.findAll("select")) expect(select.element.value).toBe("");
    await check("import-0");
    await wrapper.find(".search input").setValue("Imported property 1");
    expect(card(`import-${count - 1}`).exists()).toBe(false);
    expect(panel.find(".import-context-scope").text()).toBe(`${count} imported drafts with absent details across ${count} pending changes, including listings hidden by search.`);
    await choose();
    expect(panel.findAll("[data-change-id]")).toHaveLength(count);
    expect(panel.find(`[data-change-id="change-import-${count - 1}"]`).text()).toContain(`Imported property ${count}`);
    expect(panel.find(".import-context-count").text()).toBe(`${count} drafts will receive the listed missing fields.`);
    expect(panel.find('button[type="submit"]').attributes("disabled")).toBeDefined();
    await panel.find("form").trigger("submit");
    expect(api.edit).not.toHaveBeenCalled();
    expect(data.changes.map(({ draft }) => draft)).toEqual(original);
    await panel.find('[name="acknowledged"]').setValue(true);
    await panel.find("form").trigger("submit");
    await flushPromises();
    expect(api.edit).toHaveBeenCalledTimes(count);
    for (const [index, draft] of original.entries()) {
      const expected = { ...draft, facts: { ...draft.facts, jurisdiction: "BE-VLG", has_building: "true" } };
      expect(api.edit).toHaveBeenNthCalledWith(index + 1, expected);
      expect(data.changes[index]!.draft).toEqual(expected);
      expect(data.changes[index]!.revision).toBe(`completed-${draft.id}`);
    }
    expect(data.listings.at(-1)).toEqual(existing);
    expect(wrapper.find(".success-notice").text()).toContain(`Shared details saved to ${count} private drafts. Nothing was published.`);
    expect(wrapper.find(".publication-readiness").text()).toBe(`${count} ready to publish`);
    expect(panel.find('[name="acknowledged"]').element).toHaveProperty("checked", false);
    expect(card("import-0").classes()).toContain("selected");
    expect(wrapper.find(".busy-toast").exists()).toBe(false);
    expectPrivateOnly();
  });

  it("preserves explicit false, blank and conflicting values and all unrelated imported content", async () => {
    importedDrafts(3);
    data.changes[0]!.draft.facts.extension = ["Keep", "both"];
    data.changes[0]!.draft.warnings = ["No floor plan available"];
    data.changes[1]!.draft.facts.has_building = "false";
    Object.assign(data.changes[2]!.draft.facts, { jurisdiction: "BE-WAL", has_building: "" });
    data.listings = data.changes.map(({ draft }) => clone(draft));
    const original = clone(data.changes.map(({ draft }) => draft));
    vi.mocked(api.edit).mockImplementation(async (draft) => save(draft));
    await open();
    const panel = await choose();
    expect(panel.findAll("[data-change-id]")).toHaveLength(2);
    expect(panel.find('[data-change-id="change-import-1"]').text()).not.toContain("Existing building");
    expect(panel.find(".import-context-skipped").text()).toContain("Existing country or region does not exactly match");
    await panel.find('[name="acknowledged"]').setValue(true);
    await panel.find("form").trigger("submit");
    await flushPromises();
    expect(vi.mocked(api.edit).mock.calls.map(([draft]) => draft)).toEqual([
      { ...original[0]!, facts: { ...original[0]!.facts, jurisdiction: "BE-VLG", has_building: "true" } },
      { ...original[1]!, facts: { ...original[1]!.facts, jurisdiction: "BE-VLG" } },
    ]);
    expect(data.changes[2]!.draft).toEqual(original[2]);
    expect(wrapper.find(".success-notice").text()).toContain("Shared details saved to 2 private drafts");
    expectPrivateOnly();
  });

  it("awaits every private edit, disables actions throughout, and ignores repeated submission", async () => {
    const original = importedDrafts(3);
    const pending: (() => void)[] = [];
    vi.mocked(api.edit).mockImplementation((draft) => new Promise((resolve) => {
      pending.push(() => resolve(save(draft)));
    }));
    await open();
    const panel = await choose();
    await panel.find('[name="acknowledged"]').setValue(true);
    await panel.find("form").trigger("submit");
    for (let index = 0; index < original.length; index++) {
      expect(api.edit).toHaveBeenCalledTimes(index + 1);
      expect(panel.find("form").attributes("aria-busy")).toBe("true");
      expect(panel.find("fieldset").attributes("disabled")).toBeDefined();
      expect(button("Refresh from Nostr").attributes("disabled")).toBeDefined();
      expect(wrapper.find('.publication-overview-actions button').attributes("disabled")).toBeDefined();
      expect(wrapper.find(".busy-toast").text()).toContain("Completing shared private draft details...");
      await panel.find("form").trigger("submit");
      expect(api.edit).toHaveBeenCalledTimes(index + 1);
      pending.shift()!();
      await flushPromises();
    }
    expect(panel.find("form").attributes("aria-busy")).toBe("false");
    expect(wrapper.find(".busy-toast").exists()).toBe(false);
    expect(api.state).toHaveBeenCalledOnce();
    expectPrivateOnly();
  });

  it.each(["edit error", "recovery error", "stale revision", "changed id"])("keeps completed private edits and stops the remaining scope after %s", async (failure) => {
    const original = importedDrafts(3);
    vi.mocked(api.edit).mockImplementationOnce(async (draft) => {
      save(draft);
      if (failure === "stale revision") data.changes[1]!.revision = "newer-import-revision";
      if (failure === "changed id") data.changes[1]!.id = "replacement-change";
      return clone(data);
    }).mockRejectedValueOnce(new Error("Private draft save failed"));
    await open();
    if (failure === "edit error") vi.mocked(api.state).mockImplementationOnce(async () => ({
      ...clone(data), profile: { ...clone(data.profile!), businessName: "Recovered agency" },
    }));
    if (failure === "recovery error") vi.mocked(api.state).mockRejectedValueOnce(new Error("Recovery unavailable"));
    const panel = await choose();
    await panel.find('[name="acknowledged"]').setValue(true);
    await panel.find("form").trigger("submit");
    await flushPromises();
    const stale = failure === "stale revision" || failure === "changed id";
    expect(api.edit).toHaveBeenCalledTimes(stale ? 1 : 2);
    expect(api.state).toHaveBeenCalledTimes(stale ? 1 : 2);
    if (!stale) expect(vi.mocked(api.edit).mock.invocationCallOrder[1]).toBeLessThan(vi.mocked(api.state).mock.invocationCallOrder[1]!);
    expect(wrapper.find('[role="alert"]').text()).toContain(stale
      ? "A draft changed while saving. Review the current missing details before trying again." : "Private draft save failed");
    expect(wrapper.find(".success-notice").text()).toContain("Shared details saved to 1");
    expect(wrapper.find(".success-notice").text()).toContain("Nothing was published.");
    if (failure === "edit error") expect(wrapper.find(".topbar .business-label").text()).toBe("Recovered agency");
    expect(data.changes[0]!.draft.facts).toEqual({ ...original[0]!.facts, jurisdiction: "BE-VLG", has_building: "true" });
    expect(data.changes.slice(1).map(({ draft }) => draft)).toEqual(original.slice(1));
    expect(panel.find(".import-context-count").text()).toBe("2 drafts will receive the listed missing fields.");
    expect(panel.find('[name="acknowledged"]').element).toHaveProperty("checked", false);
    expect(panel.find('button[type="submit"]').attributes("disabled")).toBeDefined();
    expect(wrapper.find(".busy-toast").exists()).toBe(false);
    expectPrivateOnly();
  });

  it("discloses each AI suggestion with its source quote on cards and selected review, while counting assisted drafts globally", async () => {
    importedDrafts(3);
    const evidence = [
      "Local AI suggestion: bedrooms=3; source: Three bedrooms overlooking the garden.",
      "Local AI suggestion: living_area=125; source: Living area 125 m2.",
    ];
    data.changes[0]!.draft.warnings = [...evidence, "No floor plan available"];
    data.changes[1]!.draft.warnings = ["Local AI suggestion: bedrooms=2; source: Two bedrooms beside the canal."];
    data.changes[2]!.draft.warnings = ["No floor plan available"];
    data.listings = data.changes.map(({ draft }) => clone(draft));
    const original = clone(data);
    await open();
    const note = "Local AI suggested fields for 2 listings. Review the source evidence before approving publication.";
    expect(wrapper.find(".publication-scan-warning").text()).toBe(note);
    expect(card("import-0").find(".ai-evidence summary").text()).toBe("Local AI suggestions and source evidence");
    expect(card("import-0").findAll(".ai-evidence p").map((item) => item.text())).toEqual(evidence);
    expect(card("import-2").find(".ai-evidence").exists()).toBe(false);
    await wrapper.find(".search input").setValue("Imported property 3");
    expect(wrapper.findAll(".listing-card .ai-evidence")).toHaveLength(0);
    expect(wrapper.find(".publication-scan-warning").text()).toBe(note);
    await wrapper.find(".search input").setValue("");
    await check("import-0");
    await check("import-2");
    await review();
    const drafts = wrapper.findAll('[role="dialog"] .diff-card');
    expect(drafts).toHaveLength(2);
    expect(drafts[0]!.findAll(".ai-evidence p").map((item) => item.text())).toEqual(evidence);
    expect(drafts[1]!.find(".ai-evidence").exists()).toBe(false);
    expect(wrapper.find('[role="dialog"]').text()).not.toContain("Two bedrooms beside the canal");
    expect(api.edit).not.toHaveBeenCalled();
    expect(data).toEqual(original);
    expectPrivateOnly();
  });
});

describe("Publish all integration", () => {
  it.each([false, true])("uses singular overview and success copy with another blocked change: %s", async (blocked) => {
    if (blocked) data.changes[1]!.canPublish = false;
    else data.changes = data.changes.slice(0, 1);
    await open();
    expect(wrapper.find(".publication-readiness").text()).toContain("1 ready to publish");
    if (blocked) expect(wrapper.find(".publication-readiness").text()).toContain("1 needs attention");
    await button(blocked ? "Publish 1 ready listing" : "Publish 1 listing").trigger("click");
    await flushPromises();
    expect(api.publish).toHaveBeenCalledExactlyOnceWith([{ id: "one", revision: "revision-one" }], expect.any(String));
    expect(wrapper.find(".publish-success-count").text()).toBe("1 listing accepted by your relay.");
  });

  it("publishes every globally eligible pending revision with an explicit count, independent of filters or selection", async () => {
    const update = { ...listing("updated", "Updated villa"), eventId: "previous-villa-event" };
    data.listings.push(update);
    data.changes.push({
      ...clone(data.changes[0]!), id: "villa-change", listingId: update.id,
      title: update.title, draft: update, kind: "update", revision: "villa-revision",
    });
    for (const id of ["incomplete", "no-fields", "pending-delivery"]) {
      const draft = listing(id, id);
      data.listings.push(draft);
      data.changes.push({
        ...clone(data.changes[0]!), id, listingId: id, title: id, draft,
        revision: `revision-${id}`,
        canPublish: id !== "incomplete",
        fields: id === "no-fields" ? [] : clone(data.changes[0]!.fields),
        publicationBlocker: id === "pending-delivery" ? "pending-delivery" : null,
        issues: id === "incomplete" ? ["Missing required details"] : [],
      });
    }
    data.deliveries = [{ id: "older-pending-delivery", kind: "listing", title: "pending-delivery", status: "pending-images", eventId: "already-approved-event", error: "Image server unavailable" }];
    await open();
    await check("one");
    await wrapper.findAll(".tabs button")[1]!.trigger("click");
    await wrapper.find(".search input").setValue("Canal");
    expect(wrapper.findAll(".listing-card")).toHaveLength(1);
    expect(wrapper.find(".hidden-selection").text()).toBe("1 selected outside this view");
    expect(wrapper.find(".publication-readiness").text()).toContain("3 ready to publish");
    expect(wrapper.find(".publication-readiness").text()).toContain("3 need attention");
    expect(wrapper.find(".publication-scope").text()).toContain("all pending changes, regardless of your current filters");
    expect(wrapper.find(".publication-target").text()).toContain(data.settings.relayUrl);
    expect(wrapper.find(".publication-blockers").text()).toContain("Retry that delivery before publishing a new revision");
    const publish = button("Publish 3 ready listings");
    expect(publish.attributes("disabled")).toBeUndefined();
    expect(api.publish).not.toHaveBeenCalled();
    await publish.trigger("click");
    await flushPromises();
    expect(api.publish).toHaveBeenCalledExactlyOnceWith([
      { id: "one", revision: "revision-one" },
      { id: "two", revision: "revision-two" },
      { id: "villa-change", revision: "villa-revision" },
    ], expect.stringMatching(/^[a-f0-9-]{36}$/));
    expect(data.changes.map(({ id }) => id)).toEqual(["incomplete", "no-fields", "pending-delivery"]);
    expect(data.deliveries[0]!.eventId).toBe("already-approved-event");
    expect(api.retry).not.toHaveBeenCalled();
    expect(wrapper.find(".publish-success-count").text()).toBe("3 listings accepted by your relay.");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    await button("View listings").trigger("click");
    await wrapper.find(".search input").setValue("");
    expect(wrapper.findAll(".listing-card")).toHaveLength(7);
    expect(card("extra").text()).toContain("Existing listing");
    expect(wrapper.find(".selection-summary").text()).toContain("0 selected");
  });

  it.each(["canPublish", "fields", "publicationBlocker"] as const)(
    "disables Publish all when every pending change is blocked by %s", async (reason) => {
      for (const change of data.changes) {
        if (reason === "canPublish") change.canPublish = false;
        if (reason === "fields") change.fields = [];
        if (reason === "publicationBlocker") change.publicationBlocker = "pending-delivery";
      }
      await open();
      expect(wrapper.find(".publication-readiness").text()).toContain("0 ready to publish");
      const publish = button("Publish 0 ready listings");
      expect(publish.attributes("disabled")).toBeDefined();
      await publish.trigger("click");
      expect(api.onPublishProgress).not.toHaveBeenCalled();
      expect(api.publish).not.toHaveBeenCalled();
      expect(api.retry).not.toHaveBeenCalled();
    },
  );

  it.each(["locked identity", "missing consent"])("blocks both publication paths for %s", async (reason) => {
    if (reason === "locked identity") data.identity.locked = true;
    else data.termsAccepted = false;
    await open();
    expect(button("Publish all 2 listings").attributes("disabled")).toBeDefined();
    await button("Publish all 2 listings").trigger("click");
    await check("one");
    await review();
    const approve = button("Approve & publish", wrapper.find('[role="dialog"]'));
    expect(approve.attributes("disabled")).toBeDefined();
    await approve.trigger("click");
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.onPublishProgress).not.toHaveBeenCalled();
  });

  it("snapshots exact revisions before listener registration and guards duplicate clicks while registration or publishing is pending", async () => {
    let registered!: (stop: () => void) => void;
    let finish!: (response: PublishResponse) => void;
    const stop = vi.fn();
    vi.mocked(api.onPublishProgress).mockReturnValue(new Promise((resolve) => { registered = resolve; }));
    vi.mocked(api.publish).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    const publish = button("Publish all 2 listings");
    const firstClick = publish.trigger("click");
    const secondClick = publish.trigger("click");
    await Promise.all([firstClick, secondClick]);
    expect(api.onPublishProgress).toHaveBeenCalledOnce();
    expect(api.publish).not.toHaveBeenCalled();
    expect(wrapper.find(".publish-attempt-count").text()).toBe("0 / 2 attempts processed");
    data.changes[0]!.revision = "newer-native-revision";
    data.changes.push({
      ...clone(data.changes[1]!), id: "later-change", listingId: "extra", title: "Existing listing",
      draft: clone(data.listings[2]!), revision: "later-revision",
    });
    registered(stop);
    await flushPromises();
    expect(api.publish).toHaveBeenCalledExactlyOnceWith([
      { id: "one", revision: "revision-one" },
      { id: "two", revision: "revision-two" },
    ], expect.stringMatching(/^[a-f0-9-]{36}$/));
    expect(vi.mocked(api.onPublishProgress).mock.invocationCallOrder[0])
      .toBeLessThan(vi.mocked(api.publish).mock.invocationCallOrder[0]!);
    expect(publish.attributes("disabled")).toBeDefined();
    await publish.trigger("click");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    await wrapper.find(".modal-backdrop").trigger("click");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect(api.publish).toHaveBeenCalledOnce();
    const batchId = vi.mocked(api.publish).mock.calls[0]![1];
    data.changes = data.changes.filter(({ id }) => id !== "two");
    finish({ state: clone(data), summary: publishSummary(batchId, [
      { id: "one", title: "Garden house", status: "held", eventId: null, error: "Revision changed" },
      { id: "two", title: "Canal apartment", status: "accepted", eventId: "event-two", error: null },
    ]) });
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(wrapper.find(".publish-heading h2").text()).toBe("1 published, 1 needs attention");
    expect(wrapper.findAll(".publish-results li")).toHaveLength(2);
    expect(wrapper.find(".publish-results").text()).not.toContain("later-change");
    expect(api.publish).toHaveBeenCalledOnce();
  });

  it("subscribes before publishing, renders matching live counters, ignores stale events and keeps the terminal response until close", async () => {
    let update!: (progress: PublishProgress) => void;
    let finish!: (response: PublishResponse) => void;
    const stop = vi.fn();
    vi.mocked(api.onPublishProgress).mockImplementation(async (handler) => { update = handler; return stop; });
    vi.mocked(api.publish).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    const [approved, batchId] = vi.mocked(api.publish).mock.calls[0]!;
    expect(vi.mocked(api.onPublishProgress).mock.invocationCallOrder[0])
      .toBeLessThan(vi.mocked(api.publish).mock.invocationCallOrder[0]!);
    expect(wrapper.find(".publish-stage").text()).toBe("Preparing your listings");
    update(publishSummary("old-batch", [], { total: 999, processed: 998, phase: "publishing", currentTitle: "Wrong batch" }));
    await flushPromises();
    expect(wrapper.find(".publish-attempt-count").text()).toBe("0 / 2 attempts processed");
    expect(wrapper.find(".publish-activity").text()).not.toContain("Wrong batch");
    update(publishSummary(batchId, [
      { id: "one", title: "Garden house", status: "pending-images", eventId: "event-one", error: "Upload pending" },
      { id: "two", title: "Canal apartment", status: "not-attempted", eventId: null, error: null },
    ], { phase: "publishing", currentTitle: "Canal apartment" }));
    await flushPromises();
    expect(wrapper.find(".publish-progress-bar").attributes()).toMatchObject({ value: "1", max: "2" });
    expect(wrapper.find(".publish-count-accepted dd").text()).toBe("0");
    expect(wrapper.find(".publish-count-pendingImages dd").text()).toBe("1");
    expect(wrapper.find(".publish-current").text()).toContain("Canal apartment");
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(false);
    expect(wrapper.find("main").attributes("inert")).toBeDefined();
    finish(acceptedPublication(approved, batchId));
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(wrapper.find(".publish-heading h2").text()).toBe("Your portfolio is published");
    expect(wrapper.find(".publish-success-count").text()).toBe("2 listings accepted by your relay.");
    expect(wrapper.find(".publish-progress-bar").exists()).toBe(false);
    expect(wrapper.find(".busy-toast").exists()).toBe(false);
    update(publishSummary(batchId, [], { phase: "failed", message: "Late failure must be ignored" }));
    await flushPromises();
    expect(wrapper.find(".publish-heading h2").text()).toBe("Your portfolio is published");
    expect(wrapper.find(".publish-activity").text()).not.toContain("Late failure");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    await button("View listings").trigger("click");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect([undefined, "false"]).toContain(wrapper.find("main").attributes("inert"));
    expect(api.publish).toHaveBeenCalledOnce();
    wrapper.unmount();
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
  });

  it("still publishes and uses the terminal command response when the progress listener is unavailable", async () => {
    let finish!: (response: PublishResponse) => void;
    vi.mocked(api.onPublishProgress).mockRejectedValue(new Error("Event permission unavailable"));
    vi.mocked(api.publish).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    expect(api.publish).toHaveBeenCalledOnce();
    expect(wrapper.find(".publish-stage").text()).toBe("Preparing your listings");
    expect(wrapper.find(".publish-attempt-count").text()).toBe("0 / 2 attempts processed");
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(false);
    const [approved, batchId] = vi.mocked(api.publish).mock.calls[0]!;
    finish(acceptedPublication(approved, batchId));
    await flushPromises();
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(true);
    expect(wrapper.find(".publish-success-count").text()).toBe("2 listings accepted by your relay.");
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
  });

  it.each(["accepted", "held", "pending-images"] as const)(
    "treats a terminal %s summary as authoritative even when state is null", async (status) => {
      let update!: (progress: PublishProgress) => void;
      const before = clone(data);
      vi.mocked(api.onPublishProgress).mockImplementation(async (handler) => { update = handler; return () => {}; });
      vi.mocked(api.publish).mockImplementation(async (_approved, batchId) => {
        const outcomes = before.changes.map(({ id, title }) => ({
          id, title, status, eventId: status === "held" ? null : `event-${id}`,
          error: status === "held" ? "Revision held for review" : status === "pending-images" ? "Image upload pending" : null,
        }));
        update(publishSummary(batchId, outcomes.map((outcome) => ({
          ...outcome, status: status === "accepted" ? "held" : "accepted", error: null,
        }))));
        await flushPromises();
        return { state: null, summary: publishSummary(batchId, outcomes) };
      });
      await open();
      await check("one");
      await button("Publish all 2 listings").trigger("click");
      await flushPromises();
      expect(wrapper.find(".publish-heading h2").text()).toBe(status === "accepted" ? "Your portfolio is published" : "0 published, 2 need attention");
      expect(wrapper.find(".publish-activity.is-success").exists()).toBe(status === "accepted");
      expect(wrapper.findAll(`.publish-outcome-status.status-${status}`)).toHaveLength(2);
      expect(wrapper.findAll(".publish-results li")).toHaveLength(2);
      if (status === "pending-images") {
        expect(wrapper.find(".publish-note").text()).toContain("not counted as published");
        expect(button("Retry eligible deliveries (2)").exists()).toBe(true);
      }
      expect(api.state).toHaveBeenCalledOnce();
      expect(api.retry).not.toHaveBeenCalled();
      expect(data).toEqual(before);
      expect(card("one").classes()).toContain("selected");
      await button(status === "accepted" ? "View listings" : "Close", wrapper.find(".publish-activity")).trigger("click");
      expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
      expect(wrapper.findAll(".listing-card")).toHaveLength(3);
      expect(wrapper.find(".publication-readiness").text()).toContain("2 ready to publish");
    },
  );

  it("offers the domain identity screen only after a successful explicit publication", async () => {
    data.nip05.setup = "not-started";
    vi.mocked(api.scan).mockImplementation(async () => clone(data));
    await open();
    await beginScan();
    expect(wrapper.find(".verification-card").exists()).toBe(false);
    expect(wrapper.find(".portfolio-heading h1").text()).toBe("Your listings.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.onPublishProgress).not.toHaveBeenCalled();
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(true);
    expect(wrapper.find(".verification-card").exists()).toBe(false);
    await button("Connect your domain (optional)").trigger("click");
    expect(wrapper.find(".publish-activity").exists()).toBe(false);
    expect(wrapper.find(".verification-card").exists()).toBe(true);
    expect(wrapper.find(".verification-card h2").text()).toBe("Link your domain to your public key");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(api.checkNip05).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.skipNip05).not.toHaveBeenCalled();
    expect(api.publish).toHaveBeenCalledOnce();
  });

  it("loads existing listings directly after profile setup without prompting verification or publishing listings", async () => {
    data.onboarded = false;
    data.nip05.setup = "not-started";
    vi.mocked(api.saveProfile).mockImplementation(async () => {
      data.onboarded = true;
      return clone(data);
    });
    await open();
    await profilePictureStep();
    await button("Skip image").trigger("click");
    await publicProfileReview();
    await button(translate("en", "finishOnboarding")).trigger("click");
    await flushPromises();
    expect(wrapper.find(".connect-card").exists()).toBe(true);
    await button("Skip for now", wrapper.find(".connect-card")).trigger("click");
    await flushPromises();
    expect(api.load).toHaveBeenCalledOnce();
    expect(wrapper.find(".portfolio").exists()).toBe(true);
    expect(wrapper.find(".portfolio-heading h1").text()).toBe("Your listings.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".verification-card").exists()).toBe(false);
    expect(api.scan).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.onPublishProgress).not.toHaveBeenCalled();
    expect(api.skipNip05).not.toHaveBeenCalled();
  });

  it("leaves a newly scanned portfolio ready for explicit approval without automatically publishing or verifying", async () => {
    const scanned = clone(data);
    scanned.nip05.setup = "not-started";
    scanned.scan = { pagesDiscovered: 5, pagesScanned: 3, listingPages: 2, complete: false, errors: [{ url: "https://agency.be/property/missing", message: "Page unavailable" }] };
    data.nip05.setup = "not-started";
    data.listings = [];
    data.changes = [];
    vi.mocked(api.scan).mockResolvedValue(scanned);
    await open();
    expect(wrapper.find(".publication-overview").exists()).toBe(false);
    await beginScan();
    expect(wrapper.find(".portfolio").exists()).toBe(true);
    expect(wrapper.find(".verification-card").exists()).toBe(false);
    expect(wrapper.find(".portfolio-heading h1").text()).toBe("Your listings.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".publication-readiness").text()).toContain("2 ready to publish");
    expect(wrapper.find(".publication-scan-warning").text()).toContain("scan is incomplete");
    expect(button("Publish all 2 listings").attributes("disabled")).toBeUndefined();
    expect(wrapper.findAll(".listing-card.selected")).toHaveLength(0);
    expect(api.publish).not.toHaveBeenCalled();
    expect(api.onPublishProgress).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publishNip05).not.toHaveBeenCalled();
    expect(api.checkNip05).not.toHaveBeenCalled();
    expect(api.skipNip05).not.toHaveBeenCalled();
  });

  it("retries only existing eligible deliveries from this batch, reuses their exact IDs and never republishes revisions", async () => {
    const statuses = ["accepted", "pending-images", "failed", "rejected", "held", "not-attempted", "not-attempted"] as const;
    const outcomes: PublishProgress["outcomes"] = statuses.map((status, i) => ({
      id: `batch-delivery-${i}`, title: `Batch listing ${i}`, status,
      eventId: status === "held" || i === 5 ? null : `original-signed-event-${i}`,
      error: status === "accepted" ? null : `Delivery ${i} needs attention`,
    }));
    const base = clone(data.changes[0]!);
    data.listings = outcomes.map(({ id, title }) => listing(id, title));
    data.changes = data.listings.map((draft) => ({ ...clone(base), id: draft.id, listingId: draft.id, title: draft.title, draft, revision: `revision-${draft.id}` }));
    const unrelated = [
      { id: "unrelated-profile", kind: "profile" as const, title: "Older profile", status: "failed" as const, eventId: "older-profile-event", error: "Offline" },
      { id: "unrelated-listing", kind: "listing" as const, title: "Older listing", status: "pending-images" as const, eventId: "older-listing-event", error: "Upload pending" },
    ];
    vi.mocked(api.publish).mockImplementation(async (_approved, batchId) => {
      data.deliveries = [
        ...outcomes.filter((outcome) => !["held", "not-attempted"].includes(outcome.status)).map((outcome) => ({ ...outcome, status: outcome.status as "accepted" | "pending-images" | "failed" | "rejected", kind: "listing" as const })),
        { ...outcomes[6]!, status: "failed", kind: "listing" },
        ...unrelated,
      ];
      return { state: clone(data), summary: publishSummary(batchId, clone(outcomes)) };
    });
    let finishRetry!: (state: AppState) => void;
    vi.mocked(api.retry).mockReturnValue(new Promise((resolve) => { finishRetry = resolve; }));
    await open();
    await button("Publish all 7 listings").trigger("click");
    await flushPromises();
    expect(api.retry).not.toHaveBeenCalled();
    expect(wrapper.find(".publish-heading h2").text()).toBe("1 published, 6 need attention");
    const retry = button("Retry eligible deliveries (3)", wrapper.find(".publish-activity"));
    expect(wrapper.find(".publish-retry-note").text()).toContain("The original delivery is reused");
    const firstClick = retry.trigger("click");
    const secondClick = retry.trigger("click");
    await Promise.all([firstClick, secondClick]);
    expect(api.retry).toHaveBeenCalledExactlyOnceWith(["batch-delivery-1", "batch-delivery-2", "batch-delivery-6"]);
    expect(retry.attributes("disabled")).toBeDefined();
    expect(button("Close", wrapper.find(".publish-activity")).attributes("disabled")).toBeDefined();
    for (const delivery of data.deliveries) {
      if (["batch-delivery-1", "batch-delivery-2", "batch-delivery-6"].includes(delivery.id)) {
        delivery.status = "accepted";
        delivery.error = null;
      }
    }
    finishRetry(clone(data));
    await flushPromises();
    expect(wrapper.find(".publish-heading h2").text()).toBe("4 published, 3 need attention");
    expect(wrapper.findAll(".publish-results li")).toHaveLength(7);
    expect(wrapper.findAll(".publish-outcome-status.status-accepted")).toHaveLength(4);
    expect(wrapper.findAll(".publish-outcome-status.status-held")).toHaveLength(1);
    expect(wrapper.findAll(".publish-outcome-status.status-rejected")).toHaveLength(1);
    expect(wrapper.findAll(".publish-outcome-status.status-not-attempted")).toHaveLength(1);
    expect(wrapper.find(".publish-activity").text()).not.toContain("Older profile");
    expect(wrapper.find(".publish-activity").text()).not.toContain("Older listing");
    expect(wrapper.find(".publish-activity").text()).not.toContain("Retry eligible deliveries");
    expect(data.deliveries.filter(({ id }) => id.startsWith("unrelated-"))).toEqual(unrelated);
    expect(data.deliveries.find(({ id }) => id === "batch-delivery-1")!.eventId).toBe("original-signed-event-1");
    expect(data.deliveries.find(({ id }) => id === "batch-delivery-2")!.eventId).toBe("original-signed-event-2");
    expect(data.deliveries.find(({ id }) => id === "batch-delivery-6")!.eventId).toBe("original-signed-event-6");
    expect(api.publish).toHaveBeenCalledOnce();
    expect(api.onPublishProgress).toHaveBeenCalledOnce();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.edit).not.toHaveBeenCalled();
  });

  it("updates a retried batch to success only after every original delivery is accepted", async () => {
    vi.mocked(api.publish).mockImplementation(async (_approved, batchId) => {
      const outcomes = data.changes.map(({ id, title }, i) => ({
        id: `approved-${id}`, title, status: i === 0 ? "pending-images" as const : "failed" as const,
        eventId: `signed-${id}`, error: "Delivery not accepted yet",
      }));
      data.deliveries = outcomes.map((outcome) => ({ ...outcome, kind: "listing" }));
      data.changes = [];
      return { state: clone(data), summary: publishSummary(batchId, outcomes) };
    });
    vi.mocked(api.retry).mockImplementation(async (ids) => {
      for (const delivery of data.deliveries) {
        if (ids.includes(delivery.id)) { delivery.status = "accepted"; delivery.error = null; }
      }
      return clone(data);
    });
    await open();
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(false);
    await button("Retry eligible deliveries (2)").trigger("click");
    await flushPromises();
    expect(api.retry).toHaveBeenCalledExactlyOnceWith(["approved-one", "approved-two"]);
    expect(api.publish).toHaveBeenCalledOnce();
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(true);
    expect(wrapper.find(".publish-success-count").text()).toBe("2 listings accepted by your relay.");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect(data.deliveries.map(({ eventId }) => eventId)).toEqual(["signed-one", "signed-two"]);
  });

  it("retains partial retry acceptance recovered after an error and retries only the unresolved delivery next", async () => {
    vi.mocked(api.publish).mockImplementation(async (_approved, batchId) => {
      const outcomes = data.changes.map(({ id, title }, i) => ({
        id: `approved-${id}`, title, status: i === 0 ? "pending-images" as const : "failed" as const,
        eventId: `signed-${id}`, error: "Delivery not accepted yet",
      }));
      data.deliveries = outcomes.map((outcome) => ({ ...outcome, kind: "listing" }));
      data.changes = [];
      return { state: clone(data), summary: publishSummary(batchId, outcomes) };
    });
    vi.mocked(api.retry).mockImplementationOnce(async () => {
      data.deliveries[0]!.status = "accepted";
      data.deliveries[0]!.error = null;
      data.deliveries[1]!.error = "Second delivery still disconnected";
      throw new Error("Retry stopped after first acceptance");
    }).mockImplementationOnce(async (ids) => {
      for (const delivery of data.deliveries) {
        if (ids.includes(delivery.id)) { delivery.status = "accepted"; delivery.error = null; }
      }
      return clone(data);
    });
    await open();
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    expect(wrapper.find(".publish-heading h2").text()).toBe("0 published, 2 need attention");
    expect(api.state).toHaveBeenCalledOnce();
    await button("Retry eligible deliveries (2)").trigger("click");
    await flushPromises();
    expect(api.retry).toHaveBeenCalledExactlyOnceWith(["approved-one", "approved-two"]);
    expect(api.state).toHaveBeenCalledTimes(2);
    expect(vi.mocked(api.retry).mock.invocationCallOrder[0])
      .toBeLessThan(vi.mocked(api.state).mock.invocationCallOrder[1]!);
    expect(wrapper.find(".publish-heading h2").text()).toBe("1 published, 1 needs attention");
    expect(wrapper.find(".publish-count-accepted dd").text()).toBe("1");
    expect(wrapper.find(".publish-count-failedStatus dd").text()).toBe("1");
    expect(wrapper.find(".publish-count-pendingImages").exists()).toBe(false);
    expect(wrapper.find(".publish-stage").text()).toBe("Publishing stopped");
    expect(wrapper.find(".publish-message").text()).toContain("Retry stopped after first acceptance");
    const results = wrapper.findAll(".publish-results li");
    expect(results).toHaveLength(2);
    expect(results[0]!.find("strong").text()).toBe("Garden house");
    expect(results[0]!.find(".status-accepted").exists()).toBe(true);
    expect(results[0]!.find(".publish-outcome-error").exists()).toBe(false);
    expect(results[1]!.find(".status-failed").exists()).toBe(true);
    expect(results[1]!.find(".publish-outcome-error").text()).toBe("Second delivery still disconnected");
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(false);
    const retry = button("Retry eligible delivery (1)", wrapper.find(".publish-activity"));
    expect(retry.attributes("disabled")).toBeUndefined();
    await retry.trigger("click");
    await flushPromises();
    expect(api.retry).toHaveBeenCalledTimes(2);
    expect(api.retry).toHaveBeenNthCalledWith(2, ["approved-two"]);
    expect(api.state).toHaveBeenCalledTimes(2);
    expect(wrapper.findAll(".publish-results .status-accepted")).toHaveLength(2);
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(true);
    expect(wrapper.find(".publish-success-count").text()).toBe("2 listings accepted by your relay.");
    expect(wrapper.find(".publish-message").exists()).toBe(false);
    expect(wrapper.find(".publish-activity").text()).not.toContain("Retry eligible deliveries");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect(data.deliveries.map(({ eventId }) => eventId)).toEqual(["signed-one", "signed-two"]);
    expect(api.publish).toHaveBeenCalledOnce();
    expect(api.onPublishProgress).toHaveBeenCalledOnce();
    expect(api.saveProfile).not.toHaveBeenCalled();
  });

  it("keeps the original terminal summary and shows retry errors inside the dialog without republishing", async () => {
    data.changes = data.changes.slice(0, 1);
    vi.mocked(api.publish).mockImplementation(async (_approved, batchId) => ({
      state: null,
      summary: publishSummary(batchId, [{ id: "approved-one", title: "Garden house", status: "failed", eventId: "signed-one", error: "Relay disconnected" }], { phase: "failed" }),
    }));
    vi.mocked(api.retry).mockRejectedValue(new Error("Retry connection failed"));
    await open();
    await button("Publish 1 listing").trigger("click");
    await flushPromises();
    await button("Retry eligible delivery (1)").trigger("click");
    await flushPromises();
    expect(api.retry).toHaveBeenCalledExactlyOnceWith(["approved-one"]);
    expect(wrapper.find(".publish-heading h2").text()).toBe("0 published, 1 needs attention");
    expect(wrapper.find(".publish-results").text()).toContain("Relay disconnected");
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(false);
    expect(button("Retry eligible delivery (1)").attributes("disabled")).toBeUndefined();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true);
    expect(api.publish).toHaveBeenCalledOnce();
    expect(wrapper.find('main [role="alert"]').text()).toContain("Retry connection failed");
    expect(wrapper.find("main").attributes("inert")).toBeDefined();
    expect(wrapper.find(".publish-modal").text()).toContain("Retry connection failed");
  });

  it("preserves live results on a command failure and cleans up even if state recovery also fails", async () => {
    let update!: (progress: PublishProgress) => void;
    let fail!: (cause: Error) => void;
    const stop = vi.fn();
    vi.mocked(api.onPublishProgress).mockImplementation(async (handler) => { update = handler; return stop; });
    vi.mocked(api.publish).mockReturnValue(new Promise((_resolve, reject) => { fail = reject; }));
    await open();
    vi.mocked(api.state).mockRejectedValue(new Error("State unavailable"));
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    const batchId = vi.mocked(api.publish).mock.calls[0]![1];
    update(publishSummary(batchId, [
      { id: "one", title: "Garden house", status: "accepted", eventId: "event-one", error: null },
      { id: "two", title: "Canal apartment", status: "not-attempted", eventId: null, error: null },
    ], { phase: "publishing" }));
    fail(new Error("Publish connection failed"));
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(wrapper.find(".publish-heading h2").text()).toBe("1 published, 1 needs attention");
    expect(wrapper.find(".publish-message").text()).toContain("Publish connection failed");
    expect(wrapper.find(".publish-stage").text()).toBe("Publishing stopped");
    expect(wrapper.findAll(".publish-results li")).toHaveLength(2);
    expect(wrapper.find(".publish-activity.is-success").exists()).toBe(false);
    expect(wrapper.find(".busy-toast").exists()).toBe(false);
    expect(wrapper.findAll(".listing-card")).toHaveLength(3);
    expect(api.retry).not.toHaveBeenCalled();
    await button("Close", wrapper.find(".publish-activity")).trigger("click");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
  });

  it("does not start publishing after unmounting during listener registration", async () => {
    let registered!: (stop: () => void) => void;
    const stop = vi.fn();
    vi.mocked(api.onPublishProgress).mockReturnValue(new Promise((resolve) => { registered = resolve; }));
    await open();
    await button("Publish all 2 listings").trigger("click");
    expect(api.publish).not.toHaveBeenCalled();
    wrapper.unmount();
    registered(stop);
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(api.publish).not.toHaveBeenCalled();
  });

  it("unregisters once on unmount and ignores subsequent progress and command responses", async () => {
    let update!: (progress: PublishProgress) => void;
    let finish!: (response: PublishResponse) => void;
    const stop = vi.fn();
    vi.mocked(api.onPublishProgress).mockImplementation(async (handler) => { update = handler; return stop; });
    vi.mocked(api.publish).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    const [approved, batchId] = vi.mocked(api.publish).mock.calls[0]!;
    wrapper.unmount();
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    update(publishSummary(batchId, [], { phase: "failed", message: "Late event" }));
    finish(acceptedPublication(approved, batchId));
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(api.state).toHaveBeenCalledOnce();
    expect(api.retry).not.toHaveBeenCalled();
    expect(document.body.style.overflow).toBe("");
  });

  it("ignores a queued callback from a previous batch while a new batch is publishing", async () => {
    const handlers: ((progress: PublishProgress) => void)[] = [];
    const stops = [vi.fn(), vi.fn()];
    let finish!: (response: PublishResponse) => void;
    vi.mocked(api.onPublishProgress).mockImplementation(async (handler) => {
      handlers.push(handler);
      return stops[handlers.length - 1]!;
    });
    vi.mocked(api.publish).mockImplementationOnce(async (_approved, batchId) => ({
      state: null,
      summary: publishSummary(batchId, data.changes.map(({ id, title }) => ({ id, title, status: "held", eventId: null, error: "Review required" }))),
    })).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await open();
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    const firstBatchId = vi.mocked(api.publish).mock.calls[0]![1];
    expect(stops[0]).toHaveBeenCalledOnce();
    await button("Close", wrapper.find(".publish-activity")).trigger("click");
    await button("Publish all 2 listings").trigger("click");
    await flushPromises();
    const [approved, secondBatchId] = vi.mocked(api.publish).mock.calls[1]!;
    expect(secondBatchId).not.toBe(firstBatchId);
    handlers[0]!(publishSummary(firstBatchId, [], { phase: "failed", message: "Stale previous batch" }));
    handlers[1]!(publishSummary(firstBatchId, [], { phase: "failed", message: "Wrong batch on current listener" }));
    await flushPromises();
    const title = wrapper.find(".publish-heading h2").text();
    const attempts = wrapper.find(".publish-attempt-count").text();
    const message = wrapper.find(".publish-activity").text();
    finish(acceptedPublication(approved, secondBatchId));
    await flushPromises();
    expect(title).toBe("Publishing your listings");
    expect(attempts).toBe("0 / 2 attempts processed");
    expect(message).not.toContain("Stale previous batch");
    expect(message).not.toContain("Wrong batch on current listener");
    expect(stops[1]).toHaveBeenCalledOnce();
  });
});

describe("embedded local AI settings", () => {
  it.each([false, true])("shows model readiness in settings without automatic opt-in (ready: %s)", async (modelReady) => {
    const stop = vi.fn();
    vi.mocked(localAi.onProgress).mockResolvedValue(stop);
    vi.mocked(localAi.status).mockResolvedValue({
      enabled: false, runtimeAvailable: true, modelReady, downloading: false,
      downloadedBytes: 0, totalBytes: 0, modelName: "Fixture local model",
    });
    const before = clone(data);
    await open();
    expect(localAi.status).not.toHaveBeenCalled();
    await wrapper.find('button[aria-label="Settings"]').trigger("click");
    await flushPromises();
    const settings = wrapper.find(".modal .local-ai-settings");
    expect(settings.find("h3").text()).toBe("Local AI interpretation");
    expect(settings.find(".local-ai-readiness").text()).toBe(modelReady
      ? "Model ready. Local interpretation is off." : "Model not downloaded. Local AI is not ready.");
    expect(settings.find('input[type="checkbox"]').exists()).toBe(modelReady);
    expect(localAi.status).toHaveBeenCalledOnce();
    expect(localAi.onProgress).toHaveBeenCalledOnce();
    expect(localAi.setEnabled).not.toHaveBeenCalled();
    expect(localAi.download).not.toHaveBeenCalled();
    expect(localAi.cancelDownload).not.toHaveBeenCalled();
    expect(api.saveSettings).not.toHaveBeenCalled();
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(api.publish).not.toHaveBeenCalled();
    expect(data).toEqual(before);
    await wrapper.find('.modal button[aria-label="Close"]').trigger("click");
    await flushPromises();
    expect(stop).toHaveBeenCalledOnce();
    expect(localAi.cancelDownload).not.toHaveBeenCalled();
  });
});

describe("first-photo preview requests", () => {
  const first = "https://images.agency.be/first.jpg";
  const second = "https://images.agency.be/second.jpg";
  function withCover() {
    data.listings[0]!.images = [first, second];
  }
  it("shows backend preview failures on the card and batch without reporting a render failure, and retries", async () => {
    withCover();
    vi.mocked(api.loadPreviews).mockImplementationOnce(async () => {
      data.previewErrors.one = "Photo server returned HTTP 503";
      return clone(data);
    }).mockImplementationOnce(async () => {
      data.previews.one = "data:image/jpeg;base64,recovered";
      delete data.previewErrors.one;
      return clone(data);
    });
    await open();
    expect(card("one").find(".preview-failure").text()).toBe("Photo server returned HTTP 503");
    await card("one").find("img").trigger("error");
    expect(card("one").find(".preview-failure").text()).toBe("Photo server returned HTTP 503");
    expect(api.loadPreviews).toHaveBeenCalledOnce();
    await check("one");
    await review();
    const dialog = wrapper.find('[role="dialog"]');
    expect(dialog.find(".preview-failure").text()).toContain("Photo server returned HTTP 503");
    await button("Retry", dialog).trigger("click");
    await flushPromises();
    expect(api.loadPreviews).toHaveBeenNthCalledWith(2, ["one"]);
    expect(card("one").find(".preview-failure").exists()).toBe(false);
    expect(dialog.find(".preview-failure").exists()).toBe(false);
    expect(dialog.find(".cover-photo img").attributes("src")).toBe("data:image/jpeg;base64,recovered");
    expect(card("one").classes()).toContain("selected");
    expect(api.publish).not.toHaveBeenCalled();
  });
  it.each(["card", "batch"])("clears a broken truthy preview rendered in the %s and permits an explicit retry without looping", async (view) => {
    withCover();
    data.previews.one = "data:image/jpeg;base64,broken";
    vi.mocked(api.loadPreviews).mockImplementation(async () => {
      data.previews.one = "data:image/jpeg;base64,replacement";
      return clone(data);
    });
    await open();
    await check("one");
    await review();
    const dialog = wrapper.find('[role="dialog"]');
    const scope = view === "card" ? card("one") : dialog;
    expect(scope.find(".cover-photo img").attributes("src")).toBe("data:image/jpeg;base64,broken");
    await scope.find(".cover-photo img").trigger("error");
    await flushPromises();
    for (const target of [card("one"), dialog]) {
      expect(target.find(".cover-photo img").attributes("src")).toMatch(/^data:image\/svg\+xml,/);
      expect(target.find(".preview-failure").text()).toContain("No photo available");
      await target.find(".cover-photo img").trigger("error");
    }
    expect(api.loadPreviews).not.toHaveBeenCalled();
    await button("Retry", scope).trigger("click");
    await flushPromises();
    expect(api.loadPreviews).toHaveBeenCalledExactlyOnceWith(["one"]);
    expect(card("one").find("img").attributes("src")).toBe("data:image/jpeg;base64,replacement");
    expect(dialog.find(".preview-failure").exists()).toBe(false);
    expect(data.listings[0]!.images).toEqual([first, second]);
    expect(api.publish).not.toHaveBeenCalled();
  });
  it.each(["response", "rejection"])("merges a current preview %s failure without replacing newer drafts or selection", async (kind) => {
    withCover();
    let finish!: (value: AppState) => void;
    let fail!: (reason: Error) => void;
    const stale = clone(data);
    stale.previewErrors.one = "Backend image decode failed";
    vi.mocked(api.loadPreviews).mockReturnValueOnce(new Promise((resolve, reject) => { finish = resolve; fail = reject; }));
    await open();
    await check("one");
    data.listings[0]!.title = "Newer garden house";
    data.changes[0]!.revision = "newer-revision";
    await button("Refresh from Nostr").trigger("click");
    await flushPromises();
    if (kind === "response") finish(stale);
    else fail(new Error("IPC failed"));
    await flushPromises();
    expect(card("one").find(".preview-failure").text()).toContain(kind === "response" ? "Backend image decode failed" : "No photo available");
    expect(card("one").text()).toContain("Newer garden house");
    expect(card("one").classes()).toContain("selected");
    await review();
    await button("Approve & publish", wrapper.find('[role="dialog"]')).trigger("click");
    await flushPromises();
    expect(api.publish).toHaveBeenCalledExactlyOnceWith([{ id: "one", revision: "newer-revision" }], expect.any(String));
  });
  it.each([
    ["identity", "response"], ["identity", "rejection"],
    ["source", "response"], ["source", "rejection"],
    ["removed listing", "response"], ["removed listing", "rejection"],
  ])("ignores a late preview error after a changed %s (%s)", async (change, kind) => {
    withCover();
    const stale = clone(data);
    stale.previewErrors.one = "Stale backend failure";
    let finish!: (value: AppState) => void;
    let fail!: (reason: Error) => void;
    vi.mocked(api.loadPreviews).mockReturnValueOnce(new Promise((resolve, reject) => { finish = resolve; fail = reject; }));
    await open();
    if (change === "identity") data.identity.publicKey = "b".repeat(64);
    if (change === "source") data.listings[0]!.images = [second];
    if (change === "removed listing") {
      data.listings = data.listings.filter(({ id }) => id !== "one");
      data.changes = data.changes.filter(({ id }) => id !== "one");
    } else data.previews.one = "data:image/jpeg;base64,current";
    await button("Refresh from Nostr").trigger("click");
    await flushPromises();
    if (kind === "response") finish(stale);
    else fail(new Error("Stale IPC failure"));
    await flushPromises();
    expect(wrapper.find(".preview-failure").exists()).toBe(false);
    if (change !== "removed listing") expect(card("one").find("img").attributes("src")).toBe("data:image/jpeg;base64,current");
    else expect(card("one").exists()).toBe(false);
    expect(api.loadPreviews).toHaveBeenCalledOnce();
    expect(api.publish).not.toHaveBeenCalled();
  });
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
  it("shows no photo links when a cover fails and allows the preview to be retried", async () => {
    withCover();
    vi.mocked(api.loadPreviews).mockReset()
      .mockRejectedValueOnce(new Error("Image unavailable"))
      .mockImplementationOnce(async () => {
        data.previews.one = "data:image/jpeg;base64,cover";
        return clone(data);
      });
    await open();
    expect(card("one").findAll(".cover-link")).toHaveLength(0);
    expect(card("one").text()).not.toContain(first);
    expect(card("one").text()).not.toContain(second);
    expect(card("one").text()).toContain("No photo available");
    expect(api.openExternal).not.toHaveBeenCalled();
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
    await wrapper.find('.profile-setup input[name="name"]').setValue("Draft broker");
    await profilePictureStep();
    await choosePicture();
    await wrapper.find(".profile-setup").trigger("submit");
    await publicProfileReview();
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(api.saveProfile).not.toHaveBeenCalled();
    await button("Back").trigger("click");
    expect(wrapper.findComponent(IdentityHandoff).exists()).toBe(true);
    await handoffButton("back").trigger("click");
    expect((wrapper.find('.profile-setup input[name="name"]').element as HTMLInputElement).value).toBe("Draft broker");
    await profilePictureStep();
    expect(wrapper.find(".picture-preview").text()).toContain("brokerage.png");
    await wrapper.find(".profile-setup").trigger("submit");
    await publicProfileReview();
    expect(wrapper.find(".profile-approval-summary").text()).toContain("Draft broker");
    expect(api.saveProfile).not.toHaveBeenCalled();
    await button(translate("en", "finishOnboarding")).trigger("click");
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

  it("discards a locally selected signup image on Skip image and never uploads it on later profile approval", async () => {
    data.onboarded = false;
    data.termsAccepted = false;
    vi.mocked(api.saveProfile).mockImplementation(async (profile, acceptTerms) => {
      data.profile = clone(profile);
      data.termsAccepted = acceptTerms;
      data.onboarded = true;
      return clone(data);
    });
    await open();
    await profilePictureStep();
    await choosePicture();
    await button("Skip image").trigger("click");
    expect(api.saveProfile).not.toHaveBeenCalled();
    await publicProfileReview();
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    await button("Back").trigger("click");
    await handoffButton("back").trigger("click");
    await profilePictureStep();
    expect(wrapper.find(".picture-preview").exists()).toBe(false);
    await button("Skip image").trigger("click");
    await publicProfileReview();
    await button(translate("en", "finishOnboarding")).trigger("click");
    await flushPromises();
    expect(api.saveProfile).toHaveBeenCalledExactlyOnceWith({ ...data.profile, picture: null }, true, null);
    expect(api.selectProfilePicture).toHaveBeenCalledOnce();
    expect(api.publish).not.toHaveBeenCalled();
    expect(wrapper.find(".connect-card").exists()).toBe(true);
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
    expect(wrapper.find(".account-heading h2").text()).toBe(translate("en", "keyTitle"));
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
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
    expect(wrapper.find(".profile-setup h2").text()).toBe("Start with your name.");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    await profilePictureStep();
    await button("Skip image").trigger("click");
    await publicProfileReview();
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
    await button(translate("en", "finishOnboarding")).trigger("click");
    await flushPromises();
    expect(wrapper.find(".inline-warning").text()).toContain("Relay disconnected");
    expect(button(translate("en", "finishOnboarding")).attributes("disabled")).toBeDefined();
    expect(wrapper.find(".connect-card").exists()).toBe(false);
    await button("Retry approved profile").trigger("click");
    await flushPromises();
    expect(api.retry).toHaveBeenCalledExactlyOnceWith(["profile-event"]);
    expect(api.saveProfile).toHaveBeenCalledOnce();
    expect(wrapper.find(".import-screen > .connect-card h2").text()).toBe("Import your listings");
    expect(wrapper.find(".workflow-steps").exists()).toBe(false);
    expect(wrapper.find(".connect-card").exists()).toBe(true);
  });
  it("shows a rejected signup reason without automatically retrying or claiming success", async () => {
    vi.mocked(api.saveProfile).mockImplementation(async () => {
      data.deliveries = [failedProfile("rejected")];
      return clone(data);
    });
    await onboarding();
    await button(translate("en", "finishOnboarding")).trigger("click");
    await flushPromises();
    expect(wrapper.find(".inline-warning").text()).toContain("Profile refused by relay");
    expect(wrapper.find(".inline-warning").text()).toContain("Review the reason");
    expect(wrapper.find(".inline-warning button").exists()).toBe(false);
    expect(button(translate("en", "finishOnboarding")).attributes("disabled")).toBeUndefined();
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
