import { enableAutoUnmount, flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "./api";
import Nip05Setup from "./Nip05Setup.vue";
import { nip05Status, nip05Text, verificationLabel } from "./nip05-copy";
import { defaultSettings, type AppState, type Delivery, type Language, type Nip05Document } from "./types";

vi.mock("./api", () => ({
  prepareNip05: vi.fn(),
  exportNip05: vi.fn(),
  checkNip05: vi.fn(),
  publishNip05: vi.fn(),
  skipNip05: vi.fn(),
  retry: vi.fn(),
  saveProfile: vi.fn(),
}));

enableAutoUnmount(afterEach);
const identifier = "garden-agency@agency.be";
const time = 1_800_000_000;
function fixture(): AppState {
  return {
    languageChosen: true,
    nip05: { setup: "not-started", identifier: null, checkedAt: null, status: "unchecked", message: null },
    identity: { publicKey: "ab".repeat(32), npub: "npub-public", locked: false, keyExported: true },
    profile: { name: "Broker", businessName: "Garden Agency", website: "https://agency.be/listings", phone: "", picture: null },
    settings: { ...defaultSettings(), language: "en" },
    termsAccepted: true,
    onboarded: true,
    listings: [],
    scan: null,
    changes: [],
    deliveries: [],
    previews: {},
    previewErrors: {},
  };
}
function matched(): AppState {
  const state = fixture();
  state.nip05 = { setup: "not-started", identifier, checkedAt: time, status: "match", message: null };
  return state;
}
function documentFor(address = identifier): Nip05Document {
  return {
    identifier: address,
    url: `https://${address.split("@")[1]}/.well-known/nostr.json`,
    json: JSON.stringify({ names: { [address.split("@")[0]]: "ab".repeat(32) } }, null, 2),
  };
}
function open(state = fixture(), language: Language = "en") {
  return mount(Nip05Setup, { props: { state, language, busy: false } });
}
function button(wrapper: VueWrapper, label: string) {
  return wrapper.findAll("button").find((item) => item.text() === label)!;
}
function expectNoWrites() {
  for (const [name, method] of Object.entries(api)) {
    if (name !== "prepareNip05") expect(method, name).not.toHaveBeenCalled();
  }
}
function deferred() {
  let resolve!: (document: Nip05Document) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<Nip05Document>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.useFakeTimers();
  vi.setSystemTime(time * 1000);
  vi.mocked(api.prepareNip05).mockImplementation(async (address) => documentFor(address));
});
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

