import type { Language } from "./types";

export function suggestLanguage(locales?: readonly string[], timeZone?: string): Language {
  if (!locales) {
    try {
      locales = [...(navigator.languages ?? []), navigator.language];
    } catch {
      locales = [];
    }
  }
  for (const locale of locales) {
    const language = locale?.trim().toLowerCase().split(/[-_]/)[0];
    if (language === "nl" || language === "fr" || language === "de" || language === "en")
      return language;
  }
  if (timeZone === undefined) {
    try {
      timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    } catch {
      timeZone = "";
    }
  }
  // Timezones are only a coarse hint. Multilingual regions intentionally fall back.
  switch (timeZone) {
    case "Europe/Amsterdam": return "nl";
    case "Europe/Paris":
    case "Europe/Monaco": return "fr";
    case "Europe/Berlin":
    case "Europe/Busingen":
    case "Europe/Vienna": return "de";
    default: return "en";
  }
}
