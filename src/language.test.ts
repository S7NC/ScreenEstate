import { afterEach, describe, expect, it, vi } from "vitest";
import { suggestLanguage } from "./language";

afterEach(() => vi.restoreAllMocks());

describe("local language suggestion", () => {
  it.each([
    ["nl-BE", "nl"], ["fr-BE", "fr"], ["de-CH", "de"],
    ["en-GB", "en"], ["FR_fr", "fr"], [" nl-NL ", "nl"],
  ])("uses a supported device language from %s", (locale, expected) => {
    expect(suggestLanguage([locale], "Europe/Brussels")).toBe(expected);
  });
  it("respects ordered language preferences rather than choosing from a country", () => {
    expect(suggestLanguage(["es-ES", "fr-BE", "nl-BE"], "Europe/Amsterdam")).toBe("fr");
    expect(suggestLanguage(["en-US", "nl-NL"], "Europe/Amsterdam")).toBe("en");
  });
  it.each([
    ["Europe/Amsterdam", "nl"], ["Europe/Paris", "fr"], ["Europe/Monaco", "fr"],
    ["Europe/Berlin", "de"], ["Europe/Busingen", "de"], ["Europe/Vienna", "de"],
  ])("uses %s as a fallback only without supported device preferences", (zone, expected) => {
    expect(suggestLanguage(["es-ES"], zone)).toBe(expected);
  });
  it.each(["Europe/Brussels", "Europe/Zurich", "Europe/Luxembourg", "UTC", "Asia/Tokyo", ""])(
    "does not invent a language for ambiguous or unknown zone %s", (zone) => {
      expect(suggestLanguage([], zone)).toBe("en");
    },
  );
  it("reads only device preferences and consults timezone only when needed", () => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr-BE"]);
    const timezone = vi.spyOn(Intl, "DateTimeFormat").mockImplementation(() => {
      throw new Error("Unavailable timezone");
    });
    expect(suggestLanguage()).toBe("fr");
    expect(timezone).not.toHaveBeenCalled();
    expect(suggestLanguage([])).toBe("en");
  });
});
