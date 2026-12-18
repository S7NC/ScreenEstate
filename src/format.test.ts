import { describe, expect, it } from "vitest";
import { priceLabel, reviewFields } from "./format";

describe("human-readable review values", () => {
  it("shows only changed facts instead of dumping the whole object as JSON", () => {
    const rows = reviewFields(
      [
        {
          field: "facts",
          before: '{"bedrooms":"3","country":"BE"}',
          after: '{"bedrooms":"4","country":"BE"}',
        },
      ],
      "en",
      "Missing",
    );
    expect(rows).toEqual([
      { field: "facts.bedrooms", label: "Bedrooms", before: "3", after: "4" },
    ]);
  });
  it("keeps missing values missing and numbers exact", () => {
    const rows = reviewFields(
      [
        {
          field: "price",
          before: "null",
          after:
            '{"amount":"9007199254740993.05","currency":"EUR","frequency":null}',
        },
      ],
      "en",
      "Missing",
    );
    expect(rows.find((r) => r.field === "price.amount")).toMatchObject({
      before: "Missing",
      after: "9007199254740993.05",
    });
    expect(rows.find((r) => r.field === "price.frequency")).toBeUndefined();
    expect(
      priceLabel(
        { amount: "9007199254740993.05", currency: "EUR", frequency: null },
        "Missing",
        "en",
      ),
    ).toBe("€ 9,007,199,254,740,993.05");
    expect(priceLabel(null, "Missing", "en")).toBe("Missing");
  });
  it("renders galleries in order without JSON brackets", () => {
    const rows = reviewFields(
      [
        {
          field: "images",
          before: '["https://agency.be/a.jpg"]',
          after: '["https://agency.be/b.jpg","https://agency.be/a.jpg"]',
        },
      ],
      "en",
      "Missing",
    );
    expect(rows[0]!.after).toBe(
      "https://agency.be/b.jpg\nhttps://agency.be/a.jpg",
    );
  });
});
