import { enableAutoUnmount, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import PublishActivity from "./PublishActivity.vue";
import { publishCopy, type PublishCopyKey } from "./publish-copy";
import type { Language, PublishProgress } from "./types";

enableAutoUnmount(afterEach);
afterEach(() => vi.useRealTimers());

const snapshot = (values: Partial<PublishProgress> = {}): PublishProgress => ({
  batchId: "batch-1",
  phase: "publishing",
  total: 3,
  processed: 0,
  accepted: 0,
  pendingImages: 0,
  failed: 0,
  rejected: 0,
  held: 0,
  notAttempted: 0,
  currentTitle: null,
  message: "",
  outcomes: [],
  ...values,
});

const outcome = (
  id: string,
  status: PublishProgress["outcomes"][number]["status"],
  eventId: string | null = `event-${id}`,
): PublishProgress["outcomes"][number] => ({
  id, title: `Property ${id}`, status, eventId, error: null,
});

const completed = (values: Partial<PublishProgress> = {}) => snapshot({
  phase: "complete", total: 2, processed: 2, accepted: 2,
  outcomes: [outcome("a", "accepted"), outcome("b", "accepted")],
  ...values,
});

function render(progress = snapshot(), options: {
  language?: Language;
  running?: boolean;
  busy?: boolean;
  offerVerification?: boolean;
  includesDemo?: boolean;
} = {}) {
  return mount(PublishActivity, {
    props: { progress, language: "en", running: true, ...options },
    attachTo: document.body,
  });
}

describe("publishing activity", () => {
  it("shows real attempts and stage without advancing on a clock", async () => {
    vi.useFakeTimers();
    const wrapper = render(snapshot({ phase: "preparing", total: 12 }));
    expect(wrapper.get("h2").text()).toBe("Publishing your listings");
    expect(wrapper.get("h2").attributes("id")).toBe("dialog-title");
    expect(wrapper.get(".publish-stage").text()).toBe("Preparing your listings");
    expect(wrapper.get(".publish-attempt-count").text()).toBe("0 / 12 attempts processed");
    expect(wrapper.get("progress").attributes()).toMatchObject({ value: "0", max: "12" });
    expect(wrapper.findAll(".publish-attempt-marks .is-processed")).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(60000);
    expect(wrapper.get(".publish-attempt-count").text()).toBe("0 / 12 attempts processed");
    expect(vi.getTimerCount()).toBe(0);
    expect(wrapper.text()).not.toContain("%");
    expect(wrapper.findAll("button")).toHaveLength(0);
    expect(wrapper.emitted()).toEqual({});

    await wrapper.setProps({ progress: snapshot({ total: 12, processed: 3, accepted: 2, pendingImages: 1, currentTitle: "Canal house" }) });
    expect(wrapper.get(".publish-stage").text()).toBe("Sending listings to your relay");
    expect(wrapper.get("progress").attributes("value")).toBe("3");
    expect(wrapper.get(".publish-attempt-count").text()).toBe("3 / 12 attempts processed");
    expect(wrapper.findAll(".publish-attempt-marks .is-processed")).toHaveLength(3);
    expect(wrapper.get(".publish-current").text()).toContain("Canal house");
    expect(wrapper.get(".publish-count-accepted dd").text()).toBe("2");
    expect(wrapper.get(".publish-count-pendingImages dd").text()).toBe("1");
    expect(wrapper.text()).toContain(publishCopy("en", "pendingNote"));
  });

  it("does not render a fabricated fraction when the batch has no listings", () => {
    const wrapper = render(snapshot({ total: 0, phase: "preparing" }));
    expect(wrapper.get(".publish-attempt-count").text()).toBe("0 / 0 attempts processed");
    expect(wrapper.find("progress").exists()).toBe(false);
    expect(wrapper.find(".publish-attempt-marks").exists()).toBe(false);
  });

  it("settles immediately on actual success and emits close and optional verification", async () => {
    const wrapper = render(snapshot(), { offerVerification: true });
    await wrapper.setProps({ progress: completed(), running: false });
    expect(wrapper.get("h2").text()).toBe("Your portfolio is published");
    expect(wrapper.get(".publish-success-count").text()).toBe("2 listings accepted by your relay.");
    expect(wrapper.classes()).toContain("is-success");
    expect(wrapper.find(".publish-check-ring").exists()).toBe(true);
    expect(wrapper.find(".publish-scan-line").exists()).toBe(false);
    expect(wrapper.find("progress").exists()).toBe(false);
    expect(wrapper.find("details").attributes("open")).toBeUndefined();
    expect(wrapper.text()).toContain(publishCopy("en", "relayNote"));
    const buttons = wrapper.findAll("button");
    expect(buttons.map((button) => button.text())).toEqual(["View listings", "Connect your domain (optional)"]);
    await buttons[0]!.trigger("click");
    await buttons[1]!.trigger("click");
    expect(wrapper.emitted("close")).toEqual([[]]);
    expect(wrapper.emitted("verify")).toEqual([[]]);
    expect(wrapper.emitted("retry")).toBeUndefined();
  });

  it("does not offer verification unless requested, even after success", () => {
    const wrapper = render(completed(), { running: false });
    expect(wrapper.findAll("button").map((button) => button.text())).toEqual(["View listings"]);
  });

  it.each(["en", "nl", "fr", "de"] as const)("celebrates demo-only completion truthfully without retry or profile publication in %s", async (language) => {
    const outcomes = [outcome("a", "demo", null), outcome("b", "demo", null)];
    const wrapper = render(completed({ accepted: 0, outcomes }), { language, running: false, offerVerification: true });
    expect(wrapper.get("h2").text()).toBe(publishCopy(language, "demoTitle"));
    expect(wrapper.classes()).toContain("is-success");
    expect(wrapper.find(".publish-check").exists()).toBe(true);
    expect(wrapper.get(".publish-demo-count").text()).toBe(publishCopy(language, "demoCount", { count: 2 }));
    expect(wrapper.get(".publish-description").text()).toBe(publishCopy(language, "demoNote"));
    expect(wrapper.text()).not.toContain(publishCopy(language, "relayNote"));
    expect(wrapper.text()).not.toContain(publishCopy(language, "successCount", { count: 2 }));
    expect(wrapper.findAll(".publish-outcome-status").map((status) => status.text())).toEqual(["Demo", "Demo"]);
    expect(wrapper.findAll("button").map((button) => button.text())).toEqual([publishCopy(language, "viewListings")]);
    expect(wrapper.props("progress").outcomes.every((item) => item.eventId === null)).toBe(true);
    await wrapper.get("button").trigger("click");
    expect(wrapper.emitted("close")).toEqual([[]]);
    expect(wrapper.emitted("retry")).toBeUndefined();
    expect(wrapper.emitted("verify")).toBeUndefined();
  });

  it.each(["en", "nl", "fr", "de"] as const)("separates real acceptance from simulated success in %s", (language) => {
    const wrapper = render(completed({ accepted: 1, outcomes: [outcome("a", "accepted"), outcome("b", "demo", null)] }), { language, running: false, offerVerification: true });
    expect(wrapper.classes()).toContain("is-success");
    expect(wrapper.get("h2").text()).toBe(publishCopy(language, "mixedSuccessTitle"));
    expect(wrapper.findAll(".publish-success-count").map((count) => count.text())).toEqual([
      publishCopy(language, "successCount", { count: 1 }), publishCopy(language, "demoCount", { count: 1 }),
    ]);
    expect(wrapper.get(".publish-description").text()).toBe(publishCopy(language, "relayNote"));
    expect(wrapper.get(".publish-demo-note").text()).toBe(publishCopy(language, "demoNote"));
    expect(wrapper.findAll(".publish-results li")[1]!.text()).not.toContain(publishCopy(language, "accepted"));
    expect(wrapper.findAll("button").map((button) => button.text())).toEqual([
      publishCopy(language, "viewListings"), publishCopy(language, "verify"),
    ]);
  });

  it("keeps demos separate from attention in a mixed partial batch and never retries them", async () => {
    const wrapper = render(snapshot({ phase: "complete", total: 4, processed: 4, accepted: 1, failed: 1, outcomes: [
      outcome("a", "accepted"), outcome("b", "demo", null), outcome("c", "demo"), outcome("d", "failed"),
    ] }), { running: false });
    expect(wrapper.get("h2").text()).toBe("1 published, 1 needs attention");
    expect(wrapper.classes()).not.toContain("is-success");
    expect(wrapper.get(".publish-count-accepted dd").text()).toBe("1");
    expect(wrapper.get(".publish-count-demo dd").text()).toBe("2");
    expect(wrapper.get(".publish-count-failedStatus dd").text()).toBe("1");
    expect(wrapper.get(".publish-demo-note").text()).toBe(publishCopy("en", "demoNote"));
    await wrapper.get("button.publish-primary").trigger("click");
    expect(wrapper.emitted("retry")).toEqual([[["d"]]]);
  });

  it.each(["en", "nl", "fr", "de"] as const)("does not promise to send demo listings while running in %s", async (language) => {
    const wrapper = render(snapshot(), { language, includesDemo: true });
    expect(wrapper.get(".publish-description").text()).toBe(publishCopy(language, "demoRunningBody"));
    expect(wrapper.get(".publish-stage").text()).toBe(publishCopy(language, "demoPublishing"));
    expect(wrapper.classes()).not.toContain("is-success");
    expect(wrapper.find(".publish-count-demo").exists()).toBe(false);
    await wrapper.setProps({ includesDemo: false, progress: snapshot({ processed: 1, outcomes: [outcome("a", "demo", null)] }) });
    expect(wrapper.get(".publish-description").text()).toBe(publishCopy(language, "demoRunningBody"));
    expect(wrapper.get(".publish-count-demo dd").text()).toBe("1");
  });

  it("uses singular success and attempt copy for a one-listing batch", () => {
    const wrapper = render(completed({ total: 1, processed: 1, accepted: 1, outcomes: [outcome("a", "accepted")] }), { running: false });
    expect(wrapper.get(".publish-success-count").text()).toBe("1 listing accepted by your relay.");
    expect(wrapper.get(".publish-attempt-count").text()).toBe("1 / 1 attempt processed");
  });

  it.each(["preparing", "publishing", "failed"] as const)("never celebrates accepted counts in phase %s", (phase) => {
    const wrapper = render(completed({ phase }), { running: false, offerVerification: true });
    expect(wrapper.classes()).not.toContain("is-success");
    expect(wrapper.find(".publish-check").exists()).toBe(false);
    expect(wrapper.text()).not.toContain("Your portfolio is published");
    expect(wrapper.text()).not.toContain("Verify publication");
  });

  it.each(["pendingImages", "failed", "rejected", "held", "notAttempted"] as const)("does not celebrate when %s is nonzero", (key) => {
    const wrapper = render(completed({ [key]: 1 }), { running: false, offerVerification: true });
    expect(wrapper.classes()).not.toContain("is-success");
    expect(wrapper.get("h2").text()).toBe("2 published, 1 needs attention");
    expect(wrapper.find(".publish-seal").exists()).toBe(false);
    expect(wrapper.text()).not.toContain("Verify publication");
  });

  it("also rejects contradictory outcomes and empty complete batches as all-success", async () => {
    const wrapper = render(completed({ outcomes: [outcome("a", "pending-images")] }), { running: false });
    expect(wrapper.classes()).not.toContain("is-success");
    await wrapper.setProps({ progress: completed({ total: 0, processed: 0, accepted: 0, outcomes: [] }) });
    expect(wrapper.get("h2").text()).toBe("No listings were published");
    expect(wrapper.find(".publish-seal").exists()).toBe(false);
  });

  it("shows truthful partial counts and every result, including errors", () => {
    const outcomes = [
      outcome("a", "accepted"), outcome("b", "pending-images"),
      { ...outcome("c", "failed"), error: "Connection lost" },
      { ...outcome("d", "rejected"), error: "Relay policy rejected this listing" },
      outcome("e", "held", null), outcome("f", "not-attempted", null),
    ];
    const wrapper = render(snapshot({ phase: "complete", total: 6, processed: 4, accepted: 1, pendingImages: 1, failed: 1, rejected: 1, held: 1, notAttempted: 1, outcomes }), { running: false, offerVerification: true });
    expect(wrapper.get("h2").text()).toBe("1 published, 5 need attention");
    expect(wrapper.get("details").attributes("open")).toBeDefined();
    expect(wrapper.findAll(".publish-results li")).toHaveLength(6);
    expect(wrapper.findAll(".publish-outcome-status").map((item) => item.text())).toEqual([
      "Published", "Images pending", "Failed", "Rejected", "Held for review", "Not attempted",
    ]);
    expect(wrapper.text()).toContain("Connection lost");
    expect(wrapper.text()).toContain("Relay policy rejected this listing");
    expect(wrapper.text()).not.toContain("Your portfolio is published");
    expect(wrapper.text()).not.toContain("Verify publication");
    expect(wrapper.get(".publish-attempt-count").text()).toBe("4 / 6 attempts processed");
  });

  it("retries only existing eligible immutable deliveries, on explicit request", async () => {
    const outcomes = [
      outcome("accepted", "accepted"), outcome("pending", "pending-images"),
      outcome("failed", "failed"), outcome("rejected", "rejected"),
      outcome("held", "held"), outcome("not-attempted", "not-attempted"),
      outcome("unsigned-failed", "failed", null), outcome("unsigned-pending", "pending-images", null),
      outcome("unsigned-unattempted", "not-attempted", null), outcome("failed", "failed"),
    ];
    outcomes.forEach(Object.freeze);
    Object.freeze(outcomes);
    const progress = Object.freeze(snapshot({ phase: "failed", total: 9, processed: 5, accepted: 1, pendingImages: 2, failed: 2, rejected: 1, held: 1, notAttempted: 2, outcomes }));
    const wrapper = render(progress, { running: false });
    expect(wrapper.emitted("retry")).toBeUndefined();
    const button = wrapper.get("button.publish-primary");
    expect(button.text()).toBe("Retry eligible deliveries (3)");
    expect(wrapper.get(`[id="${button.attributes("aria-describedby")}"]`).text()).toBe(publishCopy("en", "retryNote"));
    await button.trigger("click");
    expect(wrapper.emitted("retry")).toEqual([[["pending", "failed", "not-attempted"]]]);
    expect(progress.outcomes).toBe(outcomes);
    expect(wrapper.emitted("close")).toBeUndefined();
  });

  it("does not show retry for rejected, held, accepted or unsigned deliveries", () => {
    const wrapper = render(snapshot({ phase: "failed", outcomes: [
      outcome("a", "accepted"), outcome("b", "held"), outcome("c", "rejected"),
      outcome("d", "failed", null), outcome("e", "pending-images", null), outcome("f", "not-attempted", null),
    ] }), { running: false });
    expect(wrapper.findAll("button").map((button) => button.text())).toEqual(["Close"]);
  });

  it.each(["", "<img src=x onerror=alert(1)> Relay unavailable"])("renders a failed empty summary safely: %s", (message) => {
    const wrapper = render(snapshot({ phase: "failed", message }), { running: false });
    expect(wrapper.get("h2").text()).toBe("0 published, 3 need attention");
    expect(wrapper.find("details").exists()).toBe(false);
    expect(wrapper.find(".publish-message").exists()).toBe(!!message);
    if (message) expect(wrapper.get(".publish-message").text()).toBe(message);
    expect(wrapper.find("img").exists()).toBe(false);
  });

  it("escapes listing titles and errors without loading remote content", () => {
    const markup = '<img src="https://tracker.example/pixel" onerror="alert(1)">';
    const wrapper = render(snapshot({ phase: "failed", outcomes: [{ ...outcome("a", "failed"), title: markup, error: markup }] }), { running: false });
    expect(wrapper.get(".publish-outcome-heading strong").text()).toBe(markup);
    expect(wrapper.get(".publish-outcome-error").text()).toBe(markup);
    expect(wrapper.find("[src], [href], audio, video").exists()).toBe(false);
  });

  it("locks all result actions while busy or while the publisher still owns the batch", async () => {
    const wrapper = render(completed(), { busy: true, running: false, offerVerification: true });
    for (const button of wrapper.findAll("button")) {
      expect(button.attributes("disabled")).toBeDefined();
      await button.trigger("click");
    }
    expect(wrapper.emitted("close")).toBeUndefined();
    expect(wrapper.emitted("verify")).toBeUndefined();
    await wrapper.setProps({ busy: false, running: true });
    expect(wrapper.get("h2").text()).toBe("Your portfolio is published");
    for (const button of wrapper.findAll("button")) expect(button.attributes("disabled")).toBeDefined();
    await wrapper.setProps({ running: false });
    for (const button of wrapper.findAll("button")) expect(button.attributes("disabled")).toBeUndefined();
    await wrapper.setProps({ progress: snapshot({ phase: "failed", outcomes: [outcome("a", "failed")] }), busy: true });
    await wrapper.get("button.publish-primary").trigger("click");
    expect(wrapper.emitted("retry")).toBeUndefined();
  });

  it("offers an accessible live status and keeps result focus inside the existing dialog", async () => {
    const wrapper = render();
    expect(wrapper.attributes("aria-labelledby")).toBe("dialog-title");
    expect(wrapper.get('[role="status"]').attributes()).toMatchObject({ "aria-live": "polite", "aria-atomic": "true" });
    expect(document.activeElement).toBe(wrapper.get("h2").element);
    expect(wrapper.get(".publish-architecture").attributes("aria-hidden")).toBe("true");
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    await wrapper.setProps({ progress: completed(), running: false });
    expect(document.activeElement).toBe(wrapper.get("h2").element);
    await wrapper.get("button").trigger("focus");
    const button = wrapper.get("button").element;
    button.focus();
    await wrapper.setProps({ language: "nl" });
    expect(document.activeElement).toBe(button);
  });

  it("returns focus to the heading when an explicit retry removes the focused result action", async () => {
    const wrapper = render(snapshot({ phase: "failed", outcomes: [outcome("a", "failed")] }), { running: false });
    (wrapper.get("button.publish-primary").element as HTMLButtonElement).focus();
    await wrapper.setProps({ progress: snapshot(), running: true });
    expect(wrapper.find("button").exists()).toBe(false);
    expect(document.activeElement).toBe(wrapper.get("h2").element);
  });
});

describe("publishing copy", () => {
  it.each<[Language, PublishCopyKey, string, string]>([
    ["en", "publishAll", "Publish 1 listing", "Publish all {count} listings"],
    ["en", "publishReady", "Publish 1 ready listing", "Publish {count} ready listings"],
    ["en", "attentionCount", "1 needs attention", "{count} need attention"],
    ["en", "successCount", "1 listing accepted by your relay.", "{count} listings accepted by your relay."],
    ["en", "demoCount", "1 listing simulated.", "{count} listings simulated."],
    ["en", "readyCount", "1 ready to publish", "{count} ready to publish"],
    ["en", "retry", "Retry eligible delivery (1)", "Retry eligible deliveries ({count})"],
    ["nl", "publishAll", "1 zoekertje publiceren", "Alle {count} zoekertjes publiceren"],
    ["nl", "publishReady", "1 publiceerklaar zoekertje publiceren", "{count} publiceerklare zoekertjes publiceren"],
    ["nl", "attentionCount", "1 vraagt aandacht", "{count} vragen aandacht"],
    ["nl", "successCount", "1 zoekertje aanvaard door je relay.", "{count} zoekertjes aanvaard door je relay."],
    ["nl", "demoCount", "1 zoekertje gesimuleerd.", "{count} zoekertjes gesimuleerd."],
    ["nl", "readyCount", "1 klaar om te publiceren", "{count} klaar om te publiceren"],
    ["nl", "retry", "Geschikte levering opnieuw proberen (1)", "Geschikte leveringen opnieuw proberen ({count})"],
    ["fr", "publishAll", "Publier 1 annonce", "Publier les {count} annonces"],
    ["fr", "publishReady", "Publier 1 annonce pr\u00eate", "Publier {count} annonces pr\u00eates"],
    ["fr", "attentionCount", "1 \u00e0 v\u00e9rifier", "{count} \u00e0 v\u00e9rifier"],
    ["fr", "successCount", "1 annonce accept\u00e9e par votre relais.", "{count} annonces accept\u00e9es par votre relais."],
    ["fr", "demoCount", "1 annonce simul\u00e9e.", "{count} annonces simul\u00e9es."],
    ["fr", "readyCount", "1 pr\u00eate \u00e0 publier", "{count} pr\u00eates \u00e0 publier"],
    ["fr", "retry", "R\u00e9essayer l'envoi admissible (1)", "R\u00e9essayer les envois admissibles ({count})"],
    ["de", "publishAll", "1 Angebot ver\u00f6ffentlichen", "Alle {count} Angebote ver\u00f6ffentlichen"],
    ["de", "publishReady", "1 bereites Angebot ver\u00f6ffentlichen", "{count} bereite Angebote ver\u00f6ffentlichen"],
    ["de", "attentionCount", "1 ben\u00f6tigt Aufmerksamkeit", "{count} ben\u00f6tigen Aufmerksamkeit"],
    ["de", "successCount", "1 Angebot von deinem Relay angenommen.", "{count} Angebote von deinem Relay angenommen."],
    ["de", "demoCount", "1 Angebot simuliert.", "{count} Angebote simuliert."],
    ["de", "readyCount", "1 bereit zur Ver\u00f6ffentlichung", "{count} bereit zur Ver\u00f6ffentlichung"],
    ["de", "retry", "Geeignete Zustellung erneut versuchen (1)", "Geeignete Zustellungen erneut versuchen ({count})"],
  ])("uses singular and preserves zero/multiple copy for %s %s", (language, key, one, many) => {
    expect(publishCopy(language, key, { count: 1 })).toBe(one);
    for (const count of [0, 2]) {
      expect(publishCopy(language, key, { count })).toBe(many.replace("{count}", String(count)));
    }
  });

  it.each([
    ["en", "attempt processed", "attempts processed"],
    ["nl", "poging verwerkt", "pogingen verwerkt"],
    ["fr", "tentative trait\u00e9e", "tentatives trait\u00e9es"],
    ["de", "Versuch verarbeitet", "Versuche verarbeitet"],
  ] as const)("bases attempt grammar on the total in %s", (language, one, many) => {
    for (const total of [0, 1, 2]) {
      expect(publishCopy(language, "attempts", { processed: 0, total })).toBe(`0 / ${total} ${total === 1 ? one : many}`);
    }
  });

  it.each([
    ["en", "published", "published", "needs attention", "need attention"],
    ["nl", "gepubliceerd", "gepubliceerd", "vraagt aandacht", "vragen aandacht"],
    ["fr", "publi\u00e9e", "publi\u00e9es", "\u00e0 v\u00e9rifier", "\u00e0 v\u00e9rifier"],
    ["de", "ver\u00f6ffentlicht", "ver\u00f6ffentlicht", "ben\u00f6tigt Aufmerksamkeit", "ben\u00f6tigen Aufmerksamkeit"],
  ] as const)("inflects partial results using independent counts in %s", (language, publishedOne, publishedMany, attentionOne, attentionMany) => {
    for (const published of [0, 1, 2]) {
      for (const attention of [0, 1, 2]) {
        expect(publishCopy(language, "partialTitle", { published, attention })).toBe(
          `${published} ${published === 1 ? publishedOne : publishedMany}, ${attention} ${attention === 1 ? attentionOne : attentionMany}`,
        );
      }
    }
  });

  const reviewKeys: PublishCopyKey[] = [
    "readyTitle", "readyBody", "readyCount", "attentionCount", "scopeNote", "publishAll",
    "publishReady", "reviewInstead", "relayNote", "emptyReady", "scanIncomplete", "preparing", "publicationBlocker",
    "demoTitle", "mixedSuccessTitle", "demoCount", "demoNote", "demoReadyBody", "demoBatchBody", "demoRunningBody", "demoPublishing",
  ];

  it.each(["en", "nl", "fr", "de"] as const)("localizes running, success, partial results and review copy in %s", async (language) => {
    const wrapper = render(snapshot({ phase: "preparing" }), { language });
    expect(wrapper.attributes("lang")).toBe(language);
    expect(wrapper.get("h2").text()).toBe(publishCopy(language, "runningTitle"));
    expect(wrapper.get(".publish-stage").text()).toBe(publishCopy(language, "preparing"));
    expect(wrapper.get(".publish-attempt-count").text()).toBe(publishCopy(language, "attempts", { processed: 0, total: 3 }));
    await wrapper.setProps({ progress: completed(), running: false, offerVerification: true });
    expect(wrapper.get("h2").text()).toBe(publishCopy(language, "successTitle"));
    expect(wrapper.get(".publish-success-count").text()).toBe(publishCopy(language, "successCount", { count: 2 }));
    expect(wrapper.get(".publish-description").text()).toBe(publishCopy(language, "relayNote"));
    expect(wrapper.findAll("button").map((button) => button.text())).toEqual([
      publishCopy(language, "viewListings"), publishCopy(language, "verify"),
    ]);
    await wrapper.setProps({ progress: completed({ accepted: 1, pendingImages: 1, outcomes: [outcome("a", "accepted"), outcome("b", "pending-images")] }) });
    expect(wrapper.get("h2").text()).toBe(publishCopy(language, "partialTitle", { published: 1, attention: 1 }));
    expect(wrapper.findAll(".publish-outcome-status").map((item) => item.text())).toEqual([
      publishCopy(language, "accepted"), publishCopy(language, "pendingImages"),
    ]);
    expect(wrapper.get("button.publish-primary").text()).toBe(publishCopy(language, "retry", { count: 1 }));
    expect(wrapper.text()).not.toContain(publishCopy(language, "verify"));
    for (const key of reviewKeys) {
      const text = publishCopy(language, key, { count: 3 });
      expect(text.length).toBeGreaterThan(0);
      expect(text).not.toMatch(/[{}\u0000]/);
      if (language !== "en") expect(text).not.toBe(publishCopy("en", key, { count: 3 }));
    }
  });

  it("formats literal values without interpreting replacement tokens", () => {
    expect(publishCopy("en", "readyCount", { count: 0 })).toBe("0 ready to publish");
    expect(publishCopy("en", "readyCount", { count: "$&" })).toBe("$& ready to publish");
    expect(publishCopy("en", "readyCount")).toBe("{count} ready to publish");
  });
});
