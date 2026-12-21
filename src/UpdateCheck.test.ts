import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import UpdateCheck from "./UpdateCheck.vue";
import * as api from "./api";
import { translate } from "./i18n";
import type { Language, UpdateCheck as Result } from "./types";
import { version } from "../package.json";

vi.mock("./api", () => ({
  available: vi.fn(),
  checkForUpdates: vi.fn(),
  openExternal: vi.fn(),
}));

const newer: Result = {
  current_version: version,
  latest_version: "1.0.0",
  release_url: "https://github.com/S7NC/ScreenEstate/releases/tag/v1.0.0",
  update_available: true,
};
let wrapper: VueWrapper;
beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(api.available).mockReturnValue(true);
  vi.mocked(api.checkForUpdates).mockResolvedValue(newer);
});
afterEach(() => wrapper?.unmount());

describe("manual release checks", () => {
  it.each<Language>(["en", "nl", "fr", "de"])("localizes the check and available version in %s", async (language) => {
    wrapper = mount(UpdateCheck, { props: { language } });
    expect(wrapper.text()).toContain(translate(language, "installedVersion", { version }));
    expect(wrapper.text()).toContain(translate(language, "updatesHelp"));
    expect(api.checkForUpdates).not.toHaveBeenCalled();
    expect(wrapper.get("button").text()).toBe(translate(language, "checkUpdates"));
    await wrapper.get("button").trigger("click");
    await flushPromises();
    expect(api.checkForUpdates).toHaveBeenCalledExactlyOnceWith();
    expect(wrapper.get('[role="status"]').text()).toBe(translate(language, "updateAvailable", { version: "1.0.0" }));
    expect(api.openExternal).not.toHaveBeenCalled();
    await wrapper.findAll("button")[1].trigger("click");
    await flushPromises();
    expect(api.openExternal).toHaveBeenCalledExactlyOnceWith(newer.release_url);
  });

  it.each([false, true])("distinguishes no release from no newer release (published=%s)", async (published) => {
    vi.mocked(api.checkForUpdates).mockResolvedValue({
      current_version: version,
      latest_version: published ? version : null,
      release_url: published ? `https://github.com/S7NC/ScreenEstate/releases/tag/v${version}` : null,
      update_available: false,
    });
    wrapper = mount(UpdateCheck, { props: { language: "en" } });
    await wrapper.get("button").trigger("click");
    await flushPromises();
    expect(wrapper.get('[role="status"]').text()).toBe(translate("en", published ? "noUpdates" : "noPublishedRelease"));
    expect(wrapper.findAll("button")).toHaveLength(1);
  });

  it("disables concurrent checks and announces progress", async () => {
    let finish!: (value: Result) => void;
    vi.mocked(api.checkForUpdates).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    wrapper = mount(UpdateCheck, { props: { language: "en" } });
    await wrapper.get("button").trigger("click");
    expect(wrapper.get("button").attributes("disabled")).toBeDefined();
    expect(wrapper.get('[role="status"]').text()).toBe(translate("en", "checkingUpdates"));
    await wrapper.get("button").trigger("click");
    expect(api.checkForUpdates).toHaveBeenCalledOnce();
    finish(newer);
    await flushPromises();
    expect(wrapper.get("button").attributes("disabled")).toBeUndefined();
  });

  it("shows a localized failure without exposing upstream details and allows retry", async () => {
    vi.mocked(api.checkForUpdates).mockRejectedValueOnce("private transport details");
    wrapper = mount(UpdateCheck, { props: { language: "en" } });
    await wrapper.get("button").trigger("click");
    await flushPromises();
    expect(wrapper.get('[role="alert"]').text()).toBe(translate("en", "updateCheckFailed"));
    expect(wrapper.get('[role="status"]').text()).toBe("");
    expect(wrapper.text()).not.toContain("private transport details");
    await wrapper.get("button").trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper.get('[role="status"]').text()).toContain("1.0.0");
    expect(api.checkForUpdates).toHaveBeenCalledTimes(2);
  });

  it("does not leave an old release link visible after a failed recheck", async () => {
    wrapper = mount(UpdateCheck, { props: { language: "en" } });
    await wrapper.get("button").trigger("click");
    await flushPromises();
    expect(wrapper.findAll("button")).toHaveLength(2);
    vi.mocked(api.checkForUpdates).mockRejectedValueOnce("offline");
    await wrapper.get("button").trigger("click");
    await flushPromises();
    expect(wrapper.findAll("button")).toHaveLength(1);
    expect(wrapper.get('[role="status"]').text()).toBe("");
  });

  it("reports browser-opening failures inside the panel and allows retry", async () => {
    vi.mocked(api.openExternal).mockRejectedValueOnce("cannot open").mockResolvedValueOnce(undefined);
    wrapper = mount(UpdateCheck, { props: { language: "en" } });
    await wrapper.get("button").trigger("click");
    await flushPromises();
    await wrapper.findAll("button")[1].trigger("click");
    await flushPromises();
    expect(wrapper.get('[role="alert"]').text()).toBe(translate("en", "updateOpenFailed"));
    await wrapper.findAll("button")[1].trigger("click");
    await flushPromises();
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
  });

  it("disables release checks in the browser preview", async () => {
    vi.mocked(api.available).mockReturnValue(false);
    wrapper = mount(UpdateCheck, { props: { language: "en" } });
    expect(wrapper.text()).toContain(translate("en", "updatesDesktopOnly"));
    expect(wrapper.get("button").attributes("disabled")).toBeDefined();
    await wrapper.get("button").trigger("click");
    expect(api.checkForUpdates).not.toHaveBeenCalled();
  });
});
