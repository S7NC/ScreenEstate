import { afterEach, describe, expect, it } from "vitest";
import { enableAutoUnmount, mount, type VueWrapper } from "@vue/test-utils";
import ListingEditor from "./ListingEditor.vue";
import type { Language, Listing } from "./types";

enableAutoUnmount(afterEach);

function listing(overrides: Partial<Listing> = {}): Listing {
  return {
    id: "imported-home",
    eventId: null,
    reference: null,
    title: "Imported home",
    description: "A home from the website",
    location: "",
    price: null,
    images: [],
    facts: { category: "residential", transaction: "sale", subtype: "house" },
    language: "",
    sourceUrl: "https://example.com/property",
    updatedAt: null,
    warnings: [],
    ...overrides,
  };
}

function editor(
  source = listing(),
  props: {
    language?: Language;
    busy?: boolean;
    issues?: string[];
    saveLabel?: string;
    canDiscard?: boolean;
  } = {},
) {
  return mount(ListingEditor, {
    props: { listing: source, language: "en", busy: false, ...props },
  });
}

async function save(wrapper: VueWrapper): Promise<Listing> {
  await wrapper.get("form").trigger("submit");
  const result = wrapper.emitted("save")?.at(-1)?.[0];
  expect(result).toBeDefined();
  return result as Listing;
}

