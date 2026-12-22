<script setup lang="ts">
import { computed, onMounted, ref, useId, watch } from "vue";
import type { Language, PublishProgress } from "./types";
import { publishCopy, type PublishCopyKey } from "./publish-copy";
import "./publish-activity.css";

const props = defineProps<{
  language: Language;
  progress: PublishProgress;
  running: boolean;
  busy?: boolean;
  offerVerification?: boolean;
  includesDemo?: boolean;
}>();
const emit = defineEmits<{
  close: [];
  verify: [];
  retry: [ids: string[]];
}>();

const id = useId();
const root = ref<HTMLElement>();
const heading = ref<HTMLHeadingElement>();
const copy = (key: PublishCopyKey, values?: Record<string, string | number>) =>
  publishCopy(props.language, key, values);
const terminal = computed(() =>
  !props.running || props.progress.phase === "complete" || props.progress.phase === "failed",
);
const locked = computed(() => props.running || !!props.busy);
const demoCount = computed(() => props.progress.outcomes.filter((outcome) => outcome.status === "demo").length);
const hasDemo = computed(() => !!props.includesDemo || demoCount.value > 0);
const attention = computed(() => Math.max(
  props.progress.total - props.progress.accepted - demoCount.value,
  props.progress.pendingImages + props.progress.failed + props.progress.rejected
    + props.progress.held + props.progress.notAttempted,
  props.progress.outcomes.filter((outcome) => !["accepted", "demo"].includes(outcome.status)).length,
));
const success = computed(() =>
  props.progress.phase === "complete"
  && props.progress.total > 0
  && props.progress.accepted + demoCount.value === props.progress.total
  && attention.value === 0,
);
const title = computed(() => {
  if (!terminal.value) return copy("runningTitle");
  if (success.value) {
    if (!demoCount.value) return copy("successTitle");
    return copy(props.progress.accepted ? "mixedSuccessTitle" : "demoTitle");
  }
  if (!props.progress.total && !props.progress.accepted) return copy("emptyTitle");
  return copy("partialTitle", { published: props.progress.accepted, attention: attention.value });
});
const description = computed(() => {
  if (!terminal.value) return copy(hasDemo.value ? "demoRunningBody" : "runningBody");
  if (!success.value) return copy("partialBody");
  return copy(props.progress.accepted ? "relayNote" : "demoNote");
});
const stage = computed(() => {
  if (!props.running && !["complete", "failed"].includes(props.progress.phase)) {
    return copy("interrupted");
  }
  if (hasDemo.value && props.progress.phase === "publishing") return copy("demoPublishing");
  return copy(props.progress.phase);
});
const counters = computed(() => [
  { key: "accepted", value: props.progress.accepted },
  { key: "demo", value: demoCount.value },
  { key: "pendingImages", value: props.progress.pendingImages },
  { key: "failedStatus", value: props.progress.failed },
  { key: "rejected", value: props.progress.rejected },
  { key: "held", value: props.progress.held },
  { key: "notAttempted", value: props.progress.notAttempted },
] as const);
const statusKeys = {
  accepted: "accepted",
  demo: "demo",
  "pending-images": "pendingImages",
  failed: "failedStatus",
  rejected: "rejected",
  held: "held",
  "not-attempted": "notAttempted",
} as const satisfies Record<PublishProgress["outcomes"][number]["status"], PublishCopyKey>;
const retryIds = computed(() => [...new Set(props.progress.outcomes
  .filter((outcome) => outcome.eventId !== null
    && ["failed", "pending-images", "not-attempted"].includes(outcome.status))
  .map((outcome) => outcome.id))]);

function retry() {
  if (locked.value || !terminal.value || !retryIds.value.length) return;
  emit("retry", [...retryIds.value]);
}

function close() {
  if (!locked.value && terminal.value) emit("close");
}

function verify() {
  if (!locked.value && success.value && props.progress.accepted > 0 && props.offerVerification) emit("verify");
}

onMounted(() => heading.value?.focus());
watch([terminal, success, () => retryIds.value.length, () => props.progress.batchId], () => {
  // Move focus before a retry removes the focused result action from the DOM.
  if (root.value?.contains(document.activeElement)) heading.value?.focus();
});
</script>

