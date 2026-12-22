import { enableAutoUnmount, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import ImportContext from "./ImportContext.vue";
import { importContextCopy } from "./import-context-copy";
import type { Change, Language, Listing } from "./types";

vi.mock("./api", () => ({ edit: vi.fn(), publish: vi.fn() }));
import * as api from "./api";

enableAutoUnmount(afterEach);
afterEach(() => {
  expect(api.edit).not.toHaveBeenCalled();
  expect(api.publish).not.toHaveBeenCalled();
});

function change(id = "one", facts: Listing["facts"] = {}): Change {
  return {
    id: `change-${id}`, listingId: id, title: `Property ${id}`, kind: "new",
    fields: [], revision: `revision-${id}`, canPublish: false,
    issues: ["Missing jurisdiction", "Missing has_building"],
    draft: {
      id, eventId: null, reference: `ref-${id}`, title: `Property ${id}`,
      description: "Imported description", location: "Somewhere", price: { amount: "123", currency: "EUR", frequency: null },
      images: ["https://agency.be/photo.jpg"], facts, language: "nl",
      sourceUrl: `https://agency.be/property/${id}`, updatedAt: null, warnings: [],
    },
  };
}
function setup(changes = [change()], language: Language = "en", busy = false) {
  return mount(ImportContext, { props: { changes, language, busy } });
}
async function choose(wrapper: VueWrapper, country = "BE", region = "BE-VLG", building = "") {
  await wrapper.get('[name="country"]').setValue(country);
  if (region) await wrapper.get('[name="jurisdiction"]').setValue(region);
  await wrapper.get('[name="has_building"]').setValue(building);
}
async function submit(wrapper: VueWrapper, confirm = true) {
  const checkbox = wrapper.get('[name="acknowledged"]');
  if (confirm && !checkbox.element.matches(":disabled")) await checkbox.setValue(true);
  await wrapper.get("form").trigger("submit");
}
function updates(wrapper: VueWrapper) {
  return wrapper.emitted("apply")?.[0]?.[0] as Array<{ id: string; revision: string; listing: Listing }>;
}

describe("optional shared import context", () => {
  it("starts collapsed with no guessed defaults, including for all 55 mixed imported properties", async () => {
    const changes = Array.from({ length: 55 }, (_, i) => change(String(i), {
      country: "BE", category: i % 2 ? "land" : "residential", offered_scope: i % 3 ? "unit" : "project",
    }));
    const original = JSON.stringify(changes);
    const wrapper = setup(changes);
    expect(wrapper.get("details").attributes("open")).toBeUndefined();
    expect(wrapper.get("summary").text()).toContain("Complete shared missing details");
    expect(wrapper.findAll("form")).toHaveLength(1);
    for (const select of wrapper.findAll("select")) expect(select.element.value).toBe("");
    expect(wrapper.get('[name="acknowledged"]').element).toHaveProperty("checked", false);
    expect(wrapper.get('[name="jurisdiction"]').element.matches(":disabled")).toBe(true);
    expect(wrapper.text()).toContain("55 imported drafts");
    await submit(wrapper, false);
    expect(wrapper.emitted("apply")).toBeUndefined();
    expect(JSON.stringify(changes)).toBe(original);
    expect(changes.every(({ draft }) => !Object.hasOwn(draft.facts, "jurisdiction")
      && !Object.hasOwn(draft.facts, "has_building"))).toBe(true);
  });

  it("emits the full pending scope's exact revisions and only chosen missing fields after explicit confirmation", async () => {
    const changes = Array.from({ length: 55 }, (_, i) => change(String(i), { country: "BE" }));
    const wrapper = setup(changes);
    await choose(wrapper);
    expect(wrapper.findAll("[data-change-id]")).toHaveLength(55);
    expect(wrapper.get('[data-change-id="change-54"]').text()).toContain("Region: Flanders");
    expect(wrapper.get('[data-change-id="change-54"]').text()).not.toContain("Existing building");
    await submit(wrapper, false);
    expect(wrapper.emitted("apply")).toBeUndefined();
    await submit(wrapper);
    expect(updates(wrapper)).toHaveLength(55);
    updates(wrapper).forEach((update, i) => {
      expect(update).toEqual({ id: changes[i]!.id, revision: changes[i]!.revision,
        listing: { ...changes[i]!.draft, facts: { country: "BE", jurisdiction: "BE-VLG" } } });
    });
    expect(changes[0]!.draft.facts).toEqual({ country: "BE" });
    await submit(wrapper, false);
    expect(wrapper.emitted("apply")).toHaveLength(1);
  });

  it.each(["BE-VLG", "BE-BRU", "BE-WAL", "NL"])("requires an explicitly selected schema-valid combination for %s", async (region) => {
    const wrapper = setup();
    const country = region === "NL" ? "NL" : "BE";
    await wrapper.get('[name="country"]').setValue(country);
    expect(wrapper.get('[name="jurisdiction"]').element).toHaveProperty("value", "");
    await submit(wrapper);
    expect(wrapper.emitted("apply")).toBeUndefined();
    await wrapper.get('[name="jurisdiction"]').setValue(region);
    await submit(wrapper);
    expect(updates(wrapper)[0]!.listing.facts).toEqual({ country, jurisdiction: region });
  });

  it("clears the region and acknowledgement on country changes, without automatically choosing NL", async () => {
    const wrapper = setup();
    await choose(wrapper);
    await wrapper.get('[name="acknowledged"]').setValue(true);
    await wrapper.get('[name="country"]').setValue("NL");
    expect(wrapper.get('[name="jurisdiction"]').element).toHaveProperty("value", "");
    expect(wrapper.get('[name="acknowledged"]').element).toHaveProperty("checked", false);
    expect(wrapper.findAll('[name="jurisdiction"] option').map((option) => option.attributes("value"))).toEqual(["", "NL"]);
    await submit(wrapper);
    expect(wrapper.emitted("apply")).toBeUndefined();
  });

  it.each(["true", "false"])("supports an independent explicit building answer %s without filling country or region", async (building) => {
    const wrapper = setup([change("land", { category: "land" }), change("project", { offered_scope: "project" })]);
    await wrapper.get('[name="has_building"]').setValue(building);
    await submit(wrapper, false);
    expect(wrapper.emitted("apply")).toBeUndefined();
    await submit(wrapper);
    expect(updates(wrapper).map(({ listing }) => listing.facts.has_building)).toEqual([building, building]);
    for (const { listing } of updates(wrapper)) {
      expect(Object.hasOwn(listing.facts, "country")).toBe(false);
      expect(Object.hasOwn(listing.facts, "jurisdiction")).toBe(false);
    }
  });

  it.each((["", "false", "true", [], ["true"], ["false", "true"]] as Array<string | string[]>)
    .map((value) => ({ value })))("never overwrites present building facts: $value", async ({ value }) => {
    const wrapper = setup([change("one", { has_building: value })]);
    await choose(wrapper, "BE", "BE-BRU", "true");
    await submit(wrapper);
    expect(updates(wrapper)[0]!.listing.facts).toEqual({ country: "BE", jurisdiction: "BE-BRU", has_building: value });
  });

  it.each([
    { country: "NL" }, { country: "" }, { country: ["BE"] }, { country: [] },
    { jurisdiction: "NL" }, { jurisdiction: "" }, { jurisdiction: ["BE-VLG"] },
    { country: "NL", jurisdiction: "BE-VLG" }, { country: "BE", jurisdiction: "BE-WAL" },
  ] as Listing["facts"][])("skips contradictory or non-scalar explicit context without any writes: %j", async (facts) => {
    const wrapper = setup([change("conflict", facts), change("safe")]);
    await choose(wrapper, "BE", "BE-VLG", "false");
    await submit(wrapper);
    expect(updates(wrapper).map(({ id }) => id)).toEqual(["change-safe"]);
    expect(wrapper.get(".import-context-skipped").text()).toContain(importContextCopy("en", "contextMismatch"));
  });

  it("fills only absent fields and deep-clones all retained data, including unknown facts, images and warnings", async () => {
    const original = change("one", { country: "BE", extension: ["one", "two"], source_jurisdiction: "BE-VLG" });
    original.kind = "update";
    original.draft.eventId = "public-event";
    original.draft.warnings = ["Source has no floor plan"];
    original.draft.summary = "Keep summary";
    original.draft.status = "active";
    const before = JSON.parse(JSON.stringify(original)) as Change;
    Object.freeze(original.draft.facts.extension);
    Object.freeze(original.draft.facts);
    Object.freeze(original.draft.images);
    Object.freeze(original.draft.warnings);
    Object.freeze(original.draft);
    const wrapper = setup([original]);
    await choose(wrapper, "BE", "BE-VLG", "false");
    await submit(wrapper);
    const listing = updates(wrapper)[0]!.listing;
    expect(listing).toEqual({ ...before.draft, facts: { ...before.draft.facts, jurisdiction: "BE-VLG", has_building: "false" } });
    expect(listing).not.toBe(original.draft);
    expect(listing.facts.extension).not.toBe(original.draft.facts.extension);
    expect(listing.images).not.toBe(original.draft.images);
    expect(listing.warnings).not.toBe(original.draft.warnings);
    expect(listing.price).not.toBe(original.draft.price);
    expect(original).toEqual(before);
  });

  it.each(["country", "jurisdiction", "has_building"] as const)("does not restore or replace a removed public baseline %s", async (field) => {
    const held = change("public");
    held.kind = "update";
    held.draft.eventId = "existing-event";
    held.fields = [{ field: "facts", before: JSON.stringify({ [field]: "" }), after: "{}" }];
    const wrapper = setup([held, change("safe")]);
    await choose(wrapper, "BE", "BE-VLG", "true");
    await submit(wrapper);
    expect(updates(wrapper).map(({ id }) => id)).toEqual(["change-safe"]);
    expect(wrapper.text()).toContain(importContextCopy("en", "publicFactHold"));
  });

  it.each(["not JSON", "null", "[]", '"unknown"'])("fails closed on unreadable public facts: %s", async (before) => {
    const held = change();
    held.kind = "update";
    held.fields = [{ field: "facts", before, after: "{}" }];
    const wrapper = setup([held]);
    await choose(wrapper);
    await submit(wrapper);
    expect(wrapper.emitted("apply")).toBeUndefined();
  });

  it.each([
    { source_country: "NL" }, { source_jurisdiction: "BE-WAL" },
    { source_has_building: "false" }, { source_has_building: ["true", "false"] },
    { source_jurisdiction: [] }, { source_country: "" },
    { country: "BE", source_country: "NL" },
    { jurisdiction: "BE-VLG", source_jurisdiction: "BE-WAL" },
  ] as Listing["facts"][])("skips retained source conflicts even without a warning: %j", async (facts) => {
    const wrapper = setup([change("held", facts), change("safe")]);
    await choose(wrapper, "BE", "BE-VLG", "true");
    await submit(wrapper);
    expect(updates(wrapper).map(({ id }) => id)).toEqual(["change-safe"]);
    expect(wrapper.text()).toContain(importContextCopy("en", "sourceConflict"));
  });

  it("permits matching source evidence but does not infer a building answer from it", async () => {
    const wrapper = setup([change("one", { source_country: ["BE"], source_jurisdiction: "BE-VLG", source_has_building: "true" })]);
    await choose(wrapper);
    await submit(wrapper);
    expect(updates(wrapper)[0]!.listing.facts).toEqual({ source_country: ["BE"], source_jurisdiction: "BE-VLG", source_has_building: "true", country: "BE", jurisdiction: "BE-VLG" });
  });

  it.each([
    null, "", "http://agency.be/property", "https://localhost/property", "https://127.0.0.1/",
    "https://[::1]/", "https://10.0.0.1/", "https://agency.local/", "https://intranet/",
    "https://agency.test/", "https://agency.example/", "https://agency.be:8443/",
    "https://user:pass@agency.be/", "https://@agency.be/", "https://agency.be/#fragment",
    "https://agency.be/#", "https://agency.be/a b", "https://agency.be/a\nb", "https://agency.be\\path",
    "https://agency.be./", "https://bad_name.be/", "https://", "/relative/path", `https://agency.be/${"a".repeat(2048)}`,
  ])("requires a public HTTPS imported source, rejecting %s", async (sourceUrl) => {
    const held = change("held");
    held.draft.sourceUrl = sourceUrl;
    const wrapper = setup([held, change("safe")]);
    await choose(wrapper);
    await submit(wrapper);
    expect(updates(wrapper).map(({ id }) => id)).toEqual(["change-safe"]);
    expect(wrapper.text()).toContain(importContextCopy("en", "sourceHold"));
  });

  it.each([
    "Conflicting exact source identity matches; ambiguous one-to-one assignment requires manual review",
    "Conflicting source aliases; ambiguous one-to-one assignment requires manual review",
    "Own relay inventory unavailable; matching needs review",
    "Conflicting own listings with this reference", "Multiple listing objects on one page; ambiguous source requires review",
    "Remote revision changed or disappeared; reload and reconcile this draft before approving",
    "Conflicting source values: reference", "Malformed listing", "Unresolved source identity", "Duplicate listing",
  ])("skips matching/source holds in either issues or warnings: %s", async (hold) => {
    const warning = change("warning");
    warning.draft.warnings = [hold];
    const issue = change("issue");
    issue.issues = [hold];
    const wrapper = setup([warning, issue, change("safe")]);
    await choose(wrapper);
    await submit(wrapper);
    expect(updates(wrapper).map(({ id }) => id)).toEqual(["change-safe"]);
  });

  it("skips pending deliveries and duplicate or inconsistent identities", async () => {
    const pending = { ...change("pending"), publicationBlocker: "pending-delivery" as const };
    const wrong = { ...change("wrong"), listingId: "another" };
    const stale = { ...change("stale"), revision: "" };
    const wrapper = setup([pending, wrong, stale, change("duplicate"), change("duplicate"), change("safe")]);
    await choose(wrapper);
    await submit(wrapper);
    expect(updates(wrapper).map(({ id }) => id)).toEqual(["change-safe"]);
  });

  it("rejects duplicate entries even when they reference the same draft object", async () => {
    const duplicate = change("duplicate");
    const wrapper = setup([duplicate, duplicate, change("safe")]);
    await choose(wrapper);
    await submit(wrapper);
    expect(updates(wrapper).map(({ id }) => id)).toEqual(["change-safe"]);
  });

  it("does not emit for already present requested fields or an empty scope", async () => {
    const wrapper = setup([change("done", { country: "BE", jurisdiction: "BE-VLG", has_building: "true" })]);
    await choose(wrapper, "BE", "BE-VLG", "false");
    await submit(wrapper);
    expect(wrapper.emitted("apply")).toBeUndefined();
    expect(wrapper.text()).toContain(importContextCopy("en", "nothingMissing"));
    await wrapper.setProps({ changes: [] });
    await submit(wrapper);
    expect(wrapper.emitted("apply")).toBeUndefined();
  });

  it("requires fresh confirmation whenever choices, revisions, draft content or the pending scope change", async () => {
    const wrapper = setup();
    await choose(wrapper);
    const changes = [change()];
    for (const update of [
      async () => wrapper.get('[name="has_building"]').setValue("true"),
      async () => { changes[0]!.revision = "new-revision"; await wrapper.setProps({ changes: JSON.parse(JSON.stringify(changes)) }); },
      async () => { changes[0]!.draft.facts.country = "BE"; await wrapper.setProps({ changes: JSON.parse(JSON.stringify(changes)) }); },
      async () => wrapper.setProps({ changes: [change(), change("added")] }),
    ]) {
      await wrapper.get('[name="acknowledged"]').setValue(true);
      await update();
      expect(wrapper.get('[name="acknowledged"]').element).toHaveProperty("checked", false);
      await submit(wrapper, false);
      expect(wrapper.emitted("apply")).toBeUndefined();
    }
  });

  it("honors parent busy state even for direct submission with prior consent", async () => {
    const wrapper = setup();
    await choose(wrapper);
    await wrapper.get('[name="acknowledged"]').setValue(true);
    await wrapper.setProps({ busy: true });
    expect(wrapper.get("form").attributes("aria-busy")).toBe("true");
    for (const control of wrapper.findAll("select, input, button")) expect(control.element.matches(":disabled")).toBe(true);
    await submit(wrapper, false);
    expect(wrapper.emitted("apply")).toBeUndefined();
    await wrapper.setProps({ busy: false });
    await submit(wrapper, false);
    expect(updates(wrapper)).toHaveLength(1);
  });

  it.each(["en", "nl", "fr", "de"] as const)("localizes all controls, scope, consent and explanations in %s", async (language) => {
    const wrapper = setup([change("safe"), { ...change("held"), publicationBlocker: "pending-delivery" }], language);
    expect(wrapper.get("details").attributes("lang")).toBe(language);
    expect(wrapper.get("summary").text()).toContain(importContextCopy(language, "title"));
    await choose(wrapper, "BE", "BE-WAL", "false");
    for (const key of ["help", "warning", "choices", "country", "jurisdiction", "has_building", "unanswered", "BE", "NL", "BE-WAL", "buildingPresent", "buildingAbsent", "reviewHold", "privateOnly"] as const) {
      expect(wrapper.text()).toContain(importContextCopy(language, key));
    }
    expect(wrapper.text()).toContain(importContextCopy(language, "scope", { count: 1, total: 2 }));
    expect(wrapper.text()).toContain(importContextCopy(language, "confirm", { count: 1 }));
    expect(wrapper.text()).not.toMatch(/Publication checks|Publicatiecontroles|contr\u00f4les de publication|Ver\u00f6ffentlichungspr\u00fcfungen/i);
    expect(wrapper.get('button[type="submit"]').text()).toBe(importContextCopy(language, "apply", { count: 1 }));
    expect(wrapper.text()).not.toMatch(/\{(?:count|total)\}/);
    for (const select of wrapper.findAll("select")) {
      expect(wrapper.get(`label[for="${select.attributes("id")}"]`).text()).not.toBe("");
    }
  });
});