describe("optional NIP-05 setup", () => {
  it("suggests an editable business slug and parsed domain without calling any API", async () => {
    const state = fixture();
    state.profile!.businessName = "L'Étude & Co";
    const wrapper = open(state);
    expect(wrapper.get("input").element.value).toBe("l-etude-co@agency.be");
    expect(wrapper.get("h2").attributes("tabindex")).toBeUndefined();
    expect(wrapper.attributes("aria-labelledby")).toBe(wrapper.get("h2").attributes("id"));
    expect(wrapper.get(".nip05-optional").text()).toBe("Optional");
    expect(wrapper.text()).toContain("not personal, business or legal verification");
    expect(wrapper.findAll("textarea").every((area) => area.attributes("readonly") !== undefined)).toBe(true);
    expect(wrapper.find('input[type="password"]').exists()).toBe(false);
    expect(api.prepareNip05).not.toHaveBeenCalled();
    await wrapper.get("input").setValue("custom@other.be");
    await wrapper.setProps({ state: { ...state, profile: { ...state.profile!, businessName: "New Agency" } } });
    expect(wrapper.get("input").element.value).toBe("custom@other.be");
    expect(api.prepareNip05).not.toHaveBeenCalled();
    expectNoWrites();
  });

  it("uses the scanned website fallback and updates untouched suggestions", async () => {
    const state = fixture();
    state.profile!.website = "not a url";
    const wrapper = mount(Nip05Setup, { props: { state, language: "en", busy: false, website: "https://scanned.be/homes?q=1" } });
    expect(wrapper.get("input").element.value).toBe("garden-agency@scanned.be");
    await wrapper.setProps({ website: "https://second.be/listings" });
    expect(wrapper.get("input").element.value).toBe("garden-agency@second.be");
    expect(api.prepareNip05).not.toHaveBeenCalled();
  });

  it("emits skip, check and close without writing or generating a file", async () => {
    const wrapper = open();
    await button(wrapper, "Skip for now").trigger("click");
    await button(wrapper, "Check live mapping").trigger("click");
    await button(wrapper, "Continue to review").trigger("click");
    expect(wrapper.emitted("skip")).toEqual([[]]);
    expect(wrapper.emitted("check")).toEqual([[identifier]]);
    expect(wrapper.emitted("close")).toEqual([[]]);
    expect(api.prepareNip05).not.toHaveBeenCalled();
    expectNoWrites();
  });

  it("generates only on request, provides read-only JSON and emits export separately", async () => {
    const wrapper = open();
    expect(button(wrapper, "Export JSON")).toBeUndefined();
    await button(wrapper, "Generate file").trigger("click");
    await flushPromises();
    expect(api.prepareNip05).toHaveBeenCalledExactlyOnceWith(identifier);
    const json = wrapper.get(".nip05-json");
    expect(json.attributes("readonly")).toBeDefined();
    expect((json.element as HTMLTextAreaElement).value).toBe(documentFor().json);
    expect(wrapper.text()).toContain("nostr.json");
    expect(wrapper.findAll("textarea").some((area) => area.element.value === documentFor().url)).toBe(true);
    expect(wrapper.text()).toContain("Do not overwrite");
    expect(wrapper.text()).toContain("HTTP 200");
    expect(wrapper.text()).toContain("no redirects");
    expect(wrapper.text()).toContain("Access-Control-Allow-Origin: *");
    expect(wrapper.text()).toContain("Not checked / not verified");
    await button(wrapper, "Export JSON").trigger("click");
    expect(wrapper.emitted("export")).toEqual([[identifier]]);
    expect(wrapper.emitted("publish")).toBeUndefined();
    expect(button(wrapper, "Publish identifier").attributes("disabled")).toBeDefined();
    expectNoWrites();
  });

  it("copies JSON with localized feedback and offers manual copy on clipboard failure", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const wrapper = open();
    await button(wrapper, "Generate file").trigger("click");
    await flushPromises();
    await button(wrapper, "Copy JSON").trigger("click");
    await flushPromises();
    expect(writeText).toHaveBeenCalledExactlyOnceWith(documentFor().json);
    expect(wrapper.text()).toContain("JSON copied");
    writeText.mockRejectedValueOnce(new Error("denied"));
    await button(wrapper, "Copy JSON").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("copy it manually");
    expectNoWrites();
  });

  it("shows native generation errors and permits an explicit retry without a loop", async () => {
    vi.mocked(api.prepareNip05).mockRejectedValueOnce("Native preparation failed");
    const wrapper = open();
    await button(wrapper, "Generate file").trigger("click");
    await flushPromises();
    expect(wrapper.get('[role="alert"]').text()).toBe("Native preparation failed");
    expect(wrapper.find(".nip05-json").exists()).toBe(false);
    expect(button(wrapper, "Generate file").attributes("disabled")).toBeUndefined();
    await vi.advanceTimersByTimeAsync(5000);
    expect(api.prepareNip05).toHaveBeenCalledOnce();
    await button(wrapper, "Generate file").trigger("click");
    await flushPromises();
    expect(wrapper.find(".nip05-json").exists()).toBe(true);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    expectNoWrites();
  });

  it.each(["input", "identity", "website", "business"])("discards pending and generated JSON when %s changes", async (source) => {
    const first = deferred();
    vi.mocked(api.prepareNip05).mockReturnValueOnce(first.promise);
    const state = fixture();
    const wrapper = open(state);
    await button(wrapper, "Generate file").trigger("click");
    expect(wrapper.attributes("aria-busy")).toBe("true");
    expect(button(wrapper, "Skip for now").attributes("disabled")).toBeUndefined();
    if (source === "input") await wrapper.get("input").setValue("other@agency.be");
    if (source === "identity") await wrapper.setProps({ state: { ...state, identity: { ...state.identity, publicKey: "cd".repeat(32) } } });
    if (source === "website") await wrapper.setProps({ website: "https://changed.be" });
    if (source === "business") await wrapper.setProps({ state: { ...state, profile: { ...state.profile!, businessName: "New Agency" } } });
    expect(wrapper.attributes("aria-busy")).toBe("false");
    first.resolve(documentFor());
    await flushPromises();
    expect(wrapper.find(".nip05-json").exists()).toBe(false);
    expect(api.prepareNip05).toHaveBeenCalledOnce();
    await button(wrapper, "Generate file").trigger("click");
    await flushPromises();
    expect(wrapper.find(".nip05-json").exists()).toBe(true);
    await wrapper.get("input").setValue("another@agency.be");
    expect(wrapper.find(".nip05-json").exists()).toBe(false);
    expect(button(wrapper, "Export JSON")).toBeUndefined();
    expectNoWrites();
  });

  it("ignores a stale error and does not finish a newer preparation prematurely", async () => {
    const old = deferred();
    const current = deferred();
    vi.mocked(api.prepareNip05).mockReturnValueOnce(old.promise).mockReturnValueOnce(current.promise);
    const wrapper = open();
    await button(wrapper, "Generate file").trigger("click");
    await wrapper.get("input").setValue("other@agency.be");
    await button(wrapper, "Generate file").trigger("click");
    old.reject(new Error("Old failure"));
    await flushPromises();
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper.attributes("aria-busy")).toBe("true");
    current.resolve(documentFor("other@agency.be"));
    await flushPromises();
    expect(wrapper.attributes("aria-busy")).toBe("false");
    expect(wrapper.get<HTMLTextAreaElement>(".nip05-json").element.value).toContain('"other"');
    expectNoWrites();
  });

  it("preserves preparation and JSON across unrelated state updates and check results", async () => {
    const pending = deferred();
    vi.mocked(api.prepareNip05).mockReturnValueOnce(pending.promise);
    const wrapper = open();
    await button(wrapper, "Generate file").trigger("click");
    await wrapper.setProps({ state: matched() });
    expect(wrapper.attributes("aria-busy")).toBe("true");
    pending.resolve(documentFor());
    await flushPromises();
    expect(wrapper.find(".nip05-json").exists()).toBe(true);
    const state = matched();
    state.nip05.checkedAt = time - 10;
    state.profile!.nip05 = identifier;
    await wrapper.setProps({ state });
    expect(wrapper.find(".nip05-json").exists()).toBe(true);
    expect(api.prepareNip05).toHaveBeenCalledOnce();
    expectNoWrites();
  });

  it("rejects preparation for another identifier", async () => {
    vi.mocked(api.prepareNip05).mockResolvedValueOnce(documentFor("other@agency.be"));
    const wrapper = open();
    await button(wrapper, "Generate file").trigger("click");
    await flushPromises();
    expect(wrapper.find(".nip05-json").exists()).toBe(false);
    expect(wrapper.get('[role="alert"]').text()).toContain("does not match");
  });

  it("shows check status and native messages only for the exact current candidate", async () => {
    const state = matched();
    state.nip05.status = "mismatch";
    state.nip05.message = "Different key at the domain";
    const wrapper = open(state);
    expect(wrapper.get(".nip05-status").text()).toContain("different public key");
    expect(wrapper.get(".nip05-status").text()).toContain(state.nip05.message);
    await wrapper.get("input").setValue("other@agency.be");
    expect(wrapper.get(".nip05-status").text()).toContain("Not checked / not verified");
    expect(wrapper.text()).not.toContain(state.nip05.message);
    expect(button(wrapper, "Publish identifier").attributes("disabled")).toBeDefined();
  });

  it("publishes a fresh exact match only by event, never by generation or check", async () => {
    const wrapper = open(matched());
    expect(wrapper.get(".nip05-status").text()).toContain("Domain matches / not published");
    await button(wrapper, "Publish identifier").trigger("click");
    expect(wrapper.emitted("publish")).toEqual([[identifier]]);
    expect(api.prepareNip05).not.toHaveBeenCalled();
    expectNoWrites();
  });

  it("expires checks while open and rechecks the exact 24-hour boundary at click time", async () => {
    const state = matched();
    state.nip05.checkedAt = time - 24 * 60 * 60;
    const wrapper = open(state);
    expect(button(wrapper, "Publish identifier").attributes("disabled")).toBeUndefined();
    vi.setSystemTime(time * 1000 + 1);
    await button(wrapper, "Publish identifier").trigger("click");
    expect(wrapper.emitted("publish")).toBeUndefined();
    expect(wrapper.get(".nip05-status").text()).toContain("Check expired");
    expect(button(wrapper, "Publish identifier").attributes("disabled")).toBeDefined();
    await wrapper.setProps({ state: matched() });
    expect(button(wrapper, "Publish identifier").attributes("disabled")).toBeUndefined();
    vi.setSystemTime((time + 24 * 60 * 60 + 1) * 1000);
    await vi.advanceTimersByTimeAsync(1000);
    expect(wrapper.get(".nip05-status").text()).toContain("Check expired");
    expectNoWrites();
  });

  it.each(["locked", "terms", "missing-time", "future-time", "missing-key"])("blocks publication for %s", (reason) => {
    const state = matched();
    if (reason === "locked") state.identity.locked = true;
    if (reason === "terms") state.termsAccepted = false;
    if (reason === "missing-time") state.nip05.checkedAt = null;
    if (reason === "future-time") state.nip05.checkedAt = time + 1;
    if (reason === "missing-key") state.identity.publicKey = null;
    const wrapper = open(state);
    expect(button(wrapper, "Publish identifier").attributes("disabled")).toBeDefined();
  });

  it.each(["failed", "pending-images"] as const)("shows %s profile errors and retries only the existing profile delivery", async (status) => {
    const state = matched();
    state.profile!.nip05 = identifier;
    state.deliveries = [
      { id: "profile-job", kind: "profile", status, title: "Profile", error: "Image server unavailable", eventId: null },
      { id: "listing-job", kind: "listing", status: "failed", title: "Listing", error: "Other error", eventId: null },
    ];
    const wrapper = open(state);
    expect(wrapper.text()).toContain("Image server unavailable");
    expect(wrapper.text()).toContain(status === "failed" ? "Profile delivery failed" : "waiting for images");
    expect(button(wrapper, "Publish identifier")).toBeUndefined();
    expect(wrapper.get(".nip05-status").text()).not.toContain("Domain linked to profile");
    await button(wrapper, "Retry existing profile delivery").trigger("click");
    expect(wrapper.emitted("retry")).toEqual([[["profile-job"]]]);
    expectNoWrites();
  });

  it("shows the accepted linked state only for the same published identifier and a fresh match", async () => {
    const state = matched();
    state.profile!.nip05 = identifier;
    state.deliveries = [{ id: "accepted", kind: "profile", status: "accepted", title: "Profile", error: null, eventId: "event" }];
    const wrapper = open(state);
    expect(wrapper.get(".nip05-status").text()).toContain("Domain linked to profile");
    expect(button(wrapper, "Publish identifier")).toBeUndefined();
    await button(wrapper, "Continue to review").trigger("click");
    expect(wrapper.emitted("close")).toEqual([[]]);
    await wrapper.setProps({ state: { ...state, profile: { ...state.profile!, nip05: "other@agency.be" } } });
    expect(wrapper.get(".nip05-status").text()).toContain("not published");
    expect(button(wrapper, "Publish identifier").attributes("disabled")).toBeUndefined();
  });

  it("never treats an imported unchecked claim as linked", () => {
    const state = fixture();
    state.profile!.nip05 = identifier;
    state.nip05 = { ...state.nip05, setup: "configured", identifier };
    const wrapper = open(state);
    expect(wrapper.get(".nip05-status").text()).toContain("Not checked / not verified");
    expect(button(wrapper, "Publish identifier").attributes("disabled")).toBeDefined();
    expect(verificationLabel(state, "en")).toBe("Not checked / not verified");
  });

  it("disables parent actions while busy but leaves skip visible", async () => {
    const wrapper = open(matched());
    await button(wrapper, "Generate file").trigger("click");
    await flushPromises();
    await wrapper.setProps({ busy: true });
    expect(button(wrapper, "Skip for now").exists()).toBe(true);
    expect(wrapper.findAll("button").every((item) => item.attributes("disabled") !== undefined)).toBe(true);
    expect(wrapper.get("input").attributes("disabled")).toBeDefined();
    expectNoWrites();
  });

  it("disables malformed input without invoking the API", async () => {
    const wrapper = open();
    await wrapper.get("input").setValue("name@https://agency.be/path");
    expect(wrapper.get("input").attributes("aria-invalid")).toBe("true");
    expect(button(wrapper, "Generate file").attributes("disabled")).toBeDefined();
    expect(button(wrapper, "Check live mapping").attributes("disabled")).toBeDefined();
    expect(api.prepareNip05).not.toHaveBeenCalled();
  });
});

