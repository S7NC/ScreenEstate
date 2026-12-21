import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import LocalAiSettings from "./LocalAiSettings.vue";
import * as api from "./local-ai-api";
import { localAiText, type LocalAiKey } from "./local-ai-copy";
import type { Language } from "./types";

vi.mock("./local-ai-api", () => ({
  available: vi.fn(),
  status: vi.fn(),
  setEnabled: vi.fn(),
  download: vi.fn(),
  cancelDownload: vi.fn(),
  remove: vi.fn(),
  onProgress: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), isTauri: vi.fn() }));
vi.mock("@tauri-apps/api/webviewWindow", () => ({ getCurrentWebviewWindow: vi.fn() }));

const initial: api.AiStatus = {
  enabled: false,
  runtimeAvailable: true,
  modelReady: false,
  downloading: false,
  downloadedBytes: 0,
  totalBytes: 2_497_280_256,
  modelName: "Qwen3-4B Q4_K_M",
};
const ready: api.AiStatus = {
  ...initial, enabled: true, modelReady: true, downloadedBytes: initial.totalBytes, error: null,
};
const inProgress: api.AiStatus = {
  ...initial, enabled: true, downloading: true, downloadedBytes: 123_456_789,
};
const t = (key: LocalAiKey, language: Language = "en") => localAiText(key, language);
let wrapper: VueWrapper | undefined;
let progress: (snapshot: api.AiStatus) => void;
let unsubscribe: ReturnType<typeof vi.fn<() => void>>;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function button(key: LocalAiKey, language: Language = "en") {
  const result = wrapper!.findAll("button").find((item) => item.text() === t(key, language));
  if (!result) throw new Error(`Missing button: ${key}`);
  return result;
}

async function setup(snapshot: api.AiStatus = initial, language: Language = "en", disabled = false) {
  vi.mocked(api.status).mockResolvedValue(snapshot);
  wrapper = mount(LocalAiSettings, { props: { language, disabled } });
  await flushPromises();
  return wrapper;
}

beforeEach(() => {
  vi.resetAllMocks();
  unsubscribe = vi.fn();
  vi.mocked(api.available).mockReturnValue(true);
  vi.mocked(api.status).mockResolvedValue(initial);
  vi.mocked(api.onProgress).mockImplementation(async (handler) => {
    progress = handler;
    return unsubscribe;
  });
  vi.mocked(api.setEnabled).mockImplementation(async (enabled) => ({ ...ready, enabled }));
  vi.mocked(api.download).mockResolvedValue(ready);
  vi.mocked(api.cancelDownload).mockResolvedValue({ ...initial, enabled: true });
  vi.mocked(api.remove).mockResolvedValue({ ...initial, enabled: true });
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = undefined;
});

