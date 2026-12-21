import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import WorkflowSteps from "./WorkflowSteps.vue";
import { translate } from "./i18n";
import { journeyText } from "./journey-text";
import type { Language } from "./types";

const languages: Language[] = ["en", "nl", "fr", "de"];

describe.each([false, true])("setup=%s", (setup) => {
  it.each(languages)("renders the complete localized journey in %s", (language) => {
    const wrapper = mount(WorkflowSteps, {
      props: { language, current: 1, setup },
    });
    const expected = setup
      ? ["identity", "brokerage", "finish"] as const
      : ["connect", "review", "publish", "domainIdentity"] as const;
    expect(wrapper.findAll(".workflow-name").map((step) => step.text())).toEqual(
      expected.map((key) => key === "domainIdentity"
        ? journeyText(key, language)
        : translate(language, key)),
    );
    expect(wrapper.get("nav").attributes("lang")).toBe(language);
    expect(wrapper.get("nav").attributes("aria-label")).toBe(
      translate(language, setup ? "accountSetup" : "workflowLabel"),
    );
    const descriptions = wrapper.get("nav").attributes("aria-describedby")!.split(" ");
    expect(descriptions).toHaveLength(2);
    for (const id of descriptions) expect(wrapper.find(`[id="${id}"]`).exists()).toBe(true);
    expect(wrapper.get(".workflow-title").text()).toBe(
      translate(language, setup ? "accountSetup" : "workflowLabel"),
    );
    expect(wrapper.get(".workflow-current").text()).toBe(
      journeyText("workflowCount", language, { n: 1, total: expected.length }),
    );
    expect(wrapper.findAll(".workflow-status")).toHaveLength(setup ? 0 : 1);
    if (!setup) {
      expect(wrapper.get(".workflow-status").text()).toBe(journeyText("optional", language));
    }
    expect(wrapper.findAll("button, a, input, [tabindex]")).toHaveLength(0);
    wrapper.unmount();
  });

  it("moves aria-current exactly once and derives its count and help from the journey", async () => {
    const wrapper = mount(WorkflowSteps, {
      props: { language: "en", current: 1, setup },
    });
    const helpKeys = setup
      ? ["setupHelp1", "setupHelp2", "setupHelp3"] as const
      : ["workflowHelp1", "workflowHelp2", "workflowHelp3", "workflowHelp4"] as const;
    const order = helpKeys.map((_, index) => index + 1);
    for (const current of [...order, ...order.slice().reverse()]) {
      await wrapper.setProps({ current });
      expect(wrapper.findAll('[aria-current="step"]')).toHaveLength(1);
      expect(wrapper.findAll("li").map((step) => step.attributes("aria-current"))).toEqual(
        order.map((step) => step === current ? "step" : undefined),
      );
      expect(wrapper.findAll("li.done")).toHaveLength(current - 1);
      expect(wrapper.get(".workflow-current").text()).toBe(
        journeyText("workflowCount", "en", { n: current, total: helpKeys.length }),
      );
      expect(wrapper.get(".workflow-help").text()).toBe(journeyText(helpKeys[current - 1], "en"));
    }
    wrapper.unmount();
  });
});

it.each(languages)("explicitly marks a skipped domain without completing it in %s", async (language) => {
  const wrapper = mount(WorkflowSteps, {
    props: { language, current: 1, verificationSkipped: true },
  });

  for (const current of [1, 2, 3]) {
    await wrapper.setProps({ current });
    const domain = wrapper.findAll("li")[3];
    expect(wrapper.findAll("li.skipped")).toHaveLength(1);
    expect(domain.classes()).toContain("skipped");
    expect(domain.classes()).not.toContain("done");
    expect(domain.text()).toContain(journeyText("optional", language));
    expect(domain.text()).toContain(journeyText("skipped", language));
    expect(wrapper.findAll('[aria-current="step"]')).toHaveLength(1);
    expect(wrapper.findAll("li.done")).toHaveLength(current - 1);
  }

  await wrapper.setProps({ current: 4 });
  const domain = wrapper.findAll("li")[3];
  expect(domain.attributes("aria-current")).toBe("step");
  expect(domain.classes()).not.toContain("skipped");
  expect(domain.classes()).not.toContain("done");
  expect(domain.text()).not.toContain(journeyText("skipped", language));

  await wrapper.setProps({ current: 2 });
  await wrapper.setProps({ verificationSkipped: false });
  expect(wrapper.find("li.skipped").exists()).toBe(false);
  expect(wrapper.findAll("li")[3].classes()).not.toContain("done");
  wrapper.unmount();
});

it("updates the language and journey when reused", async () => {
  const wrapper = mount(WorkflowSteps, {
    props: { language: "en", current: 3, verificationSkipped: true },
  });
  await wrapper.setProps({ language: "fr" });
  expect(wrapper.get(".workflow-current").text()).toBe("Étape 3 sur 4");
  expect(wrapper.get(".workflow-help").text()).toBe(journeyText("workflowHelp3", "fr"));
  expect(wrapper.get(".workflow-status").text()).toContain("Ignoré");

  await wrapper.setProps({ setup: true });
  expect(wrapper.findAll("li")).toHaveLength(3);
  expect(wrapper.find("li.skipped").exists()).toBe(false);
  expect(wrapper.findAll(".workflow-status")).toHaveLength(0);
  expect(wrapper.get(".workflow-current").text()).toBe("Étape 3 sur 3");
  expect(wrapper.get(".workflow-help").text()).toBe(journeyText("setupHelp3", "fr"));
  wrapper.unmount();
});

it.each(languages)("provides welcome copy and substitutes every counter value in %s", (language) => {
  for (const key of ["welcomeTitle", "welcomeBody", "chooseLanguage"] as const) {
    expect(journeyText(key, language).length).toBeGreaterThan(0);
  }
  expect(journeyText("workflowCount", language, { n: 2, total: 7 })).toMatch(/2.*7/);
  expect(journeyText("workflowCount", language)).toContain("{total}");
  expect(journeyText("workflowCount", language, { n: 0, total: 0 })).toMatch(/0.*0/);
});
