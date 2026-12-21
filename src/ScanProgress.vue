<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import Icon from "./Icon.vue";
import { translate, type Message } from "./i18n";
import type { Language, ScanProgress } from "./types";
import { cancelDownload } from "./local-ai-api";

const props = defineProps<{
  progress: ScanProgress | null;
  history: ScanProgress[];
  language: Language;
  source: string;
  live: boolean;
}>();
const t = (key: Message) => translate(props.language, key);
const labels: Record<ScanProgress["phase"], Message> = {
  robots: "scanRobots",
  sitemap: "scanSitemaps",
  page: "scanPages",
  interpreting: "scanInterpreting",
  matching: "scanMatching",
  thumbnails: "scanThumbnails",
  complete: "scanFinished",
  failed: "scanFailed",
};
const phase = computed(() => props.progress?.phase);
const finished = computed(
  () => phase.value === "complete" || phase.value === "failed",
);
const stage = computed(() =>
  !phase.value
    ? 0
    : {
        robots: 0,
        sitemap: 0,
        page: 1,
        interpreting: 2,
        matching: 3,
        thumbnails: 4,
        complete: 5,
        failed: -1,
      }[phase.value],
);
const heading = computed(() =>
  phase.value ? t(labels[phase.value]) : t("scanStarting"),
);
const sourceHost = computed(() => {
  try {
    return new URL(props.source).hostname;
  } catch {
    return "";
  }
});
const bar = computed(() => {
  if (!props.progress || !props.live) return null;
  if (phase.value === "page" && props.progress.pagesDiscovered > 0)
    return {
      value: props.progress.pagesScanned,
      max: props.progress.pagesDiscovered,
    };
  if (phase.value === "thumbnails" && props.progress.thumbnailsTotal > 0)
    return {
      value: props.progress.thumbnailsProcessed,
      max: props.progress.thumbnailsTotal,
    };
  if (phase.value === "interpreting" && props.progress.interpretationTotal > 0)
    return { value: props.progress.interpreted, max: props.progress.interpretationTotal };
  return null;
});
const startedAt = Date.now();
const elapsed = ref(0);
let timer: ReturnType<typeof setInterval>;
onMounted(() => {
  timer = setInterval(() => {
    elapsed.value = Math.floor((Date.now() - startedAt) / 1000);
  }, 1000);
});
onUnmounted(() => clearInterval(timer));
const time = computed(
  () =>
    `${Math.floor(elapsed.value / 60)}:${String(elapsed.value % 60).padStart(2, "0")}`,
);
const skippingAi = ref(false);
const skipError = ref("");
async function skipAi() {
  if (skippingAi.value) return;
  skippingAi.value = true;
  skipError.value = "";
  try { await cancelDownload(); } catch (reason) { skipError.value = String(reason); skippingAi.value = false; }
}
const count = (value: number | undefined) =>
  props.live ? String(value ?? 0) : "—";
</script>

