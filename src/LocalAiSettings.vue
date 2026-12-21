<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, useId } from "vue";
import * as api from "./local-ai-api";
import { localAiText, type LocalAiKey } from "./local-ai-copy";
import type { Language } from "./types";
import "./local-ai.css";

const props = defineProps<{ language: Language; disabled?: boolean }>();
const id = useId();
const desktop = api.available();
const t = (key: LocalAiKey) => localAiText(key, props.language);
const status = ref<api.AiStatus | null>(null);
const refreshing = ref(false);
const downloadRequest = ref(false);
const action = ref<"toggle" | "cancel" | "remove" | null>(null);
const confirming = ref(false);
const subscribed = ref(false);
const failure = ref<{ key: LocalAiKey; detail: string } | null>(null);
let active = true;
let generation = 0;
let progressVersion = 0;
let unlisten: (() => void) | undefined;

const blocked = computed(() => !desktop || !!props.disabled || !status.value ||
  refreshing.value || !!action.value || downloadRequest.value || status.value.downloading);
const downloading = computed(() => downloadRequest.value || !!status.value?.downloading);
const alert = computed(() => failure.value
  ? `${t(failure.value.key)} ${failure.value.detail}`.trim()
  : status.value?.error ? `${t("backendError")} ${status.value.error}` : "");
const readiness = computed<LocalAiKey>(() => !status.value ? "loading"
  : !status.value.runtimeAvailable ? "runtimeMissing"
  : downloading.value ? "downloading"
  : !status.value.modelReady ? "notReady"
  : status.value.enabled ? "readyOn" : "readyOff");
const formatBytes = (bytes: number) => `${new Intl.NumberFormat(props.language).format(bytes)} ${t("bytes")}`;

function report(key: LocalAiKey, reason: unknown) {
  if (active) failure.value = { key, detail: typeof reason === "string" ? reason
    : reason instanceof Error ? reason.message : "" };
}

// Progress is newer than any snapshot requested before it, even within one operation.
function accept(snapshot: api.AiStatus, request: number, version: number) {
  if (active && request === generation && version === progressVersion) status.value = snapshot;
}

async function refresh() {
  if (!desktop || refreshing.value || action.value || downloadRequest.value) return;
  refreshing.value = true;
  failure.value = null;
  const request = ++generation;
  try {
    if (!unlisten) {
      try {
        const stop = await api.onProgress((snapshot) => {
          if (!active) return;
          progressVersion++;
          status.value = snapshot;
        });
        if (!active) { stop(); return; }
        unlisten = stop;
        subscribed.value = true;
      } catch (reason) {
        report("progressFailed", reason);
      }
    }
    if (!active || request !== generation) return;
    const version = progressVersion;
    accept(await api.status(), request, version);
  } catch (reason) {
    if (request === generation) report("statusFailed", reason);
  } finally {
    if (active) refreshing.value = false;
  }
}

async function download() {
  if (blocked.value || !subscribed.value || !status.value?.runtimeAvailable || status.value.modelReady) return;
  downloadRequest.value = true;
  failure.value = null;
  confirming.value = false;
  const request = ++generation;
  try {
    if (!status.value.enabled) {
      const version = progressVersion;
      accept(await api.setEnabled(true), request, version);
    }
    // Cancel or unmount may happen while the opt-in is being persisted.
    if (!active || request !== generation) return;
    const version = progressVersion;
    accept(await api.download(), request, version);
  } catch (reason) {
    if (request === generation) report("downloadFailed", reason);
  } finally {
    if (active) downloadRequest.value = false;
  }
}

async function change(next: "toggle" | "cancel" | "remove", event?: Event) {
  if (next === "toggle" && event) {
    (event.currentTarget as HTMLInputElement).checked = !!status.value?.enabled;
  }
  if (!desktop || action.value) return;
  // Cancellation deliberately ignores the parent's disabled/busy state.
  if (next === "cancel" ? !downloading.value : blocked.value) return;
  if (next === "toggle" && (!status.value?.modelReady ||
    (!status.value.enabled && !status.value.runtimeAvailable))) return;
  if (next === "remove" && (!confirming.value || !status.value?.modelReady)) return;
  action.value = next;
  failure.value = null;
  const request = ++generation;
  const version = progressVersion;
  try {
    const snapshot = next === "toggle" ? await api.setEnabled(!status.value!.enabled)
      : next === "cancel" ? await api.cancelDownload() : await api.remove();
    accept(snapshot, request, version);
    if (active && next === "remove") confirming.value = false;
  } catch (reason) {
    if (request === generation) report(next === "toggle" ? "toggleFailed"
      : next === "cancel" ? "cancelFailed" : "removeFailed", reason);
  } finally {
    if (active) action.value = null;
  }
}