describe("local AI settings", () => {
  it.each<Language>(["en", "nl", "fr", "de"])("explains opt-in, local privacy and resource costs in %s", async (language) => {
    await setup(initial, language);
    for (const key of ["title", "optional", "intro", "downloadHelp", "privacy", "resources", "notReady"] as const) {
      expect(wrapper!.text()).toContain(t(key, language));
    }
    expect(wrapper!.attributes("lang")).toBe(language);
    expect(wrapper!.find("form").exists()).toBe(false);
    expect(wrapper!.get("h3").attributes("id")).toBe(wrapper!.attributes("aria-labelledby"));
    for (const control of wrapper!.findAll("button")) expect(control.attributes("type")).toBe("button");
    expect(button("download", language).element.matches(":disabled")).toBe(false);
    expect(api.setEnabled).not.toHaveBeenCalled();
    expect(api.download).not.toHaveBeenCalled();
    expect(api.remove).not.toHaveBeenCalled();
    expect(vi.mocked(api.onProgress).mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(api.status).mock.invocationCallOrder[0]!);
  });

  it.each<Language>(["en", "nl", "fr", "de"])("makes no native calls in the %s browser preview", async (language) => {
    vi.mocked(api.available).mockReturnValue(false);
    await setup(initial, language);
    expect(wrapper!.get('[role="status"]').text()).toBe(t("preview", language));
    for (const control of wrapper!.findAll("button")) {
      expect(control.element.matches(":disabled")).toBe(true);
      await control.trigger("click");
    }
    for (const endpoint of [api.status, api.onProgress, api.setEnabled, api.download, api.cancelDownload, api.remove]) {
      expect(endpoint).not.toHaveBeenCalled();
    }
  });

  it.each<Language>(["en", "nl", "fr", "de"])("blocks downloading and explains the missing included runtime in %s", async (language) => {
    await setup({ ...initial, runtimeAvailable: false }, language);
    expect(wrapper!.get('[role="status"]').text()).toBe(t("runtimeMissing", language));
    expect(wrapper!.text()).not.toContain("Ollama");
    expect(button("download", language).element.matches(":disabled")).toBe(true);
    await button("download", language).trigger("click");
    expect(api.setEnabled).not.toHaveBeenCalled();
    expect(api.download).not.toHaveBeenCalled();
    vi.mocked(api.status).mockResolvedValue(initial);
    await button("refresh", language).trigger("click");
    await flushPromises();
    expect(button("download", language).element.matches(":disabled")).toBe(false);
  });

  it("persists explicit opt-in before downloading and ignores duplicate clicks", async () => {
    const enable = deferred<api.AiStatus>();
    const download = deferred<api.AiStatus>();
    vi.mocked(api.setEnabled).mockReturnValue(enable.promise);
    vi.mocked(api.download).mockReturnValue(download.promise);
    await setup();
    const start = button("download");
    await start.trigger("click");
    await start.trigger("click");
    expect(api.setEnabled).toHaveBeenCalledExactlyOnceWith(true);
    expect(api.download).not.toHaveBeenCalled();
    expect(wrapper!.find('input[type="checkbox"]').exists()).toBe(false);
    enable.resolve({ ...initial, enabled: true });
    await flushPromises();
    expect(api.download).toHaveBeenCalledExactlyOnceWith();
    expect(button("cancel").element.matches(":disabled")).toBe(false);
    download.resolve(ready);
    await flushPromises();
    expect(wrapper!.get('[role="status"]').text()).toBe(t("readyOn"));
    expect(wrapper!.get<HTMLInputElement>('input[type="checkbox"]').element.checked).toBe(true);
  });

  it("does not persist opt-in again for an already enabled download", async () => {
    await setup({ ...initial, enabled: true });
    await button("download").trigger("click");
    await flushPromises();
    expect(api.setEnabled).not.toHaveBeenCalled();
    expect(api.download).toHaveBeenCalledOnce();
  });

  it("shows actual progress bytes, including unknown totals, without fake progress", async () => {
    await setup(inProgress);
    expect(wrapper!.get("progress").attributes("max")).toBe(String(initial.totalBytes));
    expect(wrapper!.get("progress").attributes("value")).toBe("123456789");
    expect(wrapper!.get(".local-ai-bytes").text()).toBe("123,456,789 bytes / 2,497,280,256 bytes");
    expect(wrapper!.get("progress").attributes("id")).toBe(wrapper!.get(".local-ai-progress label").attributes("for"));
    expect(wrapper!.text()).toContain(t("continuing"));
    progress({ ...inProgress, downloadedBytes: 250_000_000 });
    await flushPromises();
    expect(wrapper!.get("progress").attributes("value")).toBe("250000000");
    progress({ ...inProgress, totalBytes: 0 });
    await flushPromises();
    expect(wrapper!.get("progress").attributes("value")).toBeUndefined();
    expect(wrapper!.get(".local-ai-bytes").text()).toContain(t("unknownTotal"));
    expect(api.download).not.toHaveBeenCalled();
  });

  it.each<Language>(["en", "nl", "fr", "de"])("localizes progress and ready controls in %s", async (language) => {
    await setup(inProgress, language);
    expect(wrapper!.text()).toContain(t("downloading", language));
    expect(wrapper!.get(".local-ai-bytes").text()).toContain(new Intl.NumberFormat(language).format(inProgress.downloadedBytes));
    expect(button("cancel", language).exists()).toBe(true);
    progress({ ...ready, enabled: false });
    await flushPromises();
    expect(wrapper!.text()).toContain(t("readyOff", language));
    expect(wrapper!.get(".local-ai-toggle").text()).toBe(t("toggle", language));
    expect(button("remove", language).exists()).toBe(true);
  });

  it("keeps cancellation available while the parent is disabled and deduplicates cancellation", async () => {
    const cancel = deferred<api.AiStatus>();
    vi.mocked(api.cancelDownload).mockReturnValue(cancel.promise);
    await setup(inProgress, "en", true);
    expect(button("cancel").element.matches(":disabled")).toBe(false);
    const control = button("cancel");
    await control.trigger("click");
    await control.trigger("click");
    expect(api.cancelDownload).toHaveBeenCalledOnce();
    expect(button("cancelling").element.matches(":disabled")).toBe(true);
    cancel.resolve({ ...initial, enabled: true });
    await flushPromises();
    expect(wrapper!.find("progress").exists()).toBe(false);
    expect(button("download").element.matches(":disabled")).toBe(true);
  });

  it("allows cancellation while a readiness request is pending", async () => {
    await setup(inProgress);
    const check = deferred<api.AiStatus>();
    vi.mocked(api.status).mockReturnValue(check.promise);
    await button("refresh").trigger("click");
    expect(button("cancel").element.matches(":disabled")).toBe(false);
    await button("cancel").trigger("click");
    await flushPromises();
    check.resolve(inProgress);
    await flushPromises();
    expect(wrapper!.find("progress").exists()).toBe(false);
  });

  it("does not start a download if cancelled while opt-in is pending", async () => {
    const enable = deferred<api.AiStatus>();
    vi.mocked(api.setEnabled).mockReturnValue(enable.promise);
    await setup();
    await button("download").trigger("click");
    await button("cancel").trigger("click");
    await flushPromises();
    enable.resolve({ ...initial, enabled: true });
    await flushPromises();
    expect(api.download).not.toHaveBeenCalled();
    expect(wrapper!.find("progress").exists()).toBe(false);
  });

  it("disables other setup actions with the parent without blocking readiness checks", async () => {
    await setup(initial, "en", true);
    expect(button("download").element.matches(":disabled")).toBe(true);
    expect(button("refresh").element.matches(":disabled")).toBe(false);
    progress(ready);
    await flushPromises();
    expect(wrapper!.get("input").element.matches(":disabled")).toBe(true);
    expect(button("remove").element.matches(":disabled")).toBe(true);
    expect(api.download).not.toHaveBeenCalled();
  });

  it("reports failed downloads locally and retries without another enable call", async () => {
    vi.mocked(api.download).mockRejectedValueOnce("Connection interrupted").mockResolvedValueOnce(ready);
    await setup({ ...initial, enabled: true });
    await button("download").trigger("click");
    await flushPromises();
    expect(wrapper!.get('[role="alert"]').text()).toContain(t("downloadFailed"));
    expect(wrapper!.get('[role="alert"]').text()).toContain("Connection interrupted");
    await button("retry").trigger("click");
    await flushPromises();
    expect(api.download).toHaveBeenCalledTimes(2);
    expect(api.setEnabled).not.toHaveBeenCalled();
    expect(wrapper!.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper!.text()).toContain(t("readyOn"));
  });

  it("stops setup and offers retry if persisting opt-in fails", async () => {
    vi.mocked(api.setEnabled).mockRejectedValueOnce(new Error("Disk full"));
    await setup();
    await button("download").trigger("click");
    await flushPromises();
    expect(api.download).not.toHaveBeenCalled();
    expect(wrapper!.get('[role="alert"]').text()).toContain("Disk full");
    await button("retry").trigger("click");
    await flushPromises();
    expect(api.download).toHaveBeenCalledOnce();
  });

  it.each<Language>(["en", "nl", "fr", "de"])("announces backend errors and offers retry in %s", async (language) => {
    await setup({ ...initial, error: "Download failed" }, language);
    expect(wrapper!.get('[role="alert"]').text()).toBe(`${t("backendError", language)} Download failed`);
    expect(button("retry", language).exists()).toBe(true);
  });

  it("changes the ready-model toggle only after the backend confirms and prevents duplicates", async () => {
    const toggle = deferred<api.AiStatus>();
    vi.mocked(api.setEnabled).mockReturnValue(toggle.promise);
    await setup(ready);
    await wrapper!.get("input").setValue(false);
    expect(api.setEnabled).toHaveBeenCalledExactlyOnceWith(false);
    expect(wrapper!.get("input").element.matches(":disabled")).toBe(true);
    await wrapper!.get("input").trigger("change");
    expect(api.setEnabled).toHaveBeenCalledOnce();
    toggle.resolve({ ...ready, enabled: false });
    await flushPromises();
    expect(wrapper!.text()).toContain(t("readyOff"));
    expect(wrapper!.get<HTMLInputElement>("input").element.checked).toBe(false);
    expect(api.remove).not.toHaveBeenCalled();
  });

  it("does not enable a cached model when the runtime is missing, but allows disabling", async () => {
    await setup({ ...ready, enabled: false, runtimeAvailable: false });
    expect(wrapper!.get("input").element.matches(":disabled")).toBe(true);
    progress({ ...ready, runtimeAvailable: false });
    await flushPromises();
    expect(wrapper!.get("input").element.matches(":disabled")).toBe(false);
    await wrapper!.get("input").setValue(false);
    await flushPromises();
    expect(api.setEnabled).toHaveBeenCalledExactlyOnceWith(false);
  });

  it("keeps the previous toggle state after failure and allows retry", async () => {
    vi.mocked(api.setEnabled).mockRejectedValueOnce("Cannot save");
    await setup(ready);
    await wrapper!.get("input").setValue(false);
    await flushPromises();
    expect(wrapper!.get('[role="alert"]').text()).toContain(t("toggleFailed"));
    expect(wrapper!.text()).toContain(t("readyOn"));
    expect(wrapper!.get<HTMLInputElement>("input").element.checked).toBe(true);
    await wrapper!.get("input").setValue(false);
    await flushPromises();
    expect(wrapper!.text()).toContain(t("readyOff"));
  });

  it("requires inline confirmation, supports keeping the model and deduplicates removal", async () => {
    const remove = deferred<api.AiStatus>();
    vi.mocked(api.remove).mockReturnValue(remove.promise);
    await setup(ready);
    await button("remove").trigger("click");
    expect(wrapper!.get('[role="group"]').text()).toContain(t("confirmHelp"));
    expect(api.remove).not.toHaveBeenCalled();
    await button("keep").trigger("click");
    expect(wrapper!.find('[role="group"]').exists()).toBe(false);
    await button("remove").trigger("click");
    const confirm = button("confirmRemove");
    await confirm.trigger("click");
    await confirm.trigger("click");
    expect(api.remove).toHaveBeenCalledExactlyOnceWith();
    expect(button("removing").element.matches(":disabled")).toBe(true);
    remove.resolve({ ...initial, enabled: true });
    await flushPromises();
    expect(wrapper!.find('[role="group"]').exists()).toBe(false);
    expect(wrapper!.find("input").exists()).toBe(false);
    expect(wrapper!.text()).toContain(t("notReady"));
    expect(api.setEnabled).not.toHaveBeenCalled();
  });

  it("reports removal failures without hiding confirmation and supports retry", async () => {
    vi.mocked(api.remove).mockRejectedValueOnce("Permission denied");
    await setup(ready);
    await button("remove").trigger("click");
    await button("confirmRemove").trigger("click");
    await flushPromises();
    expect(wrapper!.get('[role="alert"]').text()).toContain(t("removeFailed"));
    expect(wrapper!.find('[role="group"]').exists()).toBe(true);
    await button("confirmRemove").trigger("click");
    await flushPromises();
    expect(api.remove).toHaveBeenCalledTimes(2);
    expect(wrapper!.find('[role="alert"]').exists()).toBe(false);
  });

  it("reports cancellation failures and keeps cancel available for retry", async () => {
    vi.mocked(api.cancelDownload).mockRejectedValueOnce("Try again");
    await setup(inProgress);
    await button("cancel").trigger("click");
    await flushPromises();
    expect(wrapper!.get('[role="alert"]').text()).toContain(t("cancelFailed"));
    await button("cancel").trigger("click");
    await flushPromises();
    expect(api.cancelDownload).toHaveBeenCalledTimes(2);
    expect(wrapper!.find("progress").exists()).toBe(false);
  });

  it("catches unknown errors, and refreshes readiness after a failed initial check", async () => {
    vi.mocked(api.status).mockRejectedValueOnce({ unexpected: true }).mockResolvedValueOnce(ready);
    wrapper = mount(LocalAiSettings, { props: { language: "en" } });
    await flushPromises();
    expect(wrapper!.get('[role="alert"]').text()).toBe(t("statusFailed"));
    expect(button("download").element.matches(":disabled")).toBe(true);
    await button("refresh").trigger("click");
    await flushPromises();
    expect(wrapper!.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper!.text()).toContain(t("readyOn"));
  });

  it("deduplicates readiness requests and does not create multiple listeners", async () => {
    await setup();
    const check = deferred<api.AiStatus>();
    vi.mocked(api.status).mockReturnValue(check.promise);
    const refresh = button("refresh");
    await refresh.trigger("click");
    await refresh.trigger("click");
    expect(api.status).toHaveBeenCalledTimes(2);
    expect(api.onProgress).toHaveBeenCalledOnce();
    check.resolve(ready);
    await flushPromises();
    expect(wrapper!.text()).toContain(t("readyOn"));
  });

  it("shows listener errors locally, blocks starting a download, and reconnects on refresh", async () => {
    vi.mocked(api.onProgress).mockRejectedValueOnce(new Error("Listener unavailable"));
    await setup();
    expect(api.status).toHaveBeenCalledOnce();
    expect(wrapper!.get('[role="alert"]').text()).toContain(t("progressFailed"));
    expect(button("download").element.matches(":disabled")).toBe(true);
    await button("refresh").trigger("click");
    await flushPromises();
    expect(api.onProgress).toHaveBeenCalledTimes(2);
    expect(wrapper!.find('[role="alert"]').exists()).toBe(false);
    expect(button("download").element.matches(":disabled")).toBe(false);
  });

  it("never overwrites progress with an older status response", async () => {
    const check = deferred<api.AiStatus>();
    vi.mocked(api.status).mockReturnValue(check.promise);
    wrapper = mount(LocalAiSettings, { props: { language: "en" } });
    await flushPromises();
    progress(inProgress);
    await flushPromises();
    check.resolve(initial);
    await flushPromises();
    expect(wrapper!.get("progress").attributes("value")).toBe(String(inProgress.downloadedBytes));
    expect(button("cancel").exists()).toBe(true);
  });

  it("never overwrites a terminal progress event with a stale command response", async () => {
    const cancel = deferred<api.AiStatus>();
    vi.mocked(api.cancelDownload).mockReturnValue(cancel.promise);
    await setup(inProgress);
    await button("cancel").trigger("click");
    progress(ready);
    cancel.resolve(inProgress);
    await flushPromises();
    expect(wrapper!.text()).toContain(t("readyOn"));
    expect(wrapper!.find("progress").exists()).toBe(false);
  });

  it("ignores an obsolete download response after cancel and a newer progress event", async () => {
    const download = deferred<api.AiStatus>();
    vi.mocked(api.download).mockReturnValue(download.promise);
    await setup({ ...initial, enabled: true });
    await button("download").trigger("click");
    progress(inProgress);
    await button("cancel").trigger("click");
    await flushPromises();
    progress({ ...initial, enabled: true });
    download.resolve(ready);
    await flushPromises();
    expect(wrapper!.text()).toContain(t("notReady"));
    expect(wrapper!.find("input").exists()).toBe(false);
  });

  it("ignores obsolete command errors after cancellation", async () => {
    const download = deferred<api.AiStatus>();
    vi.mocked(api.download).mockReturnValue(download.promise);
    await setup({ ...initial, enabled: true });
    await button("download").trigger("click");
    await button("cancel").trigger("click");
    await flushPromises();
    download.reject("Old request cancelled");
    await flushPromises();
    expect(wrapper!.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper!.find("progress").exists()).toBe(false);
  });

  it("unsubscribes without cancelling a running download, and restores progress on remount", async () => {
    const download = deferred<api.AiStatus>();
    vi.mocked(api.download).mockReturnValue(download.promise);
    await setup({ ...initial, enabled: true });
    await button("download").trigger("click");
    progress(inProgress);
    wrapper!.unmount();
    wrapper = undefined;
    const oldHandler = progress;
    expect(unsubscribe).toHaveBeenCalledOnce();
    expect(api.cancelDownload).not.toHaveBeenCalled();
    await setup(inProgress);
    expect(wrapper!.get("progress").attributes("value")).toBe(String(inProgress.downloadedBytes));
    oldHandler(initial);
    download.resolve(ready);
    await flushPromises();
    expect(wrapper!.get("progress").attributes("value")).toBe(String(inProgress.downloadedBytes));
    expect(api.download).toHaveBeenCalledOnce();
    progress(ready);
    await flushPromises();
    expect(wrapper!.text()).toContain(t("readyOn"));
  });

  it("cleans up a subscription that resolves after unmount, without requesting status", async () => {
    const subscription = deferred<() => void>();
    vi.mocked(api.onProgress).mockReturnValue(subscription.promise);
    wrapper = mount(LocalAiSettings, { props: { language: "en" } });
    wrapper.unmount();
    wrapper = undefined;
    subscription.resolve(unsubscribe);
    await flushPromises();
    expect(unsubscribe).toHaveBeenCalledOnce();
    expect(api.status).not.toHaveBeenCalled();
    expect(api.cancelDownload).not.toHaveBeenCalled();
  });

  it("handles pending status and download failures after unmount without side effects", async () => {
    const download = deferred<api.AiStatus>();
    vi.mocked(api.download).mockReturnValue(download.promise);
    await setup({ ...initial, enabled: true });
    await button("download").trigger("click");
    wrapper!.unmount();
    wrapper = undefined;
    download.reject(new Error("Closed"));
    await flushPromises();
    expect(api.cancelDownload).not.toHaveBeenCalled();
    const check = deferred<api.AiStatus>();
    vi.mocked(api.status).mockReturnValue(check.promise);
    wrapper = mount(LocalAiSettings, { props: { language: "en" } });
    await flushPromises();
    wrapper.unmount();
    wrapper = undefined;
    check.reject(new Error("Closed"));
    await flushPromises();
  });

  it("updates copy immediately when language changes", async () => {
    await setup(ready);
    await wrapper!.setProps({ language: "fr" });
    expect(wrapper!.get("h3").text()).toBe(t("title", "fr"));
    expect(wrapper!.get('[role="status"]').text()).toBe(t("readyOn", "fr"));
    expect(button("remove", "fr").exists()).toBe(true);
  });
});