describe("missing values and local drafts", () => {
  it.each([
    null,
    { amount: "123456.00000000001", currency: "", frequency: null },
  ])(
    "preserves missing currency, price and boolean answers on a no-op save (%j)",
    async (price) => {
      const source = listing({ price });
      const wrapper = editor(source);
      expect(
        (wrapper.get('[name="currency"]').element as HTMLInputElement).value,
      ).toBe("");
      expect(
        (wrapper.get('[name="price_mode"]').element as HTMLSelectElement).value,
      ).toBe("");
      expect(
        (wrapper.get('[name="has_building"]').element as HTMLSelectElement)
          .value,
      ).toBe("");
      expect(
        (wrapper.get('[name="country"]').element as HTMLSelectElement).value,
      ).toBe("");
      expect(
        (
          wrapper.get('[name="publicationLanguage"]')
            .element as HTMLSelectElement
        ).value,
      ).toBe("");
      const result = await save(wrapper);
      expect(result).toEqual(source);
      for (const key of [
        "price_basis",
        "price_mode",
        "has_building",
        "country",
        "garden",
        "bedrooms",
        "living_area",
      ]) {
        expect(result.facts).not.toHaveProperty(key);
      }
      expect(result).not.toHaveProperty("summary");
      expect(result).not.toHaveProperty("status");
    },
  );

  it("allows an incomplete private draft without missing-publication hints or HTML required controls", async () => {
    const source = listing({ title: "", description: "", facts: {} });
    const wrapper = editor(source);
    expect(wrapper.findAll("[required]")).toHaveLength(0);
    expect(wrapper.get("form").attributes()).toHaveProperty("novalidate");
    expect(
      wrapper.get('button[type="submit"]').attributes("disabled"),
    ).toBeUndefined();
    expect(wrapper.get('[name="title"]').attributes("maxlength")).toBe("160");
    expect(wrapper.get('[name="currency"]').attributes("maxlength")).toBe("3");
    expect(wrapper.find(".editor-issues").exists()).toBe(false);
    expect(wrapper.findAll(".field-issue")).toHaveLength(0);
    expect(wrapper.text()).not.toContain("Missing for publication");
    expect(wrapper.text()).toContain("leave the type unknown");
    expect(await save(wrapper)).toEqual(source);
  });

  it.each<Language>(["en", "nl", "fr", "de"])(
    "shows Unknown options without a checklist or missing-required hints in %s",
    async (language) => {
      const source = listing();
      const wrapper = editor(source, { language });
      const unknown = {
        en: "Unknown",
        nl: "Onbekend",
        fr: "Inconnu",
        de: "Unbekannt",
      }[language];
      for (const name of [
        "country",
        "jurisdiction",
        "has_building",
        "garden",
        "condition",
        "availability",
      ]) {
        const control = wrapper.get(`[name="${name}"]`);
        expect((control.element as HTMLSelectElement).value).toBe("");
        expect(control.get('option[value=""]').text()).toBe(unknown);
      }
      expect(wrapper.find(".editor-issues").exists()).toBe(false);
      expect(wrapper.findAll(".field-issue")).toHaveLength(0);
      expect(wrapper.text()).not.toMatch(
        /Publication checks|Publicatiecontroles|Contrôles de publication|Veröffentlichungsprüfung|Missing for publication|Ontbreekt voor publicatie|Manquant pour la publication|Fehlt zur Veröffentlichung/,
      );
      expect(await save(wrapper)).toEqual(source);
    },
  );

  it("does not mutate the source object or emitted snapshots", async () => {
    const source = listing({
      summary: "Original summary",
      status: "active",
      reference: "REF-1",
      images: ["https://example.com/1.jpg"],
      warnings: ["Original warning"],
    });
    const original = JSON.parse(JSON.stringify(source));
    Object.freeze(source.facts);
    Object.freeze(source.images);
    Object.freeze(source.warnings);
    Object.freeze(source);
    const wrapper = editor(source);
    await wrapper.get('[name="title"]').setValue("Edited home");
    await wrapper.get('[name="summary"]').setValue("Edited summary");
    await wrapper.get('[name="has_building"]').setValue("false");
    await wrapper
      .get('[name="images"]')
      .setValue("https://example.com/new.jpg");
    const first = await save(wrapper);
    expect(source).toEqual(original);
    expect(first.title).toBe("Edited home");
    expect(first.facts.has_building).toBe("false");
    await wrapper.get('[name="title"]').setValue("Edited again");
    expect(first.title).toBe("Edited home");
    expect(first.warnings).toEqual(source.warnings);
  });

  it("preserves unknown facts, versions, imported options, hidden values and legacy shapes on unrelated edits", async () => {
    const source = listing({
      eventId: "remote-event",
      status: "future-status",
      summary: null,
      facts: {
        category: "residential",
        transaction: "sale",
        subtype: "legacy-palace",
        "vastgoed-schema": "9.0",
        future_fact: ["keep", "these"],
        heating: "future-heater",
        has_building: "undecided",
        garden: "false",
        lift: ["false"],
        foreign_fact: "",
        temperature_min: "-12.1234567890123456789",
        living_area: ["000123.400"],
      },
      price: {
        amount: "000125000.1234567890123456789",
        currency: "OLD",
        frequency: "fortnight",
      },
      warnings: ["Source details unavailable"],
    });
    const wrapper = editor(source);
    expect(await save(wrapper)).toEqual(source);
    await wrapper.get('[name="title"]').setValue("Only the title changed");
    expect(await save(wrapper)).toEqual({
      ...source,
      title: "Only the title changed",
    });
    expect(
      wrapper
        .get('[name="has_building"]')
        .find('option[value="undecided"]')
        .text(),
    ).toBe("undecided");
    expect(
      (wrapper.get('[name="customSubtype"]').element as HTMLInputElement).value,
    ).toBe("legacy-palace");
    expect(
      (wrapper.get('[name="frequency"]').element as HTMLSelectElement).value,
    ).toBe("fortnight");
  });
});

