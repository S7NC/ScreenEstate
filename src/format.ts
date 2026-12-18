import type { Change, Language, Price } from "./types";
import {
  fieldLabel,
  optionLabel,
  publicationFields,
} from "./publication-fields";

export function priceLabel(
  price: Price | null,
  onRequest: string,
  locale: string,
): string {
  if (!price) return onRequest;
  const [whole = "", decimals] = price.amount.split(".");
  const decimal = locale === "en" ? "." : ",";
  const separator = locale === "en" ? "," : locale === "fr" ? "\u202f" : ".";
  const amount =
    whole.replace(/\B(?=(\d{3})+(?!\d))/g, separator) +
    (decimals ? decimal + decimals : "");
  return `${price.currency === "EUR" ? "\u20ac" : price.currency} ${amount}`;
}
export function reviewFields(
  fields: Change["fields"],
  language: Language,
  missing: string,
) {
  const parse = (value: string): unknown => {
    try {
      return JSON.parse(value);
    } catch {
      return value;
    }
  };
  const object = (value: unknown): Record<string, unknown> =>
    value && typeof value === "object" && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : {};
  const display = (value: unknown, key: string): string => {
    if (value === null || value === undefined || value === "") return missing;
    if (Array.isArray(value))
      return value.length
        ? value.map((v) => display(v, key)).join("\n")
        : missing;
    if (typeof value === "object")
      return Object.entries(value)
        .map(([k, v]) => `${fieldLabel(k, language)}: ${display(v, k)}`)
        .join("\n");
    const definition = publicationFields.find(
      (f) => f.key === key.replace(/^facts\./, ""),
    );
    return definition?.type === "select" || definition?.type === "boolean"
      ? optionLabel(String(value), language)
      : String(value);
  };
  return fields.flatMap((field) => {
    const before = parse(field.before),
      after = parse(field.after);
    if (field.field === "facts" || field.field === "price") {
      const old = object(before),
        current = object(after);
      return [...new Set([...Object.keys(old), ...Object.keys(current)])]
        .filter(
          (key) =>
            JSON.stringify(old[key] ?? null) !==
            JSON.stringify(current[key] ?? null),
        )
        .map((key) => ({
          field: `${field.field}.${key}`,
          label: fieldLabel(`${field.field}.${key}`, language),
          before: display(old[key], key),
          after: display(current[key], key),
        }));
    }
    return [
      {
        field: field.field,
        label: fieldLabel(field.field, language),
        before: display(before, field.field),
        after: display(after, field.field),
      },
    ];
  });
}
