import { enableAutoUnmount, flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { nextTick, reactive } from "vue";
import * as api from "./api";
import IdentityHandoff from "./IdentityHandoff.vue";
import { identityHandoffCopy } from "./identity-handoff-copy";
import type { AppState, IdentityReveal, Language } from "./types";

vi.mock("./api", () => ({
  available: vi.fn(),
  revealIdentity: vi.fn(),
  exportKey: vi.fn(),
  publish: vi.fn(),
  saveProfile: vi.fn(),
}));

// Deliberately fake fixtures: no key generation or valid recovery mnemonic.
const identity = (): AppState["identity"] => ({
  publicKey: "a".repeat(64),
  npub: `npub1${"q".repeat(58)}`,
  locked: false,
  keyExported: false,
});
const words = Array.from({ length: 24 }, (_, index) => `fixture${String.fromCharCode(97 + index)}`);
const details = (): IdentityReveal => ({
  publicKey: identity().publicKey!,
  npub: identity().npub!,
  nsec: `nsec1${"q".repeat(58)}`,
  recoveryPhrase: words.join(" "),
});

const writeText = vi.fn();
enableAutoUnmount(afterEach);
beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(api.available).mockReturnValue(true);
  vi.mocked(api.revealIdentity).mockResolvedValue(details());
  writeText.mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  vi.spyOn(Storage.prototype, "setItem");
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
});
afterEach(() => {
  expect(api.exportKey).not.toHaveBeenCalled();
  expect(api.publish).not.toHaveBeenCalled();
  expect(api.saveProfile).not.toHaveBeenCalled();
  expect(Storage.prototype.setItem).not.toHaveBeenCalled();
  expect(console.log).not.toHaveBeenCalled();
  expect(console.warn).not.toHaveBeenCalled();
  expect(console.error).not.toHaveBeenCalled();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function setup(props: Partial<{
  identity: AppState["identity"];
  language: Language;
  disabled: boolean;
  active: boolean;
}> = {}) {
  return mount(IdentityHandoff, {
    props: { identity: identity(), language: "en", ...props },
    attachTo: document.body,
  });
}

function button(wrapper: VueWrapper, key: Parameters<typeof identityHandoffCopy>[1], language: Language = "en") {
  const found = wrapper.findAll("button").find((item) => item.text().replace(/\u2192$/, "").trim() === identityHandoffCopy(language, key));
  if (!found) throw new Error(`Missing handoff button: ${key}`);
  return found;
}

function masked(wrapper: VueWrapper) {
  expect(wrapper.find('[data-testid="private-key"]').exists()).toBe(false);
  expect(wrapper.find(".identity-handoff-words").exists()).toBe(false);
  expect(wrapper.html()).not.toContain(details().nsec);
  for (const word of words) expect(wrapper.html()).not.toContain(word);
}

async function reveal(wrapper: VueWrapper, language: Language = "en") {
  await button(wrapper, "reveal", language).trigger("click");
  await flushPromises();
}

function deferred() {
  let resolve!: (value: IdentityReveal) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<IdentityReveal>((yes, no) => { resolve = yes; reject = no; });
  vi.mocked(api.revealIdentity).mockReturnValueOnce(promise);
  return { resolve, reject };
}

describe("focused identity handoff", () => {
  it("starts masked without API, clipboard, focus, terms, or publication side effects", async () => {
    const before = document.activeElement;
    const wrapper = setup();
    await nextTick();
    masked(wrapper);
    expect(wrapper.get('[data-testid="public-key"]').text()).toBe(identity().npub);
    expect(wrapper.findAll(".identity-handoff-mask")).toHaveLength(2);
    expect(wrapper.findAll("input, textarea, form, a")).toHaveLength(0);
    expect(wrapper.text()).not.toContain("CC0");
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "storage"));
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "backupWarning"));
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "timeout"));
    expect(document.activeElement).toBe(before);
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(writeText).not.toHaveBeenCalled();
    expect(wrapper.emitted()).toEqual({});
  });

  it("reveals only on explicit request, rendering the actual ordered 24 words and selectable nsec", async () => {
    const wrapper = setup();
    const original = Object.freeze(wrapper.props("identity"));
    await reveal(wrapper);
    expect(api.revealIdentity).toHaveBeenCalledExactlyOnceWith(original.publicKey);
    expect(wrapper.get('[data-testid="private-key"]').text()).toBe(details().nsec);
    const items = wrapper.findAll(".identity-handoff-words li");
    expect(items).toHaveLength(24);
    items.forEach((item, index) => expect(item.text()).toBe(`${index + 1}${words[index]}`));
    expect(button(wrapper, "hide").attributes("aria-expanded")).toBe("true");
    expect(wrapper.findAll("button").some((item) => /copy/i.test(item.text()) && item.text() !== identityHandoffCopy("en", "copy"))).toBe(false);
    expect(wrapper.props("identity")).toEqual(identity());
    expect(wrapper.emitted()).not.toHaveProperty("export");
    expect(wrapper.emitted()).not.toHaveProperty("continue");
    expect(writeText).not.toHaveBeenCalled();
    await button(wrapper, "hide").trigger("click");
    masked(wrapper);
  });

  it("shows the legacy/imported phrase-unavailable message without invented words", async () => {
    vi.mocked(api.revealIdentity).mockResolvedValue({ ...details(), recoveryPhrase: null });
    const wrapper = setup();
    expect(wrapper.text()).not.toContain(identityHandoffCopy("en", "unavailablePhrase"));
    await reveal(wrapper);
    expect(wrapper.get('[data-testid="private-key"]').text()).toBe(details().nsec);
    expect(wrapper.find(".identity-handoff-words").exists()).toBe(false);
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "unavailablePhrase"));
    expect(wrapper.findAll(".identity-handoff-mask")).toHaveLength(0);
  });

  it("emits export without marking success, and allows Continue only after parent-confirmed backup", async () => {
    const wrapper = setup();
    await button(wrapper, "continue").trigger("click");
    expect(wrapper.emitted("continue")).toBeUndefined();
    await reveal(wrapper);
    await button(wrapper, "backup").trigger("click");
    masked(wrapper);
    expect(wrapper.emitted("export")).toEqual([[]]);
    expect(wrapper.props("identity").keyExported).toBe(false);
    expect(button(wrapper, "continue").element.matches(":disabled")).toBe(true);
    await wrapper.setProps({ identity: { ...identity(), keyExported: true } });
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "backupSaved"));
    expect(wrapper.emitted("continue")).toBeUndefined();
    await reveal(wrapper);
    await button(wrapper, "continue").trigger("click");
    masked(wrapper);
    expect(wrapper.emitted("continue")).toEqual([[]]);
    await button(wrapper, "back").trigger("click");
    expect(wrapper.emitted("back")).toEqual([[]]);
    expect(writeText).not.toHaveBeenCalled();
  });

  it("requires unlock even when a backup already exists", async () => {
    const wrapper = setup({ identity: { ...identity(), locked: true, keyExported: true } });
    masked(wrapper);
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "locked"));
    expect(wrapper.findAll("button").some((item) => item.text() === identityHandoffCopy("en", "reveal"))).toBe(false);
    await button(wrapper, "backup").trigger("click");
    await button(wrapper, "continue").trigger("click");
    await button(wrapper, "unlock").trigger("click");
    expect(wrapper.emitted("unlock")).toEqual([[]]);
    expect(wrapper.emitted("export")).toBeUndefined();
    expect(wrapper.emitted("continue")).toBeUndefined();
    expect(api.revealIdentity).not.toHaveBeenCalled();
  });

  it.each([{ disabled: true }, { active: false }])("blocks all normal actions when %j", async (props) => {
    const wrapper = setup({ ...props, identity: { ...identity(), keyExported: true } });
    for (const control of wrapper.findAll("button")) {
      expect(control.element.matches(":disabled")).toBe(true);
      await control.trigger("click");
    }
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(writeText).not.toHaveBeenCalled();
    for (const event of ["export", "continue", "back", "unlock"]) expect(wrapper.emitted(event)).toBeUndefined();
    await wrapper.setProps({ identity: { ...identity(), locked: true } });
    await button(wrapper, "unlock").trigger("click");
    expect(wrapper.emitted("unlock")).toBeUndefined();
  });

  it("guards desktop-only actions in the browser without preventing public copy", async () => {
    vi.mocked(api.available).mockReturnValue(false);
    const wrapper = setup();
    await reveal(wrapper);
    await button(wrapper, "backup").trigger("click");
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "desktopOnly"));
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(wrapper.emitted("export")).toBeUndefined();
    await button(wrapper, "copy").trigger("click");
    expect(writeText).toHaveBeenCalledExactlyOnceWith(identity().npub);
    await wrapper.setProps({ identity: { ...identity(), locked: true } });
    await button(wrapper, "unlock").trigger("click");
    expect(wrapper.emitted("unlock")).toBeUndefined();
  });

  it("handles an absent identity without requesting or inventing keys", async () => {
    const wrapper = setup({ identity: { publicKey: null, npub: null, locked: false, keyExported: false } });
    await reveal(wrapper);
    await button(wrapper, "copy").trigger("click");
    await button(wrapper, "backup").trigger("click");
    masked(wrapper);
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "missingPublic"));
    expect(api.revealIdentity).not.toHaveBeenCalled();
    expect(writeText).not.toHaveBeenCalled();
    expect(wrapper.emitted("export")).toBeUndefined();
  });
});

