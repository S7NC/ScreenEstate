import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { enableAutoUnmount, flushPromises, mount } from "@vue/test-utils";
import { nextTick } from "vue";
import ScanActivity from "./ScanProgress.vue";
import type { ScanProgress } from "./types";
import { cancelDownload } from "./local-ai-api";

vi.mock("./local-ai-api", () => ({ cancelDownload: vi.fn() }));
enableAutoUnmount(afterEach);
beforeEach(() => vi.resetAllMocks());

const snapshot = (values: Partial<ScanProgress> = {}): ScanProgress => ({
  scanId: "scan",
  phase: "page",
  currentUrl: "https://agency.be/one",
  sitemapsRead: 2,
  pagesDiscovered: 12,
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
afterEach(() => vi.useRealTimers());

describe("scan animation and truthful progress", () => {
  it("shows five ordered stages and uses real interpretation counters without a fabricated fraction", async () => {
    const wrapper = mount(ScanActivity, {
      props: { progress: snapshot({ phase: "interpreting" }), history: [], language: "en", source: "https://agency.be", live: true },
    });
    expect(wrapper.findAll(".scan-stages li").map((item) => item.text().replace(/^\d/, ""))).toEqual([
      "Discovering sitemaps", "Reading property pages", "Interpreting property details locally",
      "Comparing with your Nostr listings", "Preparing image previews",
    ]);
    expect(wrapper.findAll(".scan-stages .done")).toHaveLength(2);
    expect(wrapper.find('.scan-stages [aria-current="step"]').text()).toContain("Interpreting property details locally");
    expect(wrapper.find("progress").attributes("value")).toBeUndefined();
    expect(wrapper.find("button").exists()).toBe(false);
    await wrapper.setProps({ progress: snapshot({ phase: "interpreting", interpreted: 2, interpretationTotal: 7 }) });
    expect(wrapper.find("progress").attributes("value")).toBe("2");
    expect(wrapper.find("progress").attributes("max")).toBe("7");
    expect(wrapper.find("progress").attributes("aria-valuetext")).toBe("2 / 7");
    expect(wrapper.find(".scan-extra-counts").text()).toContain("Local interpretation attempts: 2 / 7");
    await wrapper.setProps({ progress: snapshot({ phase: "interpreting", interpreted: 3, interpretationTotal: 9 }) });
    expect(wrapper.find("progress").attributes("value")).toBe("3");
    expect(wrapper.find("progress").attributes("max")).toBe("9");
    await wrapper.setProps({ live: false });
    expect(wrapper.find("progress").attributes("value")).toBeUndefined();
    await wrapper.setProps({ live: true, progress: snapshot({ phase: "matching" }) });
    expect(wrapper.findAll(".scan-stages .done")).toHaveLength(3);
    expect(wrapper.find("button").exists()).toBe(false);
  });
  it("continues without local AI only by cancellation and prevents duplicate requests", async () => {
    let finish!: () => void;
    vi.mocked(cancelDownload).mockReturnValue(new Promise((resolve) => {
      finish = () => resolve({ enabled: false, runtimeAvailable: true, modelReady: false, downloading: false, downloadedBytes: 0, totalBytes: 0, modelName: "Fixture" });
    }));
    const wrapper = mount(ScanActivity, {
      props: { progress: snapshot({ phase: "interpreting", interpreted: 1, interpretationTotal: 4 }), history: [], language: "en", source: "https://agency.be", live: true },
    });
    expect(cancelDownload).not.toHaveBeenCalled();
    const skip = wrapper.get("button");
    expect(skip.text()).toBe("Continue without local AI");
    await skip.trigger("click");
    await skip.trigger("click");
    expect(cancelDownload).toHaveBeenCalledExactlyOnceWith();
    expect(skip.attributes("disabled")).toBeDefined();
    expect(skip.text()).toBe("Stopping local interpretation...");
    finish();
    await flushPromises();
    expect(wrapper.attributes("aria-busy")).toBe("true");
    expect(wrapper.find("progress").attributes("value")).toBe("1");
    expect(wrapper.emitted("publish")).toBeUndefined();
    expect(wrapper.emitted("approve")).toBeUndefined();
  });
  it("shows cancellation errors and allows an explicit retry", async () => {
    vi.mocked(cancelDownload).mockRejectedValueOnce(new Error("Could not stop local interpretation"));
    const wrapper = mount(ScanActivity, {
      props: { progress: snapshot({ phase: "interpreting", interpretationTotal: 4 }), history: [], language: "en", source: "https://agency.be", live: true },
    });
    await wrapper.get("button").trigger("click");
    await flushPromises();
    expect(wrapper.get('[role="alert"]').text()).toContain("Could not stop local interpretation");
    expect(wrapper.get("button").attributes("disabled")).toBeUndefined();
    await wrapper.get("button").trigger("click");
    await flushPromises();
    expect(cancelDownload).toHaveBeenCalledTimes(2);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
  });
  it("advances elapsed time without inventing crawl progress and clears its timer", async () => {
    vi.useFakeTimers();
    const wrapper = mount(ScanActivity, {
      props: {
        progress: null,
        history: [],
        language: "en",
        source: "https://agency.be",
        live: true,
      },
    });
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import your listings");
    await vi.advanceTimersByTimeAsync(3000);
    await nextTick();
    expect(wrapper.find(".scan-time").text()).toContain("0:03");
    expect(wrapper.find(".scan-current-stage").text()).toContain(
      "Preparing the scan",
    );
    expect(wrapper.find("progress").attributes("value")).toBeUndefined();
    expect(
      wrapper.findAll(".scan-counters strong").map((c) => c.text()),
    ).toEqual(["0", "0", "0", "0"]);
    wrapper.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
  it("uses a page fraction only while reading pages, then shows the actual preview fraction", async () => {
    const wrapper = mount(ScanActivity, {
      props: {
        progress: snapshot(),
        history: [],
        language: "en",
        source: "https://agency.be",
        live: true,
      },
    });
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import your listings");
    expect(wrapper.find("progress").attributes("value")).toBe("3");
    expect(wrapper.find("progress").attributes("max")).toBe("12");
    await wrapper.setProps({
      progress: snapshot({
        phase: "matching",
        pagesScanned: 12,
        uniqueListings: 6,
      }),
    });
    expect(wrapper.find("progress").attributes("value")).toBeUndefined();
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import your listings");
    expect(wrapper.find(".scan-extra-counts").text()).toContain(
      "Unique listings: 6",
    );
    await wrapper.setProps({
      progress: snapshot({
        phase: "thumbnails",
        thumbnailsProcessed: 2,
        thumbnailsTotal: 6,
      }),
    });
    expect(wrapper.find("progress").attributes("value")).toBe("2");
    expect(wrapper.find("progress").attributes("max")).toBe("6");
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import your listings");
    wrapper.unmount();
  });
  it("does not treat a finished partial scan as a complete inventory", () => {
    const wrapper = mount(ScanActivity, {
      props: {
        progress: snapshot({
          phase: "complete",
          complete: false,
          errors: 2,
          lastError: "Two pages could not be read",
        }),
        history: [],
        language: "en",
        source: "https://agency.be",
        live: true,
      },
    });
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Scan finished");
    expect(wrapper.text()).toContain("Two pages could not be read");
    expect(wrapper.text()).not.toContain("Sitemap scan complete");
    expect(wrapper.find(".spinning").exists()).toBe(false);
    wrapper.unmount();
  });
  it("changes the active import heading to the failed terminal heading without losing counters or the reason", async () => {
    const wrapper = mount(ScanActivity, {
      props: { progress: snapshot(), history: [], language: "en", source: "https://agency.be", live: true },
    });
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import your listings");
    await wrapper.setProps({
      progress: snapshot({ phase: "failed", complete: false, errors: 1, lastError: "Source unavailable" }),
    });
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Scan needs attention");
    expect(wrapper.find(".scan-current-stage").text()).toBe("Scan needs attention");
    expect(wrapper.find(".inline-warning").text()).toBe("Source unavailable");
    expect(wrapper.findAll(".scan-counters strong").map((item) => item.text().replace(/\s+/g, " ")))
      .toEqual(["2", "3 / 12", "2", "1"]);
    expect(wrapper.attributes("aria-busy")).toBe("false");
    expect(wrapper.find(".spinning").exists()).toBe(false);
    expect(wrapper.find("progress").attributes("value")).toBeUndefined();
    wrapper.unmount();
  });
});