<template>
  <div
    class="scan-progress"
    :class="{ 'scan-finished': finished }"
    :aria-busy="!finished"
  >
    <div class="scan-progress-heading">
      <div>
        <div class="eyebrow">{{ sourceHost }}</div>
        <h2 id="dialog-title">
          {{
            t(
              phase === "failed"
                ? "scanFailed"
                : phase === "complete"
                  ? "scanFinished"
                  : "scanTitle",
            )
          }}
        </h2>
      </div>
      <span class="scan-time"
        >{{ t("scanElapsed") }}<strong>{{ time }}</strong></span
      >
    </div>
    <p class="section-description">{{ t("scanSubtitle") }}</p>
    <div class="scan-visual" aria-hidden="true">
      <div class="scan-orbit"></div>
      <svg viewBox="0 0 120 100" fill="none">
        <path
          d="m18 44 42-31 42 31M27 39v47h66V39M49 86V58h22v28M37 48h8v8h-8M78 48h8v8h-8"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      <div v-if="!finished" class="scan-beam"></div>
      <span v-else class="scan-terminal"
        ><Icon
          :name="
            phase === 'failed' || progress?.complete === false
              ? 'warning'
              : 'check'
          "
          :size="24"
      /></span>
    </div>
    <div class="scan-current-stage" role="status" aria-live="polite">
      <Icon
        :name="
          finished
            ? phase === 'failed' || progress?.complete === false
              ? 'warning'
              : 'check'
            : 'refresh'
        "
        :class="{ spinning: !finished }"
        :size="17"
      /><strong>{{ heading }}</strong>
    </div>
    <progress
      :value="bar?.value"
      :max="bar?.max ?? 1"
      :aria-label="heading"
      :aria-valuetext="bar ? `${bar.value} / ${bar.max}` : heading"
    ></progress>
    <ol class="scan-stages" :aria-label="t('scanStages')">
      <li
        v-for="(key, index) in [
          'scanSitemaps',
           'scanPages',
           'scanInterpreting',
          'scanMatching',
          'scanThumbnails',
        ] as const"
        :key="key"
        :class="{ active: stage === index, done: stage > index }"
        :aria-current="stage === index ? 'step' : undefined"
      >
        <span
          ><Icon v-if="stage > index" name="check" :size="12" /><template
            v-else
            >{{ index + 1 }}</template
          ></span
        >{{ t(key) }}
      </li>
    </ol>
    <div class="scan-counters">
      <div>
        <strong>{{ count(progress?.sitemapsRead) }}</strong
        ><span>{{ t("scanSitemapsCount") }}</span>
      </div>
      <div>
        <strong
          >{{ count(progress?.pagesScanned)
          }}<small v-if="live && progress?.pagesDiscovered">
            / {{ progress.pagesDiscovered }}</small
          ></strong
        ><span>{{ t("scanPagesCount") }}</span>
      </div>
      <div>
        <strong>{{ count(progress?.listingPages) }}</strong
        ><span>{{ t("scanListingsCount") }}</span>
      </div>
      <div>
        <strong>{{ count(progress?.errors) }}</strong
        ><span>{{ t("scanIssuesCount") }}</span>
      </div>
    </div>
    <div class="scan-extra-counts">
      <span v-if="stage >= 2"
        >{{ t("scanUniqueCount") }}:
        <strong>{{ count(progress?.uniqueListings) }}</strong></span
      ><span v-if="progress?.thumbnailsTotal"
        >{{ t("scanPreviewCount") }}:
        <strong
          >{{ progress.thumbnailsProcessed }} /
          {{ progress.thumbnailsTotal }}</strong
        ></span
      >
      <span v-if="progress?.interpretationTotal">{{ t('scanInterpretedCount') }}: <strong>{{ progress.interpreted }} / {{ progress.interpretationTotal }}</strong></span>
    </div>
    <button v-if="phase === 'interpreting' && progress?.interpretationTotal" class="text-button" :disabled="skippingAi" @click="skipAi">{{ t(skippingAi ? 'scanSkippingAi' : 'scanSkipAi') }}</button>
    <p v-if="skipError" class="inline-warning" role="alert">{{ skipError }}</p>
    <p class="form-help">{{ t("scanDiscoveryNote") }}</p>
    <div v-if="progress?.currentUrl" class="scan-current-page">
      <span>{{ t("scanCurrentPage") }}</span
      ><code>{{ progress.currentUrl }}</code>
    </div>
    <div v-if="!live" class="inline-warning">{{ t("scanNoLiveUpdates") }}</div>
    <div v-if="progress?.lastError" class="inline-warning">
      {{ progress.lastError }}
    </div>
    <details v-if="history.length" class="scan-activity" open>
      <summary>{{ t("scanRecentActivity") }}</summary>
      <ol>
        <li v-for="(item, index) in history.slice(-6).reverse()" :key="index">
          <span>{{ item.message }}</span
          ><code v-if="item.currentUrl">{{ item.currentUrl }}</code>
        </li>
      </ol>
    </details>
    <div class="scan-footer">
      <Icon name="lock" :size="14" />{{ t("scanKeepOpen") }}
    </div>
  </div>
</template>
