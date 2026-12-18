import { describe, expect, it } from "vitest";
import registry from "./publication-registry.json";
import {
  applicableFields,
  availabilityValue,
  editorText,
  essentialFields,
  factValue,
  fieldIssues,
  fieldLabel,
  optionLabel,
  presentedFields,
  publicationFields,
  publicationGroups,
  publicationRegistry,
  subtypeChoices,
} from "./publication-fields";
import type { Language, Listing } from "./types";

function listing(facts: Listing["facts"] = {}): Listing {
  return {
    id: "test",
    eventId: null,
    reference: null,
    title: "",
    description: "",
    location: "",
    price: null,
    images: [],
    facts,
    language: "",
    sourceUrl: null,
    updatedAt: null,
    warnings: [],
  };
}
const keys = (fields: readonly { key: string }[]) => fields.map((f) => f.key);

describe("publication registry", () => {
  it("exports every one of the 230 original field objects and upstream provenance", () => {
    expect(publicationRegistry).toBe(registry);
    expect(publicationFields).toBe(registry.fields);
    expect(publicationFields).toHaveLength(230);
    expect(new Set(keys(publicationFields)).size).toBe(230);
    expect(registry).toMatchObject({
      source: "https://vastgoed.org/specification/publication.json",
      sha256:
        "de94a1d8efc46aa7d4a5932e05a6b298457ff8e6c4d575bee1348975f6fe8bc6",
      version: "0.2.0-draft",
      verifiedOn: "2026-12-01",
    });
    for (const field of registry.fields) {
      expect(field.key).not.toBe("");
      expect(field.label).not.toBe("");
      expect(field.type).not.toBe("");
      expect(field.inputControl).not.toBe("");
      expect(typeof field.requiredByProfile).toBe("boolean");
      expect(field.wire).toEqual(["vastgoed", field.key, "<string value>"]);
      expect(publicationGroups).toContain(field.group);
    }
    expect(registry.fields.find((f) => f.key === "latitude")).toMatchObject({
      minimum: "-90",
      maximum: "90",
      inputControl: "decimal-text",
    });
    expect(registry.fields.find((f) => f.key === "building_use")).toMatchObject(
      { repeat: true, inputControl: "multi-select", scope: "building" },
    );
    expect(registry.subtypeCatalogue.vocabulary).toBe("open");
    expect(subtypeChoices("industrial")).toContain("cold-storage");
    expect(subtypeChoices("land")).toContain("garage-box");
    expect(subtypeChoices("future-category")).toEqual([]);
  });

  it("keeps undecided applicability open, exposing all 230 keys without inventing facts", () => {
    const source = listing();
    expect(keys(applicableFields(source))).toEqual(keys(publicationFields));
    expect(source.facts).toEqual({});
    expect(presentedFields(source)).toEqual([]);
  });

  it("applies category, transaction, jurisdiction and fact conditions from the registry", () => {
    const source = listing({
      category: "industrial",
      transaction: "sale",
      jurisdiction: "NL",
      subtype: "warehouse",
    });
    const fields = keys(applicableFields(source));
    expect(fields).not.toContain("bedrooms");
    expect(fields).not.toContain("minimum_lease_months");
    expect(fields).not.toContain("temperature_min");
    expect(fields).not.toContain("designated_flood_area");
    expect(fields).toContain("warehouse_area");
    source.facts.subtype = "cold-storage";
    expect(keys(applicableFields(source))).toContain("temperature_min");
    source.facts.transaction = "rent";
    expect(keys(applicableFields(source))).toContain("minimum_lease_months");
    source.facts.jurisdiction = "BE-VLG";
    expect(keys(applicableFields(source))).toContain("designated_flood_area");
    expect(
      keys(
        applicableFields(
          listing({ category: "residential", independent_dwelling: "true" }),
        ),
      ),
    ).not.toContain("shared_facilities");
    expect(
      keys(
        applicableFields(
          listing({ category: "residential", independent_dwelling: "false" }),
        ),
      ),
    ).toContain("shared_facilities");
  });

  it("hides conditional controls until the deciding context is answered, without changing applicability", () => {
    const source = listing({ category: "industrial" });
    expect(keys(applicableFields(source))).toContain("temperature_min");
    expect(keys(presentedFields(source))).not.toContain("temperature_min");
    expect(keys(presentedFields(source))).not.toContain("minimum_lease_months");
    expect(keys(presentedFields(source))).not.toContain(
      "designated_flood_area",
    );
  });

  it("uses the web recommendations for residential, parking, industrial and rental contexts", () => {
    expect(
      keys(
        essentialFields(listing({ category: "residential", subtype: "house" })),
      ),
    ).toEqual(
      expect.arrayContaining([
        "living_area",
        "bedrooms",
        "bathrooms",
        "condition",
        "plot_area",
      ]),
    );
    const apartment = keys(
      essentialFields(
        listing({
          category: "residential",
          subtype: "apartment",
          transaction: "rent",
        }),
      ),
    );
    expect(apartment).toEqual(
      expect.arrayContaining([
        "floor",
        "lift",
        "deposit",
        "minimum_lease_months",
        "charges_frequency",
        "furnishing",
      ]),
    );
    expect(apartment).not.toContain("plot_area");
    expect(
      keys(
        essentialFields(listing({ category: "land", subtype: "garage-box" })),
      ),
    ).toEqual(
      expect.arrayContaining([
        "parking_width",
        "parking_length",
        "parking_clearance",
        "parking_access",
      ]),
    );
    expect(
      keys(
        essentialFields(
          listing({ category: "industrial", subtype: "cold-storage" }),
        ),
      ),
    ).toEqual(
      expect.arrayContaining([
        "temperature_min",
        "temperature_max",
        "warehouse_area",
        "clear_height",
      ]),
    );
    expect(
      registry.fields.find((f) => f.key === "bedrooms")?.requiredByProfile,
    ).toBe(false);
  });
});