describe("localized NIP-05 status for parent badges", () => {
  it.each(["nl", "fr", "en", "de"] as const)("renders %s copy and explicit skipped and unchecked labels", (language) => {
    const state = fixture();
    const wrapper = open(state, language);
    expect(wrapper.get("h2").text()).toBe(nip05Text("title", language));
    expect(verificationLabel(state, language)).toBe(nip05Text("unchecked", language));
    state.nip05.setup = "skipped";
    expect(verificationLabel(state, language)).toBe(nip05Text("skipped", language));
    for (const status of ["mismatch", "unavailable", "invalid", "stale"] as const) {
      state.nip05.setup = "not-started";
      state.nip05.status = status;
      expect(nip05Status(state, language)).toBe(nip05Text(status, language));
    }
  });

  it("does not label a fresh match published when profile equality or acceptance is missing", () => {
    const state = matched();
    expect(verificationLabel(state, "en")).toBe(nip05Text("mapped", "en"));
    state.profile!.nip05 = identifier;
    expect(verificationLabel(state, "en")).toBe(nip05Text("linked", "en"));
    const rejected: Delivery = { id: "rejected", kind: "profile", status: "rejected", title: "Profile", error: "Blocked", eventId: null };
    state.deliveries = [rejected];
    expect(verificationLabel(state, "en")).toBe(nip05Text("mapped", "en"));
    state.deliveries.unshift({ ...rejected, id: "accepted", status: "accepted", error: null });
    expect(verificationLabel(state, "en")).toBe(nip05Text("linked", "en"));
    state.nip05.checkedAt = time - 24 * 60 * 60 - 1;
    expect(verificationLabel(state, "en")).toBe(nip05Text("stale", "en"));
  });
});
