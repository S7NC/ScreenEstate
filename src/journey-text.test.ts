import { describe, expect, it } from "vitest";
import { journeyText } from "./journey-text";
import type { Language } from "./types";

const languages: Language[] = ["en", "nl", "fr", "de"];

describe("journey copy", () => {
  it.each(languages)("provides welcome copy and substitutes every counter value in %s", (language) => {
    for (const key of ["welcomeTitle", "welcomeBody", "chooseLanguage", "signature"] as const) {
      expect(journeyText(key, language).length).toBeGreaterThan(0);
    }
    expect(journeyText("workflowCount", language, { n: 2, total: 7 })).toMatch(/2.*7/);
    expect(journeyText("workflowCount", language)).toContain("{n}");
    expect(journeyText("workflowCount", language)).toContain("{total}");
    expect(journeyText("workflowCount", language, { n: 0, total: 0 })).toMatch(/0.*0/);
    expect(journeyText("workflowCount", language, { n: "3", total: "12" })).toMatch(/3.*12/);
    expect(journeyText("workflowCount", language, { n: 2 })).toContain("{total}");
  });
});
