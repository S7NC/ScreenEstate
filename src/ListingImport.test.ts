import { enableAutoUnmount, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import { defineComponent, nextTick, ref } from "vue";
import ListingImport from "./ListingImport.vue";
import { validImportUrl } from "./import-source";
import { listingImportCopy } from "./listing-import-copy";
import type { Language } from "./types";

enableAutoUnmount(afterEach);

function setup(options: { url?: string; consent?: boolean; disabled?: boolean; language?: Language } = {}) {
  const url = ref(options.url ?? "https://agency.be/listings?category=homes");
  const consent = ref(options.consent ?? false);
  const disabled = ref(options.disabled ?? false);
  const language = ref<Language>(options.language ?? "en");
  const submit = vi.fn();
  const wrapper = mount(defineComponent({
    components: { ListingImport },
    setup: () => ({ url, consent, disabled, language, submit }),
    template: `<ListingImport v-model:url="url" v-model:consent="consent"
      :language="language" :disabled="disabled" @submit="submit" />`,
  }), { attachTo: document.body });
  return {
    wrapper, url, consent, disabled, language, submit,
    form: wrapper.get("form"),
    details: wrapper.get<HTMLDetailsElement>("details.import-source"),
    input: wrapper.get<HTMLInputElement>('input[name="source-url"]'),
    checkbox: wrapper.get<HTMLInputElement>('input[type="checkbox"]'),
    button: wrapper.get<HTMLButtonElement>('button[type="submit"]'),
  };
}

describe("listing import body", () => {
  it("prefills a collapsed native source with only the domain in its summary and never autostarts", async () => {
    const state = setup();
    expect(state.form.classes()).toContain("listing-import-form");
    expect(state.form.attributes("novalidate")).toBeUndefined();
    expect(state.details.element.open).toBe(false);
    expect(state.details.get(".import-source-label").text()).toBe("Import source");
    expect(state.details.get(".import-source-domain").text()).toBe("agency.be");
    expect(state.details.get("summary").text()).not.toContain("listings");
    expect(state.input.element.closest("details")).toBe(state.details.element);
    expect(state.input.element.value).toBe(state.url.value);
    expect(state.input.attributes("type")).toBe("url");
    expect(state.input.element.required).toBe(true);
    expect(state.wrapper.findAll('input[type="checkbox"]')).toHaveLength(1);
    expect(state.wrapper.findAll("button")).toHaveLength(1);
    expect(state.wrapper.find("h2").exists()).toBe(false);
    expect(state.wrapper.find("a, img, iframe").exists()).toBe(false);
    expect(state.button.element.disabled).toBe(true);
    await state.checkbox.setValue(true);
    expect(state.consent.value).toBe(true);
    expect(state.button.element.disabled).toBe(false);
    expect(state.submit).not.toHaveBeenCalled();
  });

  it("uses native summary activation for keyboard access without consent or submission", async () => {
    const state = setup();
    const summary = state.details.get<HTMLElement>("summary");
    expect(summary.attributes("role")).toBeUndefined();
    expect(summary.attributes("tabindex")).toBeUndefined();
    summary.element.focus();
    expect(document.activeElement).toBe(summary.element);
    await summary.trigger("keydown", { key: "Enter" });
    // jsdom does not synthesize the native click from keyboard activation.
    summary.element.click();
    await nextTick();
    expect(state.details.element.open).toBe(true);
    expect(document.activeElement).toBe(summary.element);
    expect(state.consent.value).toBe(false);
    expect(state.submit).not.toHaveBeenCalled();
    summary.element.click();
    expect(state.details.element.open).toBe(false);
  });

  it.each(["", "not a URL", "http://agency.be", "https://agency.local"])(
    "opens an invalid initial source and associates the visible error: %s", (url) => {
      const state = setup({ url, consent: true });
      expect(state.details.element.open).toBe(true);
      expect(state.input.attributes("aria-invalid")).toBe("true");
      const error = state.wrapper.get('[role="alert"]');
      expect(error.text()).toBe(listingImportCopy("en", "sourceInvalid"));
      expect(state.input.attributes("aria-describedby")?.split(" ")).toContain(error.attributes("id"));
      expect(state.button.element.disabled).toBe(true);
      expect(state.submit).not.toHaveBeenCalled();
    },
  );

  it("resets consent for edits and parent replacements, expanding invalid replacements without normalizing", async () => {
    const state = setup({ consent: true });
    await state.input.setValue("https://other-agency.be/path");
    expect(state.url.value).toBe("https://other-agency.be/path");
    expect(state.consent.value).toBe(false);
    await state.checkbox.setValue(true);
    state.url.value = "https://third-agency.be/path";
    await nextTick();
    expect(state.consent.value).toBe(false);
    await state.checkbox.setValue(true);
    state.url.value = " https://third-agency.be/path ";
    await nextTick();
    expect(state.consent.value).toBe(false);
    expect(state.details.element.open).toBe(true);
    expect(state.url.value).toBe(" https://third-agency.be/path ");
    // Native type=url sanitizes its displayed value, not the parent's model.
    expect(state.input.element.value).toBe("https://third-agency.be/path");
    expect(state.wrapper.find('[role="alert"]').exists()).toBe(true);
    await state.input.setValue("https://agency.be");
    expect(state.wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(state.input.attributes("aria-invalid")).toBeUndefined();
    expect(state.button.element.disabled).toBe(true);
    expect(state.submit).not.toHaveBeenCalled();
  });

  it("opens and focuses a closed invalid required input during native validation", async () => {
    const state = setup({ url: "" });
    state.details.element.open = false;
    await state.details.trigger("toggle");
    expect(state.input.element.checkValidity()).toBe(false);
    expect(state.details.element.open).toBe(true);
    expect(document.activeElement).toBe(state.input.element);
    expect(state.wrapper.get('[role="alert"]').text()).toBe(listingImportCopy("en", "sourceInvalid"));
    expect(state.submit).not.toHaveBeenCalled();
  });

  it("rechecks URL, consent and disabled on manual submits, then emits only submit without a payload", async () => {
    const state = setup();
    await state.form.trigger("submit");
    expect(state.submit).not.toHaveBeenCalled();
    await state.checkbox.setValue(true);
    state.disabled.value = true;
    await nextTick();
    expect(state.input.element.disabled).toBe(true);
    expect(state.checkbox.element.disabled).toBe(true);
    expect(state.button.element.disabled).toBe(true);
    await state.form.trigger("submit");
    expect(state.submit).not.toHaveBeenCalled();
    state.disabled.value = false;
    state.url.value = "https://agency.be/#fragment";
    await nextTick();
    await state.checkbox.setValue(true);
    await state.form.trigger("submit");
    expect(state.submit).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(state.input.element);
    await state.input.setValue("https://agency.be:443/listings");
    await state.checkbox.setValue(true);
    await state.form.trigger("submit");
    expect(state.submit).toHaveBeenCalledExactlyOnceWith();
  });

  it("blocks duplicate synchronous submits until the parent can apply its busy state", async () => {
    const state = setup({ consent: true });
    state.submit.mockImplementation(() => { state.disabled.value = true; });
    state.form.element.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    state.form.element.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    expect(state.submit).toHaveBeenCalledExactlyOnceWith();
    await nextTick();
    await state.form.trigger("submit");
    expect(state.submit).toHaveBeenCalledOnce();
    state.disabled.value = false;
    await nextTick();
    expect(state.submit).toHaveBeenCalledOnce();
    await state.form.trigger("submit");
    expect(state.submit).toHaveBeenCalledTimes(2);
  });

  it.each([
    ["en", "Start import"], ["nl", "Import starten"],
    ["fr", "D\u00e9marrer l\u2019import"], ["de", "Import starten"],
  ] as const)("localizes all body copy in %s", (language, start) => {
    const state = setup({ language, url: "" });
    expect(state.form.attributes("lang")).toBe(language);
    expect(state.button.text()).toBe(start);
    expect(state.details.get("summary").text()).toBe(listingImportCopy(language, "source"));
    expect(state.details.get("label").text()).toBe(listingImportCopy(language, "sourceUrl"));
    expect(state.wrapper.get(".listing-import-preview").text()).toBe(listingImportCopy(language, "preview"));
    expect(state.wrapper.get(".listing-import-consent").text()).toBe(listingImportCopy(language, "consent"));
    expect(state.wrapper.get(".import-source-help").text()).toBe(listingImportCopy(language, "sourceHelp"));
    expect(state.wrapper.get('[role="alert"]').text()).toBe(listingImportCopy(language, "sourceInvalid"));
    expect(state.input.element.labels?.[0]?.htmlFor).toBe(state.input.element.id);
    const helpId = state.input.attributes("aria-describedby")!.split(" ")[0];
    expect(state.wrapper.get(`[id="${helpId}"]`).text()).toBe(listingImportCopy(language, "sourceHelp"));
    expect(state.wrapper.get(`[id="${state.form.attributes("aria-describedby")}"]`).text())
      .toBe(listingImportCopy(language, "preview"));
    expect(state.checkbox.element.labels?.[0]?.htmlFor).toBe(state.checkbox.element.id);
  });

  it("updates copy reactively and gives simultaneous instances unique accessible IDs", async () => {
    const language = ref<Language>("en");
    const wrapper = mount(defineComponent({
      components: { ListingImport },
      setup: () => ({ url: ref(""), consent: ref(false), language }),
      template: `<div>
        <ListingImport v-model:url="url" v-model:consent="consent" :language="language" />
        <ListingImport v-model:url="url" v-model:consent="consent" :language="language" />
      </div>`,
    }));
    const ids = wrapper.findAll("[id]").map((element) => element.attributes("id"));
    expect(new Set(ids).size).toBe(ids.length);
    language.value = "fr";
    await nextTick();
    for (const component of wrapper.findAllComponents(ListingImport)) {
      expect(component.get("button").text()).toBe(listingImportCopy("fr", "start"));
      expect(component.get('[role="alert"]').text()).toBe(listingImportCopy("fr", "sourceInvalid"));
      expect(component.emitted("submit")).toBeUndefined();
    }
  });
});

describe("validImportUrl", () => {
  it.each([
    "https://agency.be", "HTTPS://AGENCY.BE", "https://agency.be:443/listings?q=home",
    "https://sub.agency.be/path?q=%23home", "https://xn--caf-dma.be/maison",
    "https://agency.be/a%20b", "https://agency.be/\u00e9",
  ])("accepts public HTTPS syntax without fetching or normalizing: %s", (url) => {
    expect(validImportUrl(url)).toBe(true);
  });

  it.each([
    "", "agency.be", "//agency.be", "/relative", "not a URL", "https://", "https:///agency.be",
    "http://agency.be", "ftp://agency.be", "javascript:alert(1)", "file:///agency.be",
    "https://agency.be:80", "https://agency.be:8443", "https://agency.be:0",
    "https://user:password@agency.be", "https://user@agency.be", "https://@agency.be", "https://:@agency.be",
    "https://agency.be/#top", "https://agency.be/#", "https://agency.be\\path", "https://agency.be\\@other.be",
    " https://agency.be", "https://agency.be ", "https://agency.be/a b", "https://agency.be/a\tb",
    "https://agency.be/a\nb", "https://agency.be/a\u0000b", "https://agency.be/a\u007fb", "https://agency.be/a\u0085b",
    "https://127.0.0.1", "https://192.0.2.1", "https://127.1", "https://2130706433", "https://0x7f000001",
    "https://[::1]", "https://[2001:db8::1]", "https://localhost", "https://intranet",
    ...["localhost", "local", "internal", "invalid", "test", "example", "onion", "home", "arpa"]
      .map((suffix) => `https://agency.${suffix}`),
    "https://agency.be.", "https://bad_name.be", "https://-agency.be", "https://agency-.be", "https://agency..be",
    `https://${"a".repeat(64)}.be`, `https://${`${"a".repeat(63)}.`.repeat(4)}be`,
    `https://agency.be/${"a".repeat(2048)}`, `https://agency.be/${"\u00e9".repeat(1024)}`,
  ])("rejects an ineligible import source: %s", (url) => {
    expect(validImportUrl(url)).toBe(false);
  });

  it("enforces the 2048-byte boundary for both ASCII and Unicode paths", () => {
    const prefix = "https://agency.be/";
    expect(validImportUrl(prefix + "a".repeat(2048 - prefix.length))).toBe(true);
    expect(validImportUrl(prefix + "a".repeat(2049 - prefix.length))).toBe(false);
    const unicodeUrl = prefix + "\u00e9".repeat(Math.floor((2048 - prefix.length) / 2))
      + "a".repeat((2048 - prefix.length) % 2);
    expect(new TextEncoder().encode(unicodeUrl).length).toBe(2048);
    expect(validImportUrl(unicodeUrl)).toBe(true);
    expect(validImportUrl(unicodeUrl + "a")).toBe(false);
  });
});
