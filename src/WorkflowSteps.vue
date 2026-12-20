<script setup lang="ts">
import { computed, useId } from "vue";
import { translate, type Message } from "./i18n";
import { journeyText, type JourneyKey } from "./journey-text";
import type { Language } from "./types";
import "./workflow.css";

const props = defineProps<{
  language: Language;
  current: number;
  setup?: boolean;
  verificationSkipped?: boolean;
}>();
const id = useId();
const t = (key: Message) => translate(props.language, key);
const j = (key: JourneyKey) => journeyText(key, props.language);
const steps = computed(() =>
  props.setup
    ? [t("identity"), t("brokerage"), t("finish")]
    : [t("connect"), j("domainIdentity"), t("review"), t("publish")],
);
const help = computed(() => {
  const keys: JourneyKey[] = props.setup
    ? ["setupHelp1", "setupHelp2", "setupHelp3"]
    : ["workflowHelp1", "workflowHelp2", "workflowHelp3", "workflowHelp4"];
  return j(keys[props.current - 1] ?? keys[0]);
});
const domainSkipped = computed(
  () => !props.setup && props.verificationSkipped && props.current > 2,
);
</script>

<template>
  <nav
    class="workflow-steps"
    :class="{ 'workflow-setup': setup }"
    :lang="language"
    :aria-label="t(setup ? 'accountSetup' : 'workflowLabel')"
    :aria-describedby="`${id}-current ${id}-help`"
  >
    <p class="workflow-title">{{ t(setup ? "accountSetup" : "workflowLabel") }}</p>
    <ol class="workflow-list" role="list">
      <li
        v-for="(label, index) in steps"
        :key="index"
        :class="{
          done: current > index + 1 && !(index === 1 && domainSkipped),
          skipped: index === 1 && domainSkipped,
        }"
        :aria-current="current === index + 1 ? 'step' : undefined"
      >
        <span class="workflow-number" aria-hidden="true">{{ index + 1 }}</span>
        <span class="workflow-label">
          <span class="workflow-name">{{ label }}</span>
          <span v-if="!setup && index === 1" class="workflow-status">
            {{ j("optional") }}<template v-if="domainSkipped"> / {{ j("skipped") }}</template>
          </span>
        </span>
      </li>
    </ol>
    <p :id="`${id}-current`" class="workflow-current">
      {{ journeyText("workflowCount", language, { n: current, total: steps.length }) }}
    </p>
    <p :id="`${id}-help`" class="workflow-help">{{ help }}</p>
  </nav>
</template>