<template>
  <section
    ref="root"
    class="publish-activity"
    :class="{ 'is-running': !terminal, 'is-success': success, 'needs-attention': terminal && !success }"
    :lang="language"
    aria-labelledby="dialog-title"
  >
    <p class="publish-eyebrow">{{ copy('eyebrow') }}</p>

    <div class="publish-architecture" aria-hidden="true">
      <svg class="publish-blueprint" viewBox="0 0 320 188" fill="none">
        <path class="publish-guide" d="M22 153h276M55 15v153M265 15v153M22 40h276" />
        <rect class="publish-card-back" x="94" y="23" width="145" height="122" rx="8" transform="rotate(9 94 23)" />
        <rect class="publish-card-middle" x="74" y="29" width="145" height="122" rx="8" transform="rotate(-6 74 29)" />
        <g :key="`${progress.batchId}-${progress.processed}`" class="publish-card-front">
          <rect x="81" y="34" width="158" height="122" rx="8" />
          <path class="publish-house" d="m110 88 50-32 50 32M120 82v45h80V82M150 127V99h20v28M131 91h9v12h-9zM180 91h9v12h-9z" />
          <path class="publish-card-rule" d="M102 142h74m9 0h32" />
        </g>
        <g v-if="!terminal" class="publish-scan-line">
          <path d="M72 71h176" />
          <path class="publish-scan-tail" d="M81 63h158v8H81z" />
        </g>
      </svg>
      <div v-if="success" class="publish-seal">
        <svg viewBox="0 0 64 64" fill="none">
          <circle class="publish-check-ring" cx="32" cy="32" r="27" pathLength="1" />
          <path class="publish-check" d="m20 32 8 8 17-18" pathLength="1" />
        </svg>
      </div>
      <div v-else-if="terminal" class="publish-attention-mark">!</div>
      <div v-if="progress.total > 0" class="publish-attempt-marks">
        <span
          v-for="attempt in Math.min(progress.total, 8)"
          :key="attempt"
          :class="{ 'is-processed': attempt <= progress.processed }"
        />
      </div>
    </div>

    <header class="publish-heading" role="status" aria-live="polite" aria-atomic="true">
      <h2 id="dialog-title" ref="heading" tabindex="-1">{{ title }}</h2>
      <p v-if="success && progress.accepted > 0" class="publish-success-count">
        {{ copy('successCount', { count: progress.accepted }) }}
      </p>
      <p v-if="success && demoCount" class="publish-success-count publish-demo-count">
        {{ copy('demoCount', { count: demoCount }) }}
      </p>
      <p class="publish-stage">{{ stage }}</p>
      <p class="publish-attempt-count">
        {{ copy('attempts', { processed: progress.processed, total: progress.total }) }}
      </p>
    </header>

    <p class="publish-description">{{ description }}</p>
    <p v-if="hasDemo && !(success && !progress.accepted)" class="publish-note publish-demo-note">{{ copy('demoNote') }}</p>
    <progress
      v-if="!terminal && progress.total > 0"
      class="publish-progress-bar"
      :value="progress.processed"
      :max="progress.total"
      :aria-label="copy('attempts', { processed: progress.processed, total: progress.total })"
    />
    <p v-if="!terminal && progress.currentTitle" class="publish-current">
      <span>{{ copy('currentListing') }}</span>
      <strong>{{ progress.currentTitle }}</strong>
    </p>

    <dl v-if="!success" class="publish-counts">
      <template v-for="counter in counters" :key="counter.key">
        <div v-if="counter.key === 'accepted' || counter.value > 0" :class="`publish-count-${counter.key}`">
          <dt>{{ copy(counter.key) }}</dt>
          <dd>{{ counter.value }}</dd>
        </div>
      </template>
    </dl>
    <p v-if="progress.pendingImages > 0" class="publish-note">{{ copy('pendingNote') }}</p>
    <p v-if="progress.message" class="publish-message">{{ progress.message }}</p>

    <details v-if="terminal && progress.outcomes.length" class="publish-results" :open="!success">
      <summary>{{ copy('results', { count: progress.outcomes.length }) }}</summary>
      <ul>
        <li v-for="(outcome, index) in progress.outcomes" :key="`${outcome.id}-${index}`">
          <div class="publish-outcome-heading">
            <strong>{{ outcome.title || copy('untitled') }}</strong>
            <span class="publish-outcome-status" :class="`status-${outcome.status}`">
              {{ copy(statusKeys[outcome.status]) }}
            </span>
          </div>
          <p v-if="outcome.error" class="publish-outcome-error">{{ outcome.error }}</p>
        </li>
      </ul>
    </details>

    <p v-if="!terminal" class="publish-note publish-keep-open">{{ copy('keepOpen') }}</p>
    <template v-else>
      <p v-if="retryIds.length" :id="`${id}-retry-note`" class="publish-note publish-retry-note">
        {{ copy('retryNote') }}
      </p>
      <footer class="publish-actions" :aria-busy="!!busy">
        <button
          v-if="!success && retryIds.length"
          type="button"
          class="publish-primary"
          :disabled="locked"
          :aria-describedby="`${id}-retry-note`"
          @click="retry"
        >{{ copy('retry', { count: retryIds.length }) }}</button>
        <button
          type="button"
          :class="{ 'publish-primary': success || !retryIds.length }"
          :disabled="locked"
          @click="close"
        >{{ copy(success ? 'viewListings' : 'close') }}</button>
        <button
          v-if="success && progress.accepted > 0 && offerVerification"
          type="button"
          :disabled="locked"
          @click="verify"
        >{{ copy('verify') }}</button>
      </footer>
    </template>
  </section>
</template>
