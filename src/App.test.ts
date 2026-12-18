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
  edit: vi.fn(),
  discard: vi.fn(),
  publish: vi.fn(),
  retry: vi.fn(),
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
    identity: {
      publicKey: "public-key",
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

beforeEach(() => {
  vi.resetAllMocks();
  data = fixture();
  vi.mocked(api.state).mockImplementation(async () => clone(data));
  vi.mocked(api.load).mockImplementation(async () => clone(data));
  vi.mocked(api.onScanProgress).mockResolvedValue(() => {});
});

describe("real scan activity", () => {
  async function begin() {
    await button("Sync website").trigger("click");
    const dialog = wrapper.find('[role="dialog"]');
    await dialog.find('input[type="checkbox"]').setValue(true);
    await dialog.find("form").trigger("submit");
    await flushPromises();
  }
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
    await begin();
    expect(api.onScanProgress).toHaveBeenCalledOnce();
    expect(
      vi.mocked(api.onScanProgress).mock.invocationCallOrder[0],
    ).toBeLessThan(vi.mocked(api.scan).mock.invocationCallOrder[0]!);
    const [url, id] = vi.mocked(api.scan).mock.calls[0]!;
    expect(url).toBe("https://agency.be");
    expect(id).toMatch(/^[a-f0-9-]{36}$/);
    expect(wrapper.find(".scan-progress").exists()).toBe(true);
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
    await begin();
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
    await begin();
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
    await begin();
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
    await begin();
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