onMounted(refresh);
onUnmounted(() => {
  active = false;
  generation++;
  // Closing settings never cancels the native download.
  try { unlisten?.(); } catch { /* The component is already gone. */ }
});
</script>

<template>
  <section class="account-settings local-ai-settings" :lang="language" :aria-labelledby="`${id}-title`">
    <header class="local-ai-heading">
      <h3 :id="`${id}-title`">{{ t("title") }}</h3>
      <span>{{ t("optional") }}</span>
    </header>
    <p class="form-help">{{ t("intro") }}</p>
    <p class="form-help">{{ t("downloadHelp") }}</p>
    <p class="form-help">{{ t("privacy") }}</p>
    <p class="form-help">{{ t("resources") }}</p>
    <p v-if="!desktop" class="local-ai-notice" role="status">{{ t("preview") }}</p>
    <template v-else>
      <p class="local-ai-readiness" role="status" aria-live="polite" aria-atomic="true">{{ t(readiness) }}</p>
      <p v-if="status?.modelName" class="form-help local-ai-model">{{ status.modelName }}</p>
      <div v-if="downloading" class="local-ai-progress">
        <label :for="`${id}-progress`">{{ t("progress") }}</label>
        <progress :id="`${id}-progress`" :max="status?.totalBytes || 1"
          :value="status?.totalBytes ? Math.min(status.downloadedBytes, status.totalBytes) : undefined"
          :aria-describedby="`${id}-bytes`" />
        <p :id="`${id}-bytes`" class="local-ai-bytes">{{ formatBytes(status?.downloadedBytes ?? 0) }} / {{ status?.totalBytes ? formatBytes(status.totalBytes) : t("unknownTotal") }}</p>
        <p class="form-help">{{ t("continuing") }}</p>
      </div>
      <label v-if="status?.modelReady" class="local-ai-toggle" :for="`${id}-enabled`">
        <input :id="`${id}-enabled`" type="checkbox" :checked="status.enabled"
          :disabled="blocked || (!status.enabled && !status.runtimeAvailable)"
          :aria-describedby="`${id}-toggle-help`" @change="change('toggle', $event)" />
        <span>{{ t("toggle") }}</span>
      </label>
      <p v-if="status?.modelReady" :id="`${id}-toggle-help`" class="form-help">{{ t("toggleHelp") }}</p>
    </template>
    <p v-if="alert" class="inline-warning local-ai-notice" role="alert">{{ alert }}</p>
    <div class="local-ai-actions">
      <button v-if="!status?.modelReady && !downloading" type="button" class="button primary"
        :disabled="blocked || !subscribed || !status?.runtimeAvailable" @click="download">
        {{ t(status?.error || failure?.key === 'downloadFailed' ? "retry" : "download") }}
      </button>
      <button v-if="desktop && downloading" type="button" class="button secondary"
        :disabled="!!action" @click="change('cancel')">{{ t(action === "cancel" ? "cancelling" : "cancel") }}</button>
      <button type="button" class="button secondary" :disabled="!desktop || refreshing || !!action || downloadRequest"
        @click="refresh">{{ t(refreshing ? "loading" : "refresh") }}</button>
      <button v-if="status?.modelReady && !confirming" type="button" class="text-button"
        :disabled="blocked" @click="confirming = true">{{ t("remove") }}</button>
    </div>
    <div v-if="confirming && status?.modelReady" class="local-ai-confirm" role="group" :aria-labelledby="`${id}-confirm`">
      <p :id="`${id}-confirm`">{{ t("confirmHelp") }}</p>
      <div class="local-ai-actions">
        <button type="button" class="button secondary" :disabled="blocked" @click="change('remove')">{{ t(action === "remove" ? "removing" : "confirmRemove") }}</button>
        <button type="button" class="text-button" :disabled="!!action" @click="confirming = false">{{ t("keep") }}</button>
      </div>
    </div>
  </section>
</template>