describe("publication captions and details", () => {
  it.each<Language>(["en", "nl", "fr", "de"])(
    "provides friendly core captions in %s and catalogue fallbacks",
    (language) => {
      expect(fieldLabel("living_area", language)).not.toBe("living_area");
      expect(fieldLabel("facts.living_area", language)).toBe(
        fieldLabel("living_area", language),
      );
      expect(fieldLabel("status", language)).toBe(
        fieldLabel("availability", language),
      );
      expect(fieldLabel("language", language)).toBe(
        fieldLabel("publicationLanguage", language),
      );
      expect(fieldLabel("price.currency", language)).toBe(
        fieldLabel("currency", language),
      );
      expect(fieldLabel("summary", language)).not.toBe("summary");
      expect(editorText("draftHelp", language)).not.toBe("draftHelp");
      expect(optionLabel("BE-VLG", language)).not.toBe("BE-VLG");
      expect(fieldLabel("power_capacity", language)).toBe(
        registry.fields.find((f) => f.key === "power_capacity")?.label,
      );
      expect(fieldLabel("future_fact", language)).toBe("Future fact");
    },
  );

  it("projects availability from the actual status mapping but never resolves conflicts by guessing", () => {
    const source = listing();
    expect(availabilityValue(source)).toBe("");
    source.status = "active";
    expect(availabilityValue(source)).toBe("available");
    source.facts.availability = "reserved";
    expect(availabilityValue(source)).toBe("reserved");
    source.status = "sold";
    expect(availabilityValue(source)).toBe("");
    delete source.facts.availability;
    expect(availabilityValue(source)).toBe("sold");
    source.status = "rented";
    expect(availabilityValue(source)).toBe("let");
    source.status = "future-status";
    expect(availabilityValue(source)).toBe("");
  });

  it("matches current field issues by key or caption rather than treating historical warnings as errors", () => {
    const issues = [
      "Review required: has_building",
      "Title and Markdown description are required",
      "Invalid currency",
      "Review status: unsupported value",
      "Unrelated warning",
    ];
    expect(fieldIssues("has_building", issues, "nl")).toEqual([issues[0]]);
    expect(fieldIssues("title", issues, "en")).toEqual([issues[1]]);
    expect(fieldIssues("availability", issues, "en")).toEqual([issues[3]]);
    expect(fieldIssues("garden", issues, "en")).toEqual([]);
    expect(
      fieldIssues(
        "frequency",
        ["Rental price requires an explicit recurrence"],
        "en",
      ),
    ).toHaveLength(1);
    expect(
      fieldIssues(
        "price_basis",
        ["Price basis must explicitly be total"],
        "en",
      ),
    ).toHaveLength(1);
    expect(
      fieldIssues("images", ["Gallery contains a non-public-HTTPS URL"], "en"),
    ).toHaveLength(1);
    expect(factValue(listing({ utilities: "water" }), "utilities")).toBe(
      "water",
    );
    expect(
      factValue(listing({ utilities: ["water", "electricity"] }), "utilities"),
    ).toBe("water\nelectricity");
  });
});
