import { enableAutoUnmount, flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { defineComponent, nextTick, ref, shallowRef } from "vue";
import * as api from "./api";
import ProfileFields from "./ProfileFields.vue";
import { profileCopy } from "./profile-copy";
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
  id: "local-image-1",
  name: "agency-logo.png",
  preview: "data:image/png;base64,aGVsbG8=",
};

function form(options: {
  attachment?: PictureAttachment | null;
  language?: Language;
  disabled?: boolean;
  uploadDestination?: string;
  profile?: Profile;
  field?: "name" | "businessName" | "website" | "picture";
  requiredWebsite?: boolean;
  defaultPictureMode?: "upload" | "url";
} = {}) {
  const profile = shallowRef<Profile>(options.profile ?? {
    name: "Ada",
    businessName: "Agency",
    website: "https://agency.example",
    phone: "+32 12345678",
    picture: "https://agency.example/old-logo.png",
    nip05: "ada@agency.example",
  });
  const attachment = shallowRef(options.attachment ?? null);
  const disabled = ref(options.disabled ?? false);
  const language = ref<Language>(options.language ?? "en");
  const field = ref(options.field);
  const publish = vi.fn();
  const selecting = vi.fn();
  const wrapper = mount(defineComponent({
    components: { ProfileFields },
    setup: () => ({
      profile, attachment, disabled, language, field, publish, selecting,
      uploadDestination: options.uploadDestination,
      requiredWebsite: options.requiredWebsite,
      defaultPictureMode: options.defaultPictureMode,
    }),
    template: `<form @submit.prevent="publish">
      <ProfileFields v-model="profile" v-model:attachment="attachment"
        :language="language" :disabled="disabled" :upload-destination="uploadDestination"
        :field="field" :required-website="requiredWebsite" :default-picture-mode="defaultPictureMode"
        @selecting="selecting" />
    </form>`,
  }), { attachTo: document.body });
  return {
    wrapper, fields: wrapper.getComponent(ProfileFields), profile, attachment,
    disabled, language, field, publish, selecting,
  };
}