describe("registry-driven controls", () => {
  it("orders the core fields, shows contextual essentials, and keeps optional groups collapsed", () => {
    const wrapper = editor();
    const names = wrapper
      .findAll("input,select,textarea")
      .map((control) => control.attributes("name"));
    expect(names.slice(0, 7)).toEqual([
      "transaction",
      "category",
      "subtype",
      "title",
      "summary",
      "country",
      "jurisdiction",
    ]);
    const essentials = wrapper.get(".publication-recommended-fields");
    expect(
      essentials
        .findAll("input,select")
        .map((control) => control.attributes("name")),
    ).toEqual(
      expect.arrayContaining([
        "living_area",
        "bedrooms",
        "bathrooms",
        "condition",
        "plot_area",
      ]),
    );
    expect(essentials.findAll("[required]")).toHaveLength(0);
    expect(
      wrapper.get(".publication-optional-sections").attributes("open"),
    ).toBeUndefined();
    expect(
      wrapper.get('[data-publication-group="Location"]').attributes("open"),
    ).toBeUndefined();
    expect(
      wrapper
        .find('[data-publication-group="Location"] [name="street"]')
        .exists(),
    ).toBe(true);
    expect(
      wrapper
        .get('[name="country"]')
        .findAll("option")
        .map((option) => option.attributes("value")),
    ).toEqual(["", "BE", "NL"]);
    expect(wrapper.get('[name="jurisdiction"]').text()).toContain("Flanders");
    expect(wrapper.findAll('input[type="number"]')).toHaveLength(0);
  });

  it("updates applicability on context changes without deleting hidden answers or the previous subtype", async () => {
    const source = listing({
      facts: {
        category: "residential",
        transaction: "sale",
        subtype: "house",
        bedrooms: "3",
        living_area: "123.4567890123456789",
        minimum_lease_months: "12",
      },
    });
    const wrapper = editor(source);
    await wrapper.get('[name="category"]').setValue("industrial");
    expect(wrapper.find('[name="bedrooms"]').exists()).toBe(false);
    expect(wrapper.find('[name="minimum_lease_months"]').exists()).toBe(false);
    expect(wrapper.text()).toContain("previous value is preserved");
    expect((await save(wrapper)).facts).toEqual({
      ...source.facts,
      category: "industrial",
    });
    await wrapper.get('[name="subtype"]').setValue("cold-storage");
    expect(
      wrapper
        .find('.publication-recommended-fields [name="temperature_min"]')
        .exists(),
    ).toBe(true);
    await wrapper.get('[name="transaction"]').setValue("rent");
    expect(
      wrapper
        .find('.publication-recommended-fields [name="minimum_lease_months"]')
        .exists(),
    ).toBe(true);
    expect((await save(wrapper)).facts.bedrooms).toBe("3");
  });

  it("supports category-specific and custom property types without inferring the category", async () => {
    const wrapper = editor(listing({ facts: {} }));
    expect(
      wrapper.get('[name="subtype"]').attributes("disabled"),
    ).toBeDefined();
    await wrapper.get('[name="category"]').setValue("land");
    expect(
      wrapper
        .get('[name="subtype"]')
        .find('option[value="garage-box"]')
        .exists(),
    ).toBe(true);
    expect(
      wrapper
        .get('[name="subtype"]')
        .find('option[value="apartment"]')
        .exists(),
    ).toBe(false);
    await wrapper.get('[name="subtype"]').setValue("__custom__");
    await wrapper.get('[name="customSubtype"]').setValue("Floating garden");
    expect((await save(wrapper)).facts).toEqual({
      category: "land",
      subtype: "Floating garden",
    });
  });

  it("renders a scalar one-value repeatable as a textarea but changes its shape only on explicit editing", async () => {
    const source = listing({
      facts: {
        category: "land",
        transaction: "sale",
        subtype: "building-land",
        utilities: "water",
      },
    });
    const wrapper = editor(source);
    const control = wrapper.get('textarea[name="utilities"]');
    expect((control.element as HTMLTextAreaElement).value).toBe("water");
    await wrapper.get('[name="title"]').setValue("New title");
    expect((await save(wrapper)).facts.utilities).toBe("water");
    await control.setValue("water\nelectricity");
    expect((await save(wrapper)).facts.utilities).toEqual([
      "water",
      "electricity",
    ]);
    await control.setValue("water");
    expect((await save(wrapper)).facts.utilities).toEqual(["water"]);
    await control.setValue("");
    expect((await save(wrapper)).facts).not.toHaveProperty("utilities");
  });

  it("uses tri-state booleans and text numerics, keeping absent optionals omitted", async () => {
    const wrapper = editor();
    const garden = wrapper.get('[name="garden"]');
    expect(garden.element.tagName).toBe("SELECT");
    expect((garden.element as HTMLSelectElement).value).toBe("");
    expect((await save(wrapper)).facts).not.toHaveProperty("garden");
    await garden.setValue("false");
    expect((await save(wrapper)).facts.garden).toBe("false");
    await garden.setValue("true");
    expect((await save(wrapper)).facts.garden).toBe("true");
    await garden.setValue("");
    const exact = "9007199254740993123456789.0000000000001";
    await wrapper.get('[name="living_area"]').setValue(exact);
    const result = await save(wrapper);
    expect(result.facts.living_area).toBe(exact);
    expect(result.facts).not.toHaveProperty("garden");
    expect(wrapper.get('[name="living_area"]').attributes("type")).toBe("text");
  });

  it.each(["2026-12-01", "2026-02-31", "sometime next year"])(
    "keeps imported date %s readable without native input data loss",
    async (date) => {
      const source = listing({
        facts: {
          category: "residential",
          transaction: "sale",
          subtype: "house",
          available_from: date,
        },
      });
      const wrapper = editor(source);
      const control = wrapper.get('[name="available_from"]');
      expect(control.attributes("type")).toBe(
        date === "2026-12-01" ? "date" : "text",
      );
      expect((control.element as HTMLInputElement).value).toBe(date);
      expect(await save(wrapper)).toEqual(source);
    },
  );
});

