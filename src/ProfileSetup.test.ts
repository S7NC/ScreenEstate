import { enableAutoUnmount, flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { defineComponent, nextTick, ref, shallowRef } from "vue";
import * as api from "./api";
import ProfileFields from "./ProfileFields.vue";
import ProfileSetup from "./ProfileSetup.vue";
import { profileCopy } from "./profile-copy";
import { profileSetupCopy } from "./profile-setup-copy";
import type { Language, PictureAttachment, Profile } from "./types";

vi.mock("./api", () => ({
  selectProfilePicture: vi.fn(),
  saveProfile: vi.fn(),
  publish: vi.fn(),
}));

enableAutoUnmount(afterEach);
beforeEach(() => vi.resetAllMocks());
afterEach(() => {
  expect(api.saveProfile).not.toHaveBeenCalled();
  expect(api.publish).not.toHaveBeenCalled();
});

const picture: PictureAttachment = {
  id: "local-logo",
  name: "agency.png",
  preview: "data:image/png;base64,aGVsbG8=",
};

const invalidLinks = [
  "http://agency.be", "HTTP://agency.be", "http://agency.be:443",
  "ftp://agency.be", "mailto:ada@agency.be", "javascript:alert(1)",
  "file:///private/site", "/relative/path", "not a website", "https://", "nonsense",
  "https://agency.be:8443/path", "https://agency.be:80", "https://agency.be:0",
  "https://agency.be/path#top", "https://agency.be/path#",
  "https://user:password@agency.be", "https://user@agency.be",
  "https://@agency.be", "https://:@agency.be",
  "https://agency.be/a b", "https://agency.be/a\tb", "https://agency.be/a\nb",
  "https://agency.be/a\u0000b", "https://agency.be/a\u007fb", "https://agency.be/a\u0085b",
  "https://agency.be\\path", "https://agency.be\\@other.be",
  `https://agency.be/${"a".repeat(2048)}`,
  `https://agency.be/${"\u00e9".repeat(1024)}`,
  "https://127.0.0.1", "https://[::1]", "https://localhost", "https://intranet",
  "https://agency.localhost", "https://agency.local", "https://agency.internal",
  "https://agency.invalid", "https://agency.test", "https://agency.example",
  "https://agency.onion", "https://agency.home", "https://agency.arpa",
  "https://agency.be.", "https://bad_name.be", "https://-agency.be", "https://agency-.be",
  `https://${"a".repeat(64)}.be`,
  `https://${`${"a".repeat(63)}.`.repeat(4)}be`,
];

function setup(options: {
  profile?: Partial<Profile>;
  attachment?: PictureAttachment | null;
  language?: Language;
  disabled?: boolean;
} = {}) {
  const profile = shallowRef<Profile>({
    name: "Ada",
    businessName: "Canal Agency",
    website: "https://agency.be",
    phone: "+32 12345678",
    picture: "https://agency.be/old-logo.png",
    nip05: "ada@agency.be",
    ...options.profile,
  });
  const attachment = shallowRef(options.attachment ?? null);
  const language = ref<Language>(options.language ?? "en");
  const disabled = ref(options.disabled ?? false);
  const back = vi.fn();
  const complete = vi.fn();
  const selecting = vi.fn();
  const wrapper = mount(defineComponent({
    components: { ProfileSetup },
    setup: () => ({ profile, attachment, language, disabled, back, complete, selecting }),
    template: `<ProfileSetup v-model="profile" v-model:attachment="attachment"
      :language="language" :disabled="disabled"
      upload-destination="https://user:password@images.example/upload?token=secret"
      @back="back" @complete="complete" @selecting="selecting" />`,
  }), { attachTo: document.body });
  return { wrapper, profile, attachment, language, disabled, back, complete, selecting };
}

function button(wrapper: VueWrapper, text: string) {
  const result = wrapper.findAll("button").find((item) => item.text() === text);
  if (!result) throw new Error(`Button not found: ${text}`);
  return result;
}

async function submit(wrapper: VueWrapper) {
  await wrapper.get("form").trigger("submit");
  await nextTick();
}

async function toPicture(wrapper: VueWrapper) {
  await submit(wrapper);
  await submit(wrapper);
  await submit(wrapper);
}

function deferredSelection() {
  let resolve!: (value: PictureAttachment | null) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<PictureAttachment | null>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  vi.mocked(api.selectProfilePicture).mockReturnValueOnce(promise);
  return { resolve, reject };
}

describe("four-screen profile setup", () => {
  it("owns one form, focuses each field, and preserves unrelated profile data through identity handoff", async () => {
    const state = setup();
    const original = Object.freeze(state.profile.value);
    expect(state.wrapper.findAll("form")).toHaveLength(1);
    expect(state.wrapper.get("form").attributes("novalidate")).toBeDefined();
    const fields = [
      ["name", "Grace", "name"],
      ["business", "Garden Agency", "businessName"],
      ["website", "agency.be/contact", "website"],
    ] as const;
    for (const [index, [name, value, field]] of fields.entries()) {
      expect(state.wrapper.getComponent(ProfileFields).props("field")).toBe(field);
      expect(state.wrapper.get('[role="status"]').text()).toBe(`Profile ${index + 1} of 4`);
      expect(state.wrapper.findAll("input")).toHaveLength(1);
      const input = state.wrapper.get(`input[name="${name}"]`);
      expect(document.activeElement).toBe(input.element);
      expect(input.element.closest("label")?.textContent?.trim()).not.toBe("");
      await input.setValue(value);
      // The form's submit path handles both Enter and the primary button.
      await submit(state.wrapper);
    }
    expect(state.wrapper.getComponent(ProfileFields).props("field")).toBe("picture");
    expect(state.wrapper.get('[role="status"]').text()).toBe("Profile 4 of 4");
    expect(document.activeElement).toBe(button(state.wrapper, "Choose an image").element);
    expect(state.wrapper.find("input").exists()).toBe(false);
    expect(state.wrapper.find("img").exists()).toBe(false);
    expect(state.wrapper.get('button[type="submit"]').text().replace(/\u2192$/, "").trim()).toBe("Secure identity key");
    expect(state.complete).not.toHaveBeenCalled();
    await submit(state.wrapper);
    expect(state.complete).toHaveBeenCalledExactlyOnceWith();
    expect(state.profile.value).toEqual({
      ...original,
      name: "Grace",
      businessName: "Garden Agency",
      website: "https://agency.be/contact",
    });
    expect(state.attachment.value).toBeNull();
    expect(original.name).toBe("Ada");
    expect(api.selectProfilePicture).not.toHaveBeenCalled();
  });

  it("keeps Back internal except on the first screen and retains draft edits", async () => {
    const state = setup();
    await button(state.wrapper, "Back").trigger("click");
    expect(state.back).toHaveBeenCalledExactlyOnceWith();
    await state.wrapper.get("input").setValue("New name");
    await submit(state.wrapper);
    await button(state.wrapper, "Back").trigger("click");
    expect(state.wrapper.get("input").element.value).toBe("New name");
    expect(document.activeElement).toBe(state.wrapper.get("input").element);
    expect(state.back).toHaveBeenCalledOnce();
    expect(state.complete).not.toHaveBeenCalled();
  });

  it("blocks blank or whitespace-only required fields with associated localized errors", async () => {
    const state = setup({ profile: { name: "", businessName: "", website: "" } });
    for (const [name, error, replacement] of [
      ["name", "nameRequired", "Ada"],
      ["business", "businessRequired", "Canal Agency"],
      ["website", "websiteInvalid", "https://agency.be"],
    ] as const) {
      const input = state.wrapper.get(`input[name="${name}"]`);
      await input.setValue("   ");
      await submit(state.wrapper);
      expect(input.attributes("aria-invalid")).toBe("true");
      const alert = state.wrapper.get('[role="alert"]');
      expect(alert.text()).toBe(profileSetupCopy("en", error));
      expect(input.attributes("aria-describedby")?.split(" ")).toContain(alert.attributes("id"));
      expect(document.activeElement).toBe(input.element);
      await input.setValue(replacement);
      expect(state.wrapper.find('[role="alert"]').exists()).toBe(false);
      expect(input.attributes("aria-invalid")).toBeUndefined();
      await submit(state.wrapper);
    }
    expect(state.complete).not.toHaveBeenCalled();
    await submit(state.wrapper);
    expect(state.complete).toHaveBeenCalledOnce();
  });

  it.each(invalidLinks)("rejects a backend-invalid website: %s", async (website) => {
    const state = setup({ profile: { website } });
    await submit(state.wrapper);
    await submit(state.wrapper);
    await submit(state.wrapper);
    expect(state.wrapper.get('input[name="website"]').attributes("aria-invalid")).toBe("true");
    expect(state.wrapper.get('[role="alert"]').text()).toBe(profileSetupCopy("en", "websiteInvalid"));
    expect(state.profile.value.website).toBe(website);
    expect(state.complete).not.toHaveBeenCalled();
  });

  it.each([
    ["agency.be", "https://agency.be"],
    ["agency.be:443/listings?q=home", "https://agency.be:443/listings?q=home"],
    ["//agency.be/path", "https://agency.be/path"],
    [" https://agency.be/path ", "https://agency.be/path"],
    ["HTTPS://agency.be", "https://agency.be"],
    [" hTtPs://agency.be:443/Listing.PNG?q=%23home ", "https://agency.be:443/Listing.PNG?q=%23home"],
  ])("normalizes sensible website input %s to %s", async (website, expected) => {
    const state = setup({ profile: { website } });
    await toPicture(state.wrapper);
    expect(state.wrapper.getComponent(ProfileFields).props("field")).toBe("picture");
    expect(state.profile.value.website).toBe(expected);
    expect(state.wrapper.find('[role="alert"]').exists()).toBe(false);
  });

  it.each([
    "agency.be:8443/path", "agency.be/path#top", "agency.be/path#",
    "//agency.be:80", "//user:password@agency.be", "//agency.be/#top",
  ])("does not normalize away forbidden website URL semantics: %s", async (website) => {
    const state = setup({ profile: { website } });
    await toPicture(state.wrapper);
    expect(state.wrapper.get('input[name="website"]').attributes("aria-invalid")).toBe("true");
    expect(state.profile.value.website).toBe(website);
    expect(state.complete).not.toHaveBeenCalled();
  });

  it("accepts and preserves URLs at the backend's 2048-byte limit", async () => {
    const prefix = "https://agency.be/";
    const website = prefix + "a".repeat(2048 - prefix.length);
    const pictureUrl = prefix + "\u00e9".repeat((2048 - prefix.length) / 2);
    expect(new TextEncoder().encode(pictureUrl)).toHaveLength(2048);
    const state = setup({ profile: { website, picture: pictureUrl } });
    await toPicture(state.wrapper);
    await submit(state.wrapper);
    expect(state.complete).toHaveBeenCalledOnce();
    expect(state.profile.value.website).toBe(website);
    expect(state.profile.value.picture).toBe(pictureUrl);
  });

  it("revalidates prior screens when the parent replaces the draft before completion", async () => {
    const state = setup({ attachment: picture });
    await toPicture(state.wrapper);
    state.profile.value = { ...state.profile.value, businessName: " " };
    await nextTick();
    await button(state.wrapper, "Skip image").trigger("click");
    expect(state.wrapper.get('input[name="business"]').attributes("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(state.wrapper.get("input").element);
    expect(state.attachment.value).toEqual(picture);
    expect(state.profile.value.picture).toBe("https://agency.be/old-logo.png");
    expect(state.complete).not.toHaveBeenCalled();
  });
});

describe("optional image and picker protections", () => {
  it("explicit Skip clears both the attachment and prior picture, but preserves all other data", async () => {
    const state = setup({ attachment: picture });
    const original = Object.freeze(state.profile.value);
    await toPicture(state.wrapper);
    expect(state.wrapper.get("img").attributes("src")).toBe(picture.preview);
    await button(state.wrapper, "Skip image").trigger("click");
    expect(state.attachment.value).toBeNull();
    expect(state.profile.value).toEqual({ ...original, picture: null });
    expect(state.complete).toHaveBeenCalledExactlyOnceWith();
  });

  it("Secure identity key preserves the selected attachment and does not upload it", async () => {
    const state = setup();
    const source = state.profile.value;
    await toPicture(state.wrapper);
    vi.mocked(api.selectProfilePicture).mockResolvedValueOnce(picture);
    await button(state.wrapper, "Choose an image").trigger("click");
    await flushPromises();
    expect(state.attachment.value).toEqual(picture);
    expect(state.profile.value).toBe(source);
    await submit(state.wrapper);
    expect(state.complete).toHaveBeenCalledOnce();
    expect(state.attachment.value).toEqual(picture);
    expect(state.profile.value).toBe(source);
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
  });

  it("allows completion with no image, and validates links without loading them", async () => {
    const state = setup({ profile: { picture: null } });
    await toPicture(state.wrapper);
    await button(state.wrapper, "Use an image link").trigger("click");
    await state.wrapper.get("input").setValue("javascript:alert(1)");
    await submit(state.wrapper);
    expect(state.wrapper.get('[role="alert"]').text()).toBe(profileSetupCopy("en", "pictureInvalid"));
    expect(state.complete).not.toHaveBeenCalled();
    await state.wrapper.get("input").setValue("https://images.agency.be/logo.png");
    expect(state.wrapper.find("[src]").exists()).toBe(false);
    await submit(state.wrapper);
    expect(state.complete).toHaveBeenCalledOnce();
    await state.wrapper.get("input").setValue("");
    await submit(state.wrapper);
    expect(state.profile.value.picture).toBeNull();
    expect(state.complete).toHaveBeenCalledTimes(2);
  });

  it.each(invalidLinks)("rejects a backend-invalid picture URL without changing the draft: %s", async (pictureUrl) => {
    const state = setup({ profile: { picture: pictureUrl } });
    await toPicture(state.wrapper);
    await submit(state.wrapper);
    expect(state.wrapper.get('[role="alert"]').text()).toBe(profileSetupCopy("en", "pictureInvalid"));
    expect(state.profile.value.picture).toBe(pictureUrl);
    expect(state.complete).not.toHaveBeenCalled();
    expect(state.wrapper.find("[src]").exists()).toBe(false);
  });

  it.each([
    [" https://images.agency.be/logo.png ", "https://images.agency.be/logo.png"],
    ["HTTPS://images.agency.be/Logo.PNG", "https://images.agency.be/Logo.PNG"],
    [" hTtPs://images.agency.be:443/logo.png?size=large ", "https://images.agency.be:443/logo.png?size=large"],
  ])("persists the trimmed/normalized picture URL %s as %s before completing", async (pictureUrl, expected) => {
    const state = setup({ profile: { picture: pictureUrl } });
    const original = Object.freeze(state.profile.value);
    state.complete.mockImplementation(() => {
      expect(state.profile.value.picture).toBe(expected);
    });
    await toPicture(state.wrapper);
    await submit(state.wrapper);
    expect(state.complete).toHaveBeenCalledExactlyOnceWith();
    expect(state.profile.value).toEqual({ ...original, picture: expected });
    expect(state.wrapper.find("[src]").exists()).toBe(false);
  });

  it("clears a link validation error when a local image is selected instead", async () => {
    const state = setup({ profile: { picture: "invalid-link" } });
    await toPicture(state.wrapper);
    await submit(state.wrapper);
    expect(state.wrapper.get('[role="alert"]').text()).toBe(profileSetupCopy("en", "pictureInvalid"));
    vi.mocked(api.selectProfilePicture).mockResolvedValueOnce(picture);
    await button(state.wrapper, "Choose an image").trigger("click");
    await flushPromises();
    expect(state.wrapper.find('[role="alert"]').exists()).toBe(false);
    await submit(state.wrapper);
    expect(state.complete).toHaveBeenCalledOnce();
    expect(state.attachment.value).toEqual(picture);
  });

  it("locks navigation, submission, skip, and picker controls while selecting", async () => {
    const state = setup();
    await toPicture(state.wrapper);
    const request = deferredSelection();
    await button(state.wrapper, "Choose an image").trigger("click");
    expect(state.wrapper.get("form").attributes("aria-busy")).toBe("true");
    for (const control of state.wrapper.findAll("button, input")) {
      expect(control.element.matches(":disabled")).toBe(true);
    }
    await submit(state.wrapper);
    await button(state.wrapper, "Back").trigger("click");
    await button(state.wrapper, "Skip image").trigger("click");
    await button(state.wrapper, "Choosing an image...").trigger("click");
    expect(state.complete).not.toHaveBeenCalled();
    expect(state.back).not.toHaveBeenCalled();
    expect(api.selectProfilePicture).toHaveBeenCalledOnce();
    request.resolve(null);
    await flushPromises();
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
    expect(state.wrapper.get("form").attributes("aria-busy")).toBe("false");
    expect(button(state.wrapper, "Back").element.matches(":disabled")).toBe(false);
    expect(state.profile.value.picture).toBe("https://agency.be/old-logo.png");
  });

  it.each(["profile", "attachment"] as const)("ignores stale picker results after the parent replaces %s", async (source) => {
    const state = setup();
    await toPicture(state.wrapper);
    const request = deferredSelection();
    await button(state.wrapper, "Choose an image").trigger("click");
    if (source === "profile") state.profile.value = { ...state.profile.value, name: "New draft" };
    else state.attachment.value = { ...picture, id: "parent-selection" };
    await nextTick();
    const previous = state.attachment.value;
    request.resolve(picture);
    await flushPromises();
    expect(state.attachment.value).toBe(previous);
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
  });

  it.each(["resolve", "reject"] as const)("releases selecting state once and ignores picker %s after unmount", async (outcome) => {
    const state = setup();
    await toPicture(state.wrapper);
    const request = deferredSelection();
    await button(state.wrapper, "Choose an image").trigger("click");
    state.wrapper.unmount();
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
    if (outcome === "resolve") request.resolve(picture);
    else request.reject(new Error("private native error"));
    await flushPromises();
    expect(state.attachment.value).toBeNull();
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
    expect(state.complete).not.toHaveBeenCalled();
  });

  it("honors parent disabled state for all actions, including after a picker finishes", async () => {
    const state = setup({ disabled: true });
    const original = state.profile.value;
    await state.wrapper.get("input").setValue("Blocked");
    await submit(state.wrapper);
    await button(state.wrapper, "Back").trigger("click");
    expect(state.profile.value).toBe(original);
    expect(state.back).not.toHaveBeenCalled();
    state.disabled.value = false;
    await nextTick();
    await toPicture(state.wrapper);
    const request = deferredSelection();
    await button(state.wrapper, "Choose an image").trigger("click");
    state.disabled.value = true;
    await nextTick();
    request.resolve(null);
    await flushPromises();
    for (const control of state.wrapper.findAll("button")) expect(control.element.matches(":disabled")).toBe(true);
    await submit(state.wrapper);
    expect(state.complete).not.toHaveBeenCalled();
  });

  it("never loads a remote attachment preview or the existing picture URL", async () => {
    const state = setup({ attachment: { ...picture, preview: "https://tracker.example/logo.png" } });
    await toPicture(state.wrapper);
    expect(state.wrapper.find("[src]").exists()).toBe(false);
    expect(state.wrapper.text()).toContain(profileCopy("en", "previewUnavailable"));
  });
});

describe("localized screen copy and upload disclosure", () => {
  it.each(["en", "nl", "fr", "de"] as const)("localizes all screens, actions, and help in %s", async (language) => {
    const state = setup({ language });
    const form = state.wrapper.get("form");
    expect(form.attributes("lang")).toBe(language);
    for (const [index, prefix] of (["name", "business", "website", "picture"] as const).entries()) {
      expect(state.wrapper.get("h2").text()).toBe(profileSetupCopy(language, `${prefix}Heading`));
      expect(state.wrapper.get(`[id="${form.attributes("aria-describedby")}"]`).text())
        .toBe(profileSetupCopy(language, `${prefix}Help`));
      expect(state.wrapper.get("h2").attributes("id")).toBe(form.attributes("aria-labelledby"));
      expect(state.wrapper.get('[role="status"]').text()).toBe(profileSetupCopy(language, "counter", {
        current: String(index + 1), total: "4",
      }));
      expect(button(state.wrapper, profileSetupCopy(language, "back")).attributes("type")).toBe("button");
      expect(state.wrapper.get('button[type="submit"]').text()).toContain(profileSetupCopy(language, index === 3 ? "review" : "continue"));
      if (index < 3) await submit(state.wrapper);
    }
    expect(state.wrapper.text()).toContain(profileCopy(language, "localHelp"));
    expect(state.wrapper.text()).toContain(profileCopy(language, "destinationHelp", { destination: "https://images.example" }));
    expect(state.wrapper.text()).toContain(profileCopy(language, "privacyHelp"));
    expect(state.wrapper.text()).toContain(profileSetupCopy(language, "reviewHelp"));
    expect(state.wrapper.text()).not.toContain("password");
    expect(state.wrapper.text()).not.toContain("token=secret");
    expect(button(state.wrapper, profileSetupCopy(language, "skip")).exists()).toBe(true);
  });

  it("updates current headings and validation errors when language changes", async () => {
    const state = setup({ profile: { name: "" } });
    await submit(state.wrapper);
    state.language.value = "de";
    await nextTick();
    expect(state.wrapper.get("h2").text()).toBe(profileSetupCopy("de", "nameHeading"));
    expect(state.wrapper.get('[role="alert"]').text()).toBe(profileSetupCopy("de", "nameRequired"));
  });
});