function button(wrapper: VueWrapper, text: string) {
  const result = wrapper.findAll("button").find((item) => item.text() === text);
  if (!result) throw new Error(`Button not found: ${text}`);
  return result;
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

describe("profile section layout", () => {
  it.each([
    ["name", "name"],
    ["businessName", "business"],
    ["website", "website"],
    ["picture", "picture"],
  ] as const)("shows only the selected %s field with a visible label", (field, inputName) => {
    const state = form({ field });
    expect(state.fields.classes()).toContain("profile-fields-single");
    expect(state.fields.findAll("input").map((input) => input.attributes("name"))).toEqual([inputName]);
    expect(state.fields.get("input").element.closest("label")?.textContent?.trim()).not.toBe("");
    expect(state.fields.find("h3").exists()).toBe(false);
    expect(state.fields.find("form").exists()).toBe(false);
    expect(state.fields.find("img").exists()).toBe(false);
  });

  it("can default to upload mode without selecting or changing existing data", () => {
    const state = form({ field: "picture", defaultPictureMode: "upload" });
    expect(button(state.wrapper, "Upload an image").attributes("aria-pressed")).toBe("true");
    expect(state.fields.find("input").exists()).toBe(false);
    expect(state.fields.text()).toContain(profileCopy("en", "localHelp"));
    expect(state.profile.value.picture).toBe("https://agency.example/old-logo.png");
    expect(api.selectProfilePicture).not.toHaveBeenCalled();
  });

  it("requires HTTPS websites only when requested", async () => {
    const state = form({ field: "website", requiredWebsite: true });
    const input = state.fields.get("input");
    expect(input.element.required).toBe(true);
    expect(input.element.closest("label")?.textContent).toContain(profileCopy("en", "required"));
    for (const value of ["", "ftp://agency.example", "http://agency.example", "HTTP://agency.example", "agency.example"]) {
      await input.setValue(value);
      expect(input.element.checkValidity()).toBe(false);
    }
    for (const value of ["https://agency.example", "HTTPS://agency.example", "hTtPs://agency.example"]) {
      await input.setValue(value);
      expect(input.element.checkValidity()).toBe(true);
    }
  });

  it("groups business and contact fields without the global form-grid layout", () => {
    const { fields } = form();
    expect(fields.classes()).toContain("profile-fields");
    expect(fields.classes()).not.toContain("form-grid");
    const sections = fields.findAll(".profile-section");
    expect(sections).toHaveLength(2);
    expect(sections.map((section) => section.findAll("input").map((input) => input.attributes("name"))))
      .toEqual([["name", "business"], ["website", "phone"]]);
    for (const section of sections) {
      expect(section.get("h3").attributes("id")).toBe(section.attributes("aria-labelledby"));
    }
    for (const label of fields.findAll("label")) {
      expect(label.get(".profile-field-label").text()).not.toMatch(/[()]/);
      expect(label.findAll(".profile-field-status")).toHaveLength(1);
    }
    expect(fields.get('[name="name"]').attributes()).toMatchObject({ autocomplete: "name", maxlength: "160", required: "" });
    expect(fields.get('[name="business"]').attributes()).toMatchObject({ autocomplete: "organization", maxlength: "160", required: "" });
    expect(fields.get('[name="website"]').attributes("type")).toBe("url");
    expect(fields.get('[name="phone"]').attributes()).toMatchObject({ type: "tel", autocomplete: "tel", maxlength: "80" });
  });

  it.each([
    ["  North   Street Realty  ", "NS"],
    ["Agency", "A"],
    ["Canal & Garden Realty", "CG"],
    ["\u00c9lan Immobilier", "\u00c9I"],
    ["   ", "?"],
  ])("uses local business initials for %j without loading the profile URL", async (businessName, expected) => {
    const state = form();
    await state.wrapper.get('[name="business"]').setValue(businessName);
    const avatar = state.fields.get(".profile-avatar");
    expect(avatar.text()).toBe(expected);
    expect(avatar.attributes("aria-hidden")).toBe("true");
    expect(state.fields.find(".picture-preview").exists()).toBe(false);
    expect(state.fields.find("[src]").exists()).toBe(false);
    expect(api.selectProfilePicture).not.toHaveBeenCalled();
  });

  it("restores the initials placeholder when the parent consumes an attachment", async () => {
    const state = form({ attachment: picture });
    expect(state.fields.find(".profile-avatar").exists()).toBe(false);
    expect(state.fields.get(".picture-preview img").attributes("src")).toBe(picture.preview);
    state.attachment.value = null;
    state.profile.value = { ...state.profile.value, picture: "https://images.example/published.png" };
    await nextTick();
    expect(state.fields.find(".picture-preview").exists()).toBe(false);
    expect(state.fields.get(".profile-avatar").text()).toBe("A");
    expect(state.fields.find("img").exists()).toBe(false);
    expect(button(state.wrapper, "Upload an image").attributes("aria-pressed")).toBe("true");
    expect(button(state.wrapper, "Choose an image").exists()).toBe(true);
  });
});

describe("profile models and picture modes", () => {
  it("starts in link mode without a selection and preserves all profile fields when editing", async () => {
    const state = form();
    const original = Object.freeze(state.profile.value);
    expect(button(state.wrapper, "Use an image link").attributes("aria-pressed")).toBe("true");
    for (const [name, value, key] of [
      ["name", "Grace", "name"],
      ["business", "New agency", "businessName"],
      ["website", "https://new.example", "website"],
      ["phone", "+49 1234", "phone"],
      ["picture", "https://new.example/logo.png", "picture"],
    ] as const) {
      const before = state.profile.value;
      await state.wrapper.get(`[name="${name}"]`).setValue(value);
      expect(state.profile.value).toEqual({ ...before, [key]: value });
      expect(state.profile.value).not.toBe(before);
    }
    expect(original.name).toBe("Ada");
    expect(state.profile.value.nip05).toBe("ada@agency.example");
    await state.wrapper.get('[name="picture"]').setValue("");
    expect(state.profile.value.picture).toBeNull();
    expect(state.publish).not.toHaveBeenCalled();
  });

  it("starts in upload mode with an attachment and keeps its ID separate from the remote picture", () => {
    const state = form({ attachment: picture });
    expect(button(state.wrapper, "Upload an image").attributes("aria-pressed")).toBe("true");
    expect(state.wrapper.get("img").attributes("src")).toBe(picture.preview);
    expect(state.wrapper.text()).toContain(picture.name);
    expect(state.profile.value.picture).toBe("https://agency.example/old-logo.png");
    expect(state.attachment.value?.id).toBe(picture.id);
    expect(api.selectProfilePicture).not.toHaveBeenCalled();
  });

  it("chooses, replaces and removes a local image without publishing or changing the profile URL", async () => {
    const state = form();
    const source = state.profile.value;
    const replacement = { ...picture, id: "local-image-2", name: "replacement.png" };
    vi.mocked(api.selectProfilePicture).mockResolvedValueOnce(picture).mockResolvedValueOnce(replacement);
    await button(state.wrapper, "Upload an image").trigger("click");
    expect(state.profile.value).toBe(source);
    expect(api.selectProfilePicture).not.toHaveBeenCalled();
    await button(state.wrapper, "Choose an image").trigger("click");
    await flushPromises();
    expect(state.attachment.value).toEqual(picture);
    expect(state.profile.value).toBe(source);
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
    await button(state.wrapper, "Replace image").trigger("click");
    await flushPromises();
    expect(state.attachment.value).toEqual(replacement);
    await button(state.wrapper, "Remove selection").trigger("click");
    expect(state.attachment.value).toBeNull();
    expect(state.profile.value).toBe(source);
    expect(state.wrapper.find("img").exists()).toBe(false);
    expect(state.publish).not.toHaveBeenCalled();
    expect(api.selectProfilePicture).toHaveBeenCalledTimes(2);
    expect(api.selectProfilePicture).toHaveBeenCalledWith();
  });

  it.each([null, picture])("cancelling the native picker keeps the previous selection (%j)", async (previous) => {
    const state = form({ attachment: previous });
    const source = state.profile.value;
    vi.mocked(api.selectProfilePicture).mockResolvedValueOnce(null);
    await button(state.wrapper, "Upload an image").trigger("click");
    await button(state.wrapper, previous ? "Replace image" : "Choose an image").trigger("click");
    await flushPromises();
    expect(state.attachment.value).toEqual(previous);
    expect(state.profile.value).toBe(source);
    expect(state.wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
  });

  it("explicitly choosing a link clears the attachment but never clears the prior URL on mode changes", async () => {
    const state = form({ attachment: picture });
    const source = state.profile.value;
    await button(state.wrapper, "Use an image link").trigger("click");
    expect(state.attachment.value).toBeNull();
    expect(state.profile.value).toBe(source);
    expect((state.wrapper.get('[name="picture"]').element as HTMLInputElement).value).toBe(source.picture);
    await button(state.wrapper, "Upload an image").trigger("click");
    expect(state.profile.value).toBe(source);
    await button(state.wrapper, "Use an image link").trigger("click");
    // A parent-provided selection must also be cleared by explicit URL editing.
    state.attachment.value = picture;
    await nextTick();
    await state.wrapper.get('[name="picture"]').setValue("https://other.example/logo.png");
    expect(state.attachment.value).toBeNull();
    expect(state.profile.value.nip05).toBe(source.nip05);
    expect(state.publish).not.toHaveBeenCalled();
  });
});

describe("native picker lifecycle", () => {
  it("disables all fields while selecting and does not issue duplicate requests", async () => {
    const state = form({ attachment: picture });
    const request = deferredSelection();
    await button(state.wrapper, "Replace image").trigger("click");
    expect(state.fields.attributes("aria-busy")).toBe("true");
    for (const control of state.wrapper.findAll("input, button")) {
      expect(control.element.matches(":disabled")).toBe(true);
    }
    await button(state.wrapper, "Choosing an image...").trigger("click");
    await button(state.wrapper, "Use an image link").trigger("click");
    await state.wrapper.get('[name="name"]').setValue("Should not change");
    expect(state.profile.value.name).toBe("Ada");
    expect(state.attachment.value).toEqual(picture);
    expect(api.selectProfilePicture).toHaveBeenCalledOnce();
    request.resolve(null);
    await flushPromises();
    expect(state.fields.attributes("aria-busy")).toBe("false");
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
    expect(button(state.wrapper, "Replace image").element.matches(":disabled")).toBe(false);
  });

  it("honors parent busy state, including when a native request finishes", async () => {
    const state = form({ attachment: picture, disabled: true });
    for (const control of state.wrapper.findAll("input, button")) {
      expect(control.element.matches(":disabled")).toBe(true);
    }
    await button(state.wrapper, "Replace image").trigger("click");
    expect(api.selectProfilePicture).not.toHaveBeenCalled();
    state.disabled.value = false;
    await nextTick();
    const request = deferredSelection();
    await button(state.wrapper, "Replace image").trigger("click");
    state.disabled.value = true;
    request.resolve(null);
    await flushPromises();
    expect(state.fields.attributes("aria-busy")).toBe("false");
    expect(button(state.wrapper, "Replace image").element.matches(":disabled")).toBe(true);
  });

  it.each(["resolve", "reject"] as const)("ignores a picker %s after unmount and releases parent busy state once", async (outcome) => {
    const state = form({ attachment: picture });
    const request = deferredSelection();
    await button(state.wrapper, "Replace image").trigger("click");
    state.wrapper.unmount();
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
    const updates = state.fields.emitted("update:attachment")?.length ?? 0;
    if (outcome === "resolve") request.resolve({ ...picture, id: "late-image" });
    else request.reject(new Error("private native error"));
    await flushPromises();
    expect(state.attachment.value).toEqual(picture);
    expect(state.fields.emitted("update:attachment")?.length ?? 0).toBe(updates);
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
  });

  it.each(["profile", "attachment"] as const)("ignores results when the parent replaces the %s source", async (source) => {
    const state = form({ attachment: picture });
    const request = deferredSelection();
    await button(state.wrapper, "Replace image").trigger("click");
    if (source === "profile") state.profile.value = { ...state.profile.value, name: "Different source" };
    else state.attachment.value = { ...picture, id: "parent-selection" };
    await nextTick();
    const previous = state.attachment.value;
    request.resolve({ ...picture, id: "stale-result" });
    await flushPromises();
    expect(state.attachment.value).toBe(previous);
    expect(state.selecting.mock.calls).toEqual([[true], [false]]);
  });

  it("retains selection on errors, hides native details, clears errors on mode switches and allows retry", async () => {
    const state = form({ attachment: picture });
    vi.mocked(api.selectProfilePicture).mockRejectedValueOnce(new Error("Cannot read /Users/private/photo.png"));
    await button(state.wrapper, "Replace image").trigger("click");
    await flushPromises();
    expect(state.wrapper.get('[role="alert"]').text()).toBe(profileCopy("en", "selectionError"));
    expect(state.wrapper.text()).not.toContain("/Users/private");
    expect(state.attachment.value).toEqual(picture);
    await button(state.wrapper, "Use an image link").trigger("click");
    expect(state.wrapper.find('[role="alert"]').exists()).toBe(false);
    await button(state.wrapper, "Upload an image").trigger("click");
    vi.mocked(api.selectProfilePicture).mockResolvedValueOnce(picture);
    await button(state.wrapper, "Choose an image").trigger("click");
    await flushPromises();
    expect(state.attachment.value).toEqual(picture);
    expect(state.wrapper.find('[role="alert"]').exists()).toBe(false);
  });
});

describe("safe previews and accessible localized help", () => {
  it.each([
    "https://tracking.example/avatar.png",
    "file:///private/avatar.png",
    "data:image/svg+xml;base64,PHN2Zz4=",
    "data:text/html;base64,aGVsbG8=",
    "data:image/png;base64,aGVsbG8=\" onerror=\"bad()",
  ])("does not load unsafe preview %s or the remote profile URL", (preview) => {
    const state = form({ attachment: { ...picture, preview } });
    expect(state.wrapper.find("img").exists()).toBe(false);
    expect(state.wrapper.get(".picture-preview .profile-avatar").attributes("aria-hidden")).toBe("true");
    expect(state.wrapper.text()).toContain(profileCopy("en", "previewUnavailable"));
    expect(state.wrapper.find('input[type="file"]').exists()).toBe(false);
    expect(state.wrapper.find("[src]").exists()).toBe(false);
  });

  it("shows only a safe filename and handles broken previews without discarding selection", async () => {
    const state = form({ attachment: { ...picture, name: "C:\\private\\\u202eagency\u0000.png" } });
    expect(state.wrapper.get(".picture-preview span").text()).toBe("agency.png");
    expect(state.wrapper.text()).not.toContain("\u202e");
    await state.wrapper.get("img").trigger("error");
    expect(state.wrapper.find("img").exists()).toBe(false);
    expect(state.attachment.value?.id).toBe(picture.id);
    state.attachment.value = { ...picture, preview: "data:image/jpeg;base64,bmV3" };
    await nextTick();
    expect(state.wrapper.get("img").attributes("src")).toBe(state.attachment.value.preview);
    state.attachment.value = { ...picture, name: "/private/" };
    await nextTick();
    expect(state.wrapper.text()).toContain(profileCopy("en", "fileFallback"));
  });

  it.each(["en", "nl", "fr", "de"] as const)("localizes labels and associates help in %s", async (language) => {
    const state = form({ language, uploadDestination: "https://user:password@images.example/uploads?token=secret#private" });
    expect(state.fields.findAll("h3").map((heading) => heading.text())).toEqual([
      profileCopy(language, "businessDetails"), profileCopy(language, "contactDetails"),
    ]);
    expect(state.fields.get("legend").text()).toBe(`${profileCopy(language, "profileImage")} ${profileCopy(language, "optional")}`);
    for (const input of state.wrapper.findAll("input")) {
      const helpIds = input.attributes("aria-describedby")?.split(" ") ?? [];
      expect(helpIds.length).toBeGreaterThan(0);
      for (const id of helpIds) expect(state.wrapper.get(`[id="${id}"]`).text()).not.toBe("");
      expect(input.element.closest("label")?.textContent).toContain(
        profileCopy(language, input.attributes("required") === undefined ? "optional" : "required"),
      );
    }
    expect(state.wrapper.findAll("[required]").map((input) => input.attributes("name"))).toEqual(["name", "business"]);
    expect(state.wrapper.find("img").exists()).toBe(false);
    await button(state.wrapper, profileCopy(language, "uploadMode")).trigger("click");
    const choose = button(state.wrapper, profileCopy(language, "chooseImage"));
    const helps = choose.attributes("aria-describedby")!.split(" ").map((id) => state.wrapper.get(`[id="${id}"]`).text());
    expect(helps).toContain(profileCopy(language, "localHelp"));
    expect(helps).toContain(profileCopy(language, "serverHelp"));
    expect(helps).toContain(profileCopy(language, "privacyHelp"));
    expect(helps).toContain(profileCopy(language, "destinationHelp", { destination: "https://images.example" }));
    expect(state.wrapper.text()).not.toContain("password");
    expect(state.wrapper.text()).not.toContain("token=secret");
    for (const control of state.wrapper.findAll("button")) expect(control.attributes("type")).toBe("button");
    expect(state.publish).not.toHaveBeenCalled();
  });

  it("uses unique help IDs across component instances and reacts to a language change", async () => {
    const language = ref<Language>("en");
    const profile: Profile = { name: "Ada", businessName: "Agency", website: "", phone: "", picture: null };
    const wrapper = mount(defineComponent({
      components: { ProfileFields },
      setup: () => ({ language, profile }),
      template: `<div>
        <ProfileFields :model-value="profile" :language="language" />
        <ProfileFields :model-value="profile" language="en" upload-destination="file:///private/server" />
      </div>`,
    }));
    const [first, second] = wrapper.findAllComponents(ProfileFields);
    const ids = wrapper.findAll("[id]").map((node) => node.attributes("id"));
    expect(new Set(ids).size).toBe(ids.length);
    language.value = "de";
    await nextTick();
    expect(first!.text()).toContain(profileCopy("de", "name"));
    await button(second!, "Upload an image").trigger("click");
    expect(second!.text()).toContain(profileCopy("en", "uploadHelp"));
    expect(second!.text()).not.toContain("file:///private/server");
  });
});
