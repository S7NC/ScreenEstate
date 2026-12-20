import { afterEach, describe, expect, it, vi } from "vitest";
import { mount } from "@vue/test-utils";
import { nextTick } from "vue";
import ScanActivity from "./ScanProgress.vue";
import type { ScanProgress } from "./types";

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
  complete: null,
  message: "Reading property page",
  lastError: null,
  ...values,
});
afterEach(() => vi.useRealTimers());

describe("scan animation and truthful progress", () => {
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
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import Listing Scan");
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
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import Listing Scan");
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
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import Listing Scan");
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
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import Listing Scan");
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
    expect(wrapper.find(".scan-progress-heading h2").text()).toBe("Import Listing Scan");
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