describe("pricing edits", () => {
  it("provides all five price modes, leaves currency blank, and derives total basis only from explicit amount input", async () => {
    const wrapper = editor();
    expect(
      wrapper
        .get('[name="price_mode"]')
        .findAll("option")
        .map((option) => option.attributes("value")),
    ).toEqual(["", "fixed", "from", "offers-from", "on-request", "auction"]);
    await wrapper.get('[name="price_mode"]').setValue("from");
    let result = await save(wrapper);
    expect(result.price).toBeNull();
    expect(result.facts).not.toHaveProperty("price_basis");
    const amount = "9007199254740993123456789.12345678901234567890";
    await wrapper.get('[name="amount"]').setValue(amount);
    result = await save(wrapper);
    expect(result.price).toEqual({ amount, currency: "", frequency: null });
    expect(result.facts.price_basis).toBe("total");
    await wrapper.get('[name="amount"]').setValue("");
    result = await save(wrapper);
    expect(result.price).toBeNull();
    expect(result.facts).not.toHaveProperty("price_basis");
  });

  it("does not invent price basis when only currency or price display is edited", async () => {
    const wrapper = editor(
      listing({ price: { amount: "1000", currency: "", frequency: null } }),
    );
    await wrapper.get('[name="currency"]').setValue("EUR");
    await wrapper.get('[name="price_mode"]').setValue("fixed");
    const result = await save(wrapper);
    expect(result.price).toEqual({
      amount: "1000",
      currency: "EUR",
      frequency: null,
    });
    expect(result.facts).not.toHaveProperty("price_basis");
  });

  it("does not derive price basis from an unanswered whitespace-only amount", async () => {
    const wrapper = editor();
    await wrapper.get('[name="amount"]').setValue("   ");
    const result = await save(wrapper);
    expect(result.price?.amount).toBe("   ");
    expect(result.price?.currency).toBe("");
    expect(result.facts).not.toHaveProperty("price_basis");
  });

  it("clears rates, basis, currency and recurrence only on an explicit on-request choice, and restores them in-session", async () => {
    const source = listing({
      price: { amount: "2500.000", currency: "EUR", frequency: "month" },
      facts: {
        category: "commercial",
        transaction: "rent",
        subtype: "office",
        price_mode: "fixed",
        price_basis: "total",
        rate_amount: "25",
        rate_area: "100",
        future_rate: "preserved",
      },
    });
    const wrapper = editor(source);
    await wrapper.get('[name="price_mode"]').setValue("on-request");
    const result = await save(wrapper);
    expect(result.price).toBeNull();
    expect(result.facts.price_mode).toBe("on-request");
    for (const key of ["price_basis", "rate_amount", "rate_area"])
      expect(result.facts).not.toHaveProperty(key);
    expect(result.facts.future_rate).toBe("preserved");
    expect(wrapper.find('[name="amount"]').exists()).toBe(false);
    await wrapper.get('[name="price_mode"]').setValue("fixed");
    expect(await save(wrapper)).toEqual(source);
  });

  it("does not silently repair imported on-request contradictions on mount or unrelated edits", async () => {
    const source = listing({
      price: { amount: "25", currency: "OLD", frequency: "future-period" },
      facts: {
        category: "land",
        transaction: "sale",
        subtype: "garage-box",
        price_mode: "on-request",
        price_basis: "future-basis",
        rate_amount: "5",
        rate_area: "5",
      },
    });
    const wrapper = editor(source);
    expect(wrapper.text()).toContain("Imported pricing is preserved");
    await wrapper.get('[name="summary"]').setValue("New summary");
    expect(await save(wrapper)).toEqual({ ...source, summary: "New summary" });
    await wrapper.get(".publication-pricing button").trigger("click");
    expect((await save(wrapper)).price).toBeNull();
  });

  it("preserves old recurrence until an explicit switch to sale, not a category change", async () => {
    const source = listing({
      price: { amount: "1250", currency: "", frequency: "fortnight" },
      facts: {
        category: "residential",
        transaction: "rent",
        subtype: "apartment",
      },
    });
    const wrapper = editor(source);
    await wrapper.get('[name="category"]').setValue("commercial");
    expect((await save(wrapper)).price?.frequency).toBe("fortnight");
    await wrapper.get('[name="transaction"]').setValue("sale");
    const result = await save(wrapper);
    expect(result.price).toEqual({ ...source.price, frequency: null });
    expect(result.facts).not.toHaveProperty("price_basis");
    expect(wrapper.find('[name="frequency"]').exists()).toBe(false);
  });

  it("does not restore rental recurrence after an explicit sale switch while using on-request pricing", async () => {
    const source = listing({
      price: { amount: "1250", currency: "EUR", frequency: "month" },
      facts: {
        category: "residential",
        transaction: "rent",
        subtype: "house",
        price_mode: "fixed",
      },
    });
    const wrapper = editor(source);
    await wrapper.get('[name="price_mode"]').setValue("on-request");
    await wrapper.get('[name="transaction"]').setValue("sale");
    await wrapper.get('[name="price_mode"]').setValue("fixed");
    expect((await save(wrapper)).price).toEqual({
      ...source.price,
      frequency: null,
    });
  });
});