describe("local AI native API contract", () => {
  it("wraps the exact native command names and enabled argument without downloading anything", async () => {
    const native = await vi.importActual<typeof import("./local-ai-api")>("./local-ai-api");
    vi.mocked(invoke).mockResolvedValue(initial);
    for (const [call, name, args] of [
      [() => native.status(), "local_ai_status", undefined],
      [() => native.setEnabled(true), "set_local_ai_enabled", { enabled: true }],
      [() => native.setEnabled(false), "set_local_ai_enabled", { enabled: false }],
      [() => native.download(), "download_local_ai", undefined],
      [() => native.cancelDownload(), "cancel_local_ai_download", undefined],
      [() => native.remove(), "remove_local_ai", undefined],
    ] as const) {
      expect(await call()).toEqual(initial);
      expect(invoke).toHaveBeenLastCalledWith(...(args ? [name, args] : [name]));
    }
    expect(invoke).toHaveBeenCalledTimes(6);
  });

  it("unwraps local-ai-progress payloads and returns the native unsubscribe handle", async () => {
    const native = await vi.importActual<typeof import("./local-ai-api")>("./local-ai-api");
    const listen = vi.fn().mockResolvedValue(unsubscribe);
    vi.mocked(getCurrentWebviewWindow).mockReturnValue({ listen } as unknown as ReturnType<typeof getCurrentWebviewWindow>);
    const handler = vi.fn();
    expect(await native.onProgress(handler)).toBe(unsubscribe);
    expect(listen).toHaveBeenCalledWith("local-ai-progress", expect.any(Function));
    listen.mock.calls[0]![1]({ payload: inProgress });
    expect(handler).toHaveBeenCalledExactlyOnceWith(inProgress);
  });
});