describe("short-lived private details", () => {
  const boundaries = ["hide", "identity", "same-key identity", "npub", "locked", "disabled", "inactive", "blur", "hidden", "back", "export", "continue"] as const;
  type Boundary = typeof boundaries[number];

  async function cross(wrapper: VueWrapper<InstanceType<typeof IdentityHandoff>>, boundary: Boundary) {
    if (boundary === "hide") await button(wrapper, "hide").trigger("click");
    else if (boundary === "identity") await wrapper.setProps({ identity: { ...identity(), publicKey: "b".repeat(64), npub: `npub1${"p".repeat(58)}` } });
    else if (boundary === "same-key identity") await wrapper.setProps({ identity: { ...wrapper.props("identity") } });
    else if (boundary === "npub") await wrapper.setProps({ identity: { ...identity(), npub: `npub1${"p".repeat(58)}` } });
    else if (boundary === "locked") await wrapper.setProps({ identity: { ...identity(), locked: true } });
    else if (boundary === "disabled") await wrapper.setProps({ disabled: true });
    else if (boundary === "inactive") await wrapper.setProps({ active: false });
    else if (boundary === "blur") window.dispatchEvent(new Event("blur"));
    else if (boundary === "hidden") {
      vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
      document.dispatchEvent(new Event("visibilitychange"));
    } else await button(wrapper, boundary === "export" ? "backup" : boundary).trigger("click");
    await nextTick();
  }

  it.each(boundaries)("clears displayed private data on %s", async (boundary) => {
    const wrapper = setup({ identity: { ...identity(), keyExported: true } });
    await reveal(wrapper);
    await cross(wrapper, boundary);
    masked(wrapper);
  });

  it.each(boundaries)("rejects a late reveal after %s, even after returning to the same identity", async (boundary) => {
    const wrapper = setup({ identity: { ...identity(), keyExported: true } });
    const request = deferred();
    await button(wrapper, "reveal").trigger("click");
    expect(wrapper.get(".identity-handoff-private").attributes("aria-busy")).toBe("true");
    await cross(wrapper, boundary);
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    await wrapper.setProps({ identity: { ...identity(), keyExported: true }, disabled: false, active: true });
    request.resolve(details());
    await flushPromises();
    masked(wrapper);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper.get(".identity-handoff-private").attributes("aria-busy")).toBe("false");
  });

  it("rejects an older result without clearing a newer same-key reveal or its timer", async () => {
    vi.useFakeTimers();
    const wrapper = setup();
    const old = deferred();
    await button(wrapper, "reveal").trigger("click");
    await button(wrapper, "hide").trigger("click");
    const current = deferred();
    await button(wrapper, "reveal").trigger("click");
    old.resolve(details());
    await flushPromises();
    masked(wrapper);
    expect(wrapper.get(".identity-handoff-private").attributes("aria-busy")).toBe("true");
    const fresh = { ...details(), nsec: `nsec1${"p".repeat(58)}` };
    current.resolve(fresh);
    await flushPromises();
    expect(wrapper.get('[data-testid="private-key"]').text()).toBe(fresh.nsec);
    await vi.advanceTimersByTimeAsync(59_999);
    expect(wrapper.find('[data-testid="private-key"]').exists()).toBe(true);
    await vi.advanceTimersByTimeAsync(1);
    masked(wrapper);
  });

  it("hides after exactly 60 seconds and gives a new reveal its own full lifetime", async () => {
    vi.useFakeTimers();
    const wrapper = setup();
    await reveal(wrapper);
    expect(vi.getTimerCount()).toBe(1);
    await vi.advanceTimersByTimeAsync(30_000);
    await button(wrapper, "hide").trigger("click");
    expect(vi.getTimerCount()).toBe(0);
    await reveal(wrapper);
    await vi.advanceTimersByTimeAsync(59_999);
    expect(wrapper.find('[data-testid="private-key"]').exists()).toBe(true);
    await vi.advanceTimersByTimeAsync(1);
    masked(wrapper);
    expect(vi.getTimerCount()).toBe(0);
    expect(api.revealIdentity).toHaveBeenCalledTimes(2);
  });

  it.each(["resolve", "reject"] as const)("ignores %s after unmount and removes privacy listeners", async (outcome) => {
    const removeWindow = vi.spyOn(window, "removeEventListener");
    const removeDocument = vi.spyOn(document, "removeEventListener");
    const wrapper = setup();
    const request = deferred();
    await button(wrapper, "reveal").trigger("click");
    wrapper.unmount();
    if (outcome === "resolve") request.resolve(details());
    else request.reject(new Error(details().nsec));
    await flushPromises();
    expect(document.body.textContent).not.toContain(details().nsec);
    expect(removeWindow).toHaveBeenCalledWith("blur", expect.any(Function));
    expect(removeDocument).toHaveBeenCalledWith("visibilitychange", expect.any(Function));
    for (const event of ["export", "continue", "back", "unlock"]) expect(wrapper.emitted(event)).toBeUndefined();
  });

  it("clears the reveal timer on unmount", async () => {
    vi.useFakeTimers();
    const wrapper = setup();
    await reveal(wrapper);
    expect(vi.getTimerCount()).toBe(1);
    wrapper.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("observes in-place key and lock changes, not just replacement objects", async () => {
    const state = reactive(identity());
    const wrapper = setup({ identity: state });
    await reveal(wrapper);
    state.locked = true;
    await nextTick();
    masked(wrapper);
    state.locked = false;
    await nextTick();
    const request = deferred();
    await button(wrapper, "reveal").trigger("click");
    state.publicKey = "b".repeat(64);
    state.publicKey = identity().publicKey;
    request.resolve(details());
    await flushPromises();
    masked(wrapper);
  });

  it("does not reveal while the document is hidden", async () => {
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    const wrapper = setup();
    await reveal(wrapper);
    expect(api.revealIdentity).not.toHaveBeenCalled();
    masked(wrapper);
  });
});

describe("safe validation and public-only clipboard", () => {
  const malformed: unknown[] = [
    null, undefined, "private payload", [], {},
    { ...details(), publicKey: "b".repeat(64) },
    { ...details(), npub: `npub1${"p".repeat(58)}` },
    { ...details(), nsec: null },
    { ...details(), nsec: "not-a-private-key" },
    { ...details(), nsec: `nsec1${"q".repeat(57)}` },
    { ...details(), nsec: `nsec1${"i".repeat(58)}` },
    { ...details(), recoveryPhrase: undefined },
    { ...details(), recoveryPhrase: 24 },
    { ...details(), recoveryPhrase: "" },
    { ...details(), recoveryPhrase: words.slice(0, 23).join(" ") },
    { ...details(), recoveryPhrase: [...words, "extra"].join(" ") },
    { ...details(), recoveryPhrase: [...words.slice(0, 23), "<script>"].join(" ") },
  ];

  it.each(malformed.map((value, index) => ({ index, value })))("rejects malformed or mismatched response $index without exposing it", async ({ value }) => {
    vi.mocked(api.revealIdentity).mockResolvedValueOnce(value as IdentityReveal);
    const wrapper = setup();
    await reveal(wrapper);
    masked(wrapper);
    expect(wrapper.get('[role="alert"]').text()).toBe(identityHandoffCopy("en", "revealError"));
    expect(wrapper.html()).not.toContain("<script>");
  });

  it("accepts whitespace-separated 24-word phrase shape without inventing or validating words", async () => {
    vi.mocked(api.revealIdentity).mockResolvedValueOnce({ ...details(), recoveryPhrase: `  ${words.join("\n \t")}  ` });
    const wrapper = setup();
    await reveal(wrapper);
    expect(wrapper.findAll(".identity-handoff-words li")).toHaveLength(24);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
  });

  it("shows generic errors, supports retry, and ignores stale errors after hiding", async () => {
    vi.mocked(api.revealIdentity).mockRejectedValueOnce(new Error(`${details().nsec} ${details().recoveryPhrase}`));
    const wrapper = setup();
    await reveal(wrapper);
    masked(wrapper);
    expect(wrapper.get('[role="alert"]').text()).toBe(identityHandoffCopy("en", "revealError"));
    await reveal(wrapper);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    await button(wrapper, "hide").trigger("click");
    const request = deferred();
    await button(wrapper, "reveal").trigger("click");
    await button(wrapper, "hide").trigger("click");
    request.reject(new Error(details().nsec));
    await flushPromises();
    masked(wrapper);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
  });

  it("copies only the public npub and does not hide or copy revealed secrets", async () => {
    const wrapper = setup();
    await reveal(wrapper);
    await button(wrapper, "copy").trigger("click");
    await flushPromises();
    expect(writeText).toHaveBeenCalledExactlyOnceWith(identity().npub);
    expect(wrapper.text()).toContain(identityHandoffCopy("en", "copied"));
    expect(wrapper.find('[data-testid="private-key"]').exists()).toBe(true);
    for (const event of ["export", "continue", "back", "unlock"]) expect(wrapper.emitted(event)).toBeUndefined();
  });

  it.each(["missing", "rejected"] as const)("handles %s clipboard with a safe error", async (kind) => {
    if (kind === "missing") vi.stubGlobal("navigator", {});
    else writeText.mockRejectedValueOnce(new Error(details().nsec));
    const wrapper = setup();
    await button(wrapper, "copy").trigger("click");
    await flushPromises();
    expect(wrapper.get('[role="status"]').text()).toBe(identityHandoffCopy("en", "copyError"));
    masked(wrapper);
    expect(api.revealIdentity).not.toHaveBeenCalled();
  });

  it("does not restore stale clipboard feedback after identity reset", async () => {
    let finish!: () => void;
    writeText.mockReturnValueOnce(new Promise<void>((resolve) => { finish = resolve; }));
    const wrapper = setup();
    await button(wrapper, "copy").trigger("click");
    await wrapper.setProps({ identity: identity() });
    finish();
    await flushPromises();
    expect(wrapper.text()).not.toContain(identityHandoffCopy("en", "copied"));
  });
});

describe("complete localized handoff", () => {
  it.each(["en", "nl", "fr", "de"] as const)("localizes headings, actions, warnings, legacy state and errors in %s", async (language) => {
    const wrapper = setup({ language });
    const copy = (key: Parameters<typeof identityHandoffCopy>[1]) => identityHandoffCopy(language, key);
    expect(wrapper.get(".identity-handoff").attributes("lang")).toBe(language);
    expect(wrapper.get("h2").text()).toBe(copy("heading"));
    expect(wrapper.get("h2").attributes("id")).toBe(wrapper.get(".identity-handoff").attributes("aria-labelledby"));
    for (const key of ["eyebrow", "intro", "publicKey", "publicHelp", "privateHeading", "privateHelp", "privateKey", "phrase", "masked", "storage", "timeout", "backupWarning", "backupNeeded", "nextHelp"] as const) {
      expect(wrapper.text()).toContain(copy(key));
    }
    for (const key of ["copy", "reveal", "backup", "back", "continue"] as const) {
      expect(button(wrapper, key, language).attributes("type")).toBe("button");
    }
    vi.mocked(api.revealIdentity).mockResolvedValueOnce({ ...details(), recoveryPhrase: null });
    await reveal(wrapper, language);
    expect(wrapper.text()).toContain(copy("unavailablePhrase"));
    await button(wrapper, "hide", language).trigger("click");
    vi.mocked(api.revealIdentity).mockRejectedValueOnce(new Error(details().nsec));
    await reveal(wrapper, language);
    expect(wrapper.get('[role="alert"]').text()).toBe(copy("revealError"));
    await wrapper.setProps({ identity: { ...identity(), locked: true } });
    expect(wrapper.text()).toContain(copy("locked"));
    expect(button(wrapper, "unlock", language).exists()).toBe(true);
  });

  it("updates existing error copy when the language changes", async () => {
    vi.mocked(api.revealIdentity).mockRejectedValueOnce(new Error(details().nsec));
    const wrapper = setup();
    await reveal(wrapper);
    await wrapper.setProps({ language: "fr" });
    expect(wrapper.get('[role="alert"]').text()).toBe(identityHandoffCopy("fr", "revealError"));
  });
});