describe("publication details and component API", () => {
  it("preserves and edits summary and status through the native availability mapping", async () => {
    const source = listing({ summary: "Original summary", status: "active" });
    const wrapper = editor(source);
    expect(
      (wrapper.get('[name="availability"]').element as HTMLSelectElement).value,
    ).toBe("available");
    expect(await save(wrapper)).toEqual(source);
    await wrapper.get('[name="summary"]').setValue("Updated summary");
    await wrapper.get('[name="availability"]').setValue("reserved");
    let result = await save(wrapper);
    expect(result.summary).toBe("Updated summary");
    expect(result.status).toBe("active");
    expect(result.facts.availability).toBe("reserved");
    await wrapper.get('[name="availability"]').setValue("let");
    expect((await save(wrapper)).status).toBe("rented");
    await wrapper.get('[name="availability"]').setValue("");
    result = await save(wrapper);
    expect(result.status).toBeNull();
    expect(result.facts).not.toHaveProperty("availability");
  });

  it("shows conflicting availability for review without filling or changing either value", async () => {
    const source = listing({
      status: "sold",
      facts: { category: "residential", availability: "available" },
    });
    const wrapper = editor(source);
    expect(
      (wrapper.get('[name="availability"]').element as HTMLSelectElement).value,
    ).toBe("");
    expect(wrapper.text()).toContain("conflicting or unknown availability");
    expect(await save(wrapper)).toEqual(source);
    await wrapper.get('[name="availability"]').setValue("sold");
    expect((await save(wrapper)).facts.availability).toBe("sold");
  });

  it.each([false, true])(
    "clears DTO reference explicitly rather than restoring the original (fact present: %s)",
    async (withFact) => {
      const source = listing({
        reference: "REF-42",
        facts: {
          category: "residential",
          ...(withFact ? { reference: "REF-42" } : {}),
        },
      });
      const wrapper = editor(source);
      await wrapper.get('[name="reference"]').setValue("");
      const result = await save(wrapper);
      expect(result.reference).toBeNull();
      expect(result.facts).not.toHaveProperty("reference");
      expect(
        (wrapper.get('[name="reference"]').element as HTMLInputElement).value,
      ).toBe("");
    },
  );

  it("keeps publication language blank independently of UI language and accepts explicit BCP 47 variants", async () => {
    const wrapper = editor(listing(), { language: "fr" });
    expect(
      (wrapper.get('[name="publicationLanguage"]').element as HTMLSelectElement)
        .value,
    ).toBe("");
    expect((await save(wrapper)).language).toBe("");
    await wrapper.get('[name="publicationLanguage"]').setValue("__custom__");
    await wrapper.get('[name="customLanguage"]').setValue("es-AR");
    expect((await save(wrapper)).language).toBe("es-AR");
    await wrapper.get('[name="publicationLanguage"]').setValue("de");
    expect((await save(wrapper)).language).toBe("de");
  });

  it("keeps invalid provided values' errors at their fields and unmapped errors visible without a checklist", async () => {
    const source = listing({
      facts: { category: "residential", has_building: "undecided" },
      price: { amount: "-1", currency: "eur", frequency: null },
      description: '{"text":"Not Markdown"}',
      status: "future-status",
      warnings: ["Imported source note"],
    });
    const issues = [
      "Review has_building: invalid boolean input",
      "Price requires an exact nonnegative decimal and an uppercase three-letter currency",
      "Description must be Markdown, not a JSON object",
      "Review status: unsupported value",
      "Conflicting exact source identity matches; manual review needed",
    ];
    const wrapper = editor(source, { issues });
    expect(wrapper.find(".editor-issues").exists()).toBe(false);
    expect(wrapper.findAll("ul")).toHaveLength(0);
    expect(wrapper.get(".editor-unmapped-issues").text()).toBe(issues[4]);
    expect(
      wrapper
        .get('[data-publication-field="has_building"] .field-issue')
        .text(),
    ).toBe(issues[0]);
    expect(
      wrapper.get('[data-publication-field="currency"] .field-issue').text(),
    ).toBe(issues[1]);
    expect(
      wrapper.get('[data-publication-field="description"] .field-issue').text(),
    ).toBe(issues[2]);
    expect(
      wrapper
        .get('[data-publication-field="availability"] .field-issue')
        .text(),
    ).toBe(issues[3]);
    expect(wrapper.get('[name="has_building"]').attributes("aria-invalid")).toBe(
      "true",
    );
    expect(await save(wrapper)).toEqual(source);
    await wrapper.setProps({ issues: [] });
    expect(wrapper.find(".editor-unmapped-issues").exists()).toBe(false);
    expect(wrapper.findAll(".field-issue")).toHaveLength(0);
    expect(wrapper.get(".editor-source-warnings").text()).toBe(
      "Imported source note",
    );
  });

  it("keeps errors for hidden fields and on-request pricing visible", () => {
    const wrapper = editor(
      listing({ facts: { category: "land", price_mode: "on-request" } }),
      {
        issues: ["Review temperature_min: invalid decimal input", "Invalid currency"],
      },
    );
    expect(wrapper.find('[name="temperature_min"]').exists()).toBe(false);
    expect(wrapper.find('[name="currency"]').exists()).toBe(false);
    expect(
      wrapper
        .get(".editor-unmapped-issues")
        .findAll("p")
        .map((p) => p.text()),
    ).toEqual(["Review temperature_min: invalid decimal input", "Invalid currency"]);
  });

  it("opens optional groups with errors so invalid provided facts are not hidden", () => {
    const wrapper = editor(
      listing({
        facts: { category: "residential", garden: "undecided", foreign_fact: "bad" },
      }),
      { issues: ["Review garden: invalid boolean input", "Invalid foreign_fact"] },
    );
    expect(
      wrapper.get(".publication-optional-sections").attributes("open"),
    ).toBeDefined();
    for (const key of ["garden", "foreign_fact"]) {
      const field = wrapper.get(`[data-publication-field="${key}"]`);
      expect(field.get(".field-issue").text()).toContain(key);
      expect(field.element.closest("details")?.open).toBe(true);
    }
    expect(wrapper.find(".editor-unmapped-issues").exists()).toBe(false);
  });

  it("respects saveLabel, busy, discard, close and source events", async () => {
    const wrapper = editor(listing(), {
      saveLabel: "Save and review next",
      canDiscard: true,
    });
    expect(wrapper.get('button[type="submit"]').text()).toBe(
      "Save and review next",
    );
    await wrapper.get(".modal-actions .text-button").trigger("click");
    expect(wrapper.emitted("source")).toEqual([
      ["https://example.com/property"],
    ]);
    await wrapper
      .findAll(".modal-actions button")
      .find((button) => button.text() === "Discard draft")!
      .trigger("click");
    expect(wrapper.emitted("discard")).toEqual([[]]);
    await wrapper.get(".close-button").trigger("click");
    expect(wrapper.emitted("close")).toEqual([[]]);
    await wrapper.setProps({ busy: true });
    expect(
      wrapper.get('button[type="submit"]').attributes("disabled"),
    ).toBeDefined();
    await wrapper.get("form").trigger("submit");
    expect(wrapper.emitted("save")).toBeUndefined();
  });

  it("shows ordered photo count and help without directly loading source images", async () => {
    const source = listing({
      images: [
        "https://example.com/2.jpg",
        "https://example.com/1.jpg",
        "https://example.com/1.jpg",
      ],
    });
    const wrapper = editor(source);
    expect(wrapper.get('[data-publication-field="images"]').text()).toContain(
      "3 photos",
    );
    expect(wrapper.get('[data-publication-field="images"]').text()).toContain(
      "The first is the cover",
    );
    expect(wrapper.findAll("img")).toHaveLength(0);
    expect(await save(wrapper)).toEqual(source);
    await wrapper
      .get('[name="images"]')
      .setValue("https://example.com/1.jpg\n\nhttps://example.com/2.jpg");
    expect((await save(wrapper)).images).toEqual([
      "https://example.com/1.jpg",
      "https://example.com/2.jpg",
    ]);
  });

  it("loads a replacement listing without carrying prior edits into it", async () => {
    const wrapper = editor();
    await wrapper.get('[name="amount"]').setValue("1000");
    const replacement = listing({
      id: "next",
      title: "Next listing",
      summary: null,
      status: null,
      facts: {},
      language: "nl-BE",
    });
    await wrapper.setProps({ listing: replacement });
    expect(await save(wrapper)).toEqual(replacement);
    expect(
      (wrapper.get('[name="customLanguage"]').element as HTMLInputElement)
        .value,
    ).toBe("nl-BE");
  });
});
