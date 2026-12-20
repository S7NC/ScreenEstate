<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, useId, watch } from "vue";
import * as api from "./api";
import { translate } from "./i18n";
import { nip05FreshMatch, nip05Linked, nip05Status, nip05Text, type Nip05Key } from "./nip05-copy";
import type { AppState, Language, Nip05Document } from "./types";
import "./nip05.css";

const props = defineProps<{
  state: AppState;
  language: Language;
  busy: boolean;
  website?: string;
}>();
const emit = defineEmits<{
  check: [identifier: string];
  publish: [identifier: string];
  skip: [];
  export: [identifier: string];
  close: [];
  retry: [ids: string[]];
  cancel: [id: string];
}>();
const id = useId();
const t = (key: Nip05Key) => nip05Text(key, props.language);
const suggestion = computed(() => {
  let domain = "";
  for (const source of [props.state.profile?.website, props.website]) {
    const value = source?.trim();
    if (!value) continue;
    try {
      const url = new URL(/^[a-z][a-z\d+.-]*:\/\//i.test(value) ? value : `https://${value}`);
      if (["https:", "http:"].includes(url.protocol) && url.hostname) {
        domain = url.hostname;
        break;
      }
    } catch { /* Leave the address editable when a scanned URL is unusable. */ }
  }
  const name = (props.state.profile?.businessName ?? "").normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "").toLowerCase()
    .replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 64).replace(/-$/g, "");
  return domain ? `${name || "_"}@${domain}` : "";
});
const initialAddress = () => props.state.nip05.identifier || props.state.profile?.nip05 || suggestion.value;
const input = ref(initialAddress());
const edited = ref(false);
const candidate = computed(() => input.value.trim().toLowerCase());
const valid = computed(() => candidate.value.length <= 320 &&
  /^[a-z0-9._-]{1,64}@(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(candidate.value));
const document = ref<Nip05Document | null>(null);
const preparing = ref(false);
const error = ref("");
const copyStatus = ref<"copied" | "copyError" | null>(null);
let generation = 0;
const now = ref(Date.now() / 1000);
let clock: ReturnType<typeof setInterval> | undefined;
onMounted(() => { clock = setInterval(() => { now.value = Date.now() / 1000; }, 1000); });
onUnmounted(() => { generation++; clearInterval(clock); });

watch(() => props.state.identity.publicKey, () => {
  edited.value = false;
  input.value = initialAddress();
}, { flush: "sync" });
watch(suggestion, () => {
  if (!edited.value) input.value = initialAddress();
});
// Invalidate even an in-flight response when its input, identity or source changes.
watch([() => input.value, () => props.state.identity.publicKey, () => props.website,
  () => props.state.profile?.website, () => props.state.profile?.businessName], () => {
  generation++;
  document.value = null;
  preparing.value = false;
  error.value = "";
  copyStatus.value = null;
}, { flush: "sync" });

const working = computed(() => props.busy || preparing.value);
const hasKey = computed(() => !!props.state.identity.publicKey);
const fresh = computed(() => valid.value && nip05FreshMatch(props.state, candidate.value, now.value));
const linked = computed(() => valid.value && nip05Linked(props.state, candidate.value, now.value));
const exactCheck = computed(() => !!candidate.value && props.state.nip05.identifier === candidate.value);
const status = computed(() => exactCheck.value
  ? nip05Status(props.state, props.language, now.value)
  : t(props.state.nip05.setup === "skipped" ? "skipped" : "unchecked"));
const pendingProfiles = computed(() => props.state.deliveries.filter((delivery) =>
  delivery.kind === "profile" && ["failed", "pending-images"].includes(delivery.status)));
const rejectedProfile = computed(() => {
  const latest = props.state.deliveries.find((delivery) => delivery.kind === "profile");
  return latest?.status === "rejected" ? latest : null;
});
const canSign = computed(() => hasKey.value && !props.state.identity.locked && props.state.termsAccepted);
const canPublish = computed(() => !working.value && canSign.value && fresh.value &&
  !linked.value && !pendingProfiles.value.length);
const hostingUrl = computed(() => document.value?.url || (valid.value
  ? `https://${candidate.value.split("@")[1]}/.well-known/nostr.json` : ""));

async function generate() {
  if (working.value || !valid.value || !hasKey.value) return;
  const request = ++generation;
  const identifier = candidate.value;
  preparing.value = true;
  document.value = null;
  error.value = "";
  copyStatus.value = null;
  try {
    const result = await api.prepareNip05(identifier);
    if (request !== generation) return;
    if (result.identifier !== identifier) throw new Error(t("wrongDocument"));
    document.value = result;
  } catch (reason) {
    if (request !== generation) return;
    error.value = (typeof reason === "string" ? reason : reason instanceof Error ? reason.message : "") || t("generateError");
  } finally {
    if (request === generation) preparing.value = false;
  }
}

async function copyJson() {
  if (!document.value || working.value) return;
  const request = generation;
  try {
    await navigator.clipboard.writeText(document.value.json);
    if (request === generation) copyStatus.value = "copied";
  } catch {
    if (request === generation) copyStatus.value = "copyError";
  }
}

function publish() {
  now.value = Date.now() / 1000;
  if (canPublish.value) emit("publish", candidate.value);
}
</script>

<template>
  <section class="nip05-setup" :lang="language" :aria-labelledby="`${id}-title`" :aria-busy="working">
    <header class="nip05-header">
      <div>
        <span class="nip05-optional">{{ t("optional") }}</span>
        <h2 :id="`${id}-title`" class="nip05-title" tabindex="-1">{{ t("title") }}</h2>
      </div>
      <button type="button" class="nip05-button nip05-skip" :disabled="busy" @click="emit('skip')">{{ t("skip") }}</button>
    </header>
    <p>{{ t("intro") }}</p>
    <p class="nip05-notice">{{ t("limits") }}</p>

    <div class="nip05-field">
      <label :for="`${id}-address`">{{ t("address") }}</label>
      <input :id="`${id}-address`" v-model="input" type="text" autocomplete="off" autocapitalize="none"
        :spellcheck="false" :disabled="busy" :aria-describedby="`${id}-address-help`"
        :aria-invalid="input.trim() && !valid ? true : undefined" @input="edited = true" />
      <p :id="`${id}-address-help`">{{ t(input.trim() && !valid ? "invalidAddress" : "addressHelp") }}</p>
    </div>
    <div class="nip05-field">
      <label :for="`${id}-key`">{{ t("publicKey") }}</label>
      <textarea v-if="hasKey" :id="`${id}-key`" :value="state.identity.publicKey ?? ''" readonly rows="2" spellcheck="false" />
      <p v-else>{{ t("noKey") }}</p>
    </div>

    <section class="nip05-step" :aria-labelledby="`${id}-generate`">
      <h3 :id="`${id}-generate`">{{ t("generateTitle") }}</h3>
      <p>{{ t("generateHelp") }}</p>
      <div class="nip05-actions">
        <button type="button" class="nip05-button" :disabled="working || !valid || !hasKey" @click="generate">{{ t(preparing ? "preparing" : "generate") }}</button>
      </div>
      <p v-if="error" class="nip05-notice" role="alert">{{ error }}</p>
      <div v-if="document" class="nip05-field">
        <label :for="`${id}-json`">{{ t("file") }}</label>
        <textarea :id="`${id}-json`" class="nip05-json" :value="document.json" readonly rows="7" spellcheck="false" />
        <div class="nip05-actions">
          <button type="button" class="nip05-button" :disabled="working" @click="copyJson">{{ t("copy") }}</button>
          <button type="button" class="nip05-button" :disabled="working" @click="emit('export', candidate)">{{ t("export") }}</button>
        </div>
        <p v-if="copyStatus" role="status">{{ t(copyStatus) }}</p>
        <p>{{ t("exportHelp") }}</p>
      </div>
    </section>

    <section class="nip05-step" :aria-labelledby="`${id}-host`">
      <h3 :id="`${id}-host`">{{ t("hostTitle") }}</h3>
      <div v-if="hostingUrl" class="nip05-field">
        <label :for="`${id}-url`">{{ t("hostingUrl") }}</label>
        <textarea :id="`${id}-url`" :value="hostingUrl" readonly rows="2" spellcheck="false" />
      </div>
      <p>{{ t("hostingHelp") }}</p>
      <p class="nip05-notice">{{ t("caution") }}</p>
      <p>{{ t("checkHelp") }}</p>
      <div class="nip05-actions">
        <button type="button" class="nip05-button" :disabled="working || !valid || !hasKey" @click="emit('check', candidate)">{{ t("check") }}</button>
      </div>
      <div class="nip05-status" role="status" aria-live="polite" aria-atomic="true">
        <span>{{ t("statusLabel") }}</span>
        <strong>{{ status }}</strong>
        <p v-if="exactCheck && state.nip05.checkedAt !== null">
          {{ translate(language, "lastChecked") }}:
          {{ new Date(state.nip05.checkedAt * 1000).toLocaleString(language) }}
        </p>
        <p v-if="exactCheck && state.nip05.status !== 'match' && state.nip05.message">{{ state.nip05.message }}</p>
      </div>
    </section>

    <section class="nip05-step" :aria-labelledby="`${id}-publish`">
      <h3 :id="`${id}-publish`">{{ t("publishTitle") }}</h3>
      <p>{{ t("publishHelp") }}</p>
      <div v-if="pendingProfiles.length" class="nip05-notice" role="alert">
        <p>{{ t("deliveryBlocked") }}</p>
        <p v-for="delivery in pendingProfiles" :key="delivery.id">
          <strong>{{ t(delivery.status === "pending-images" ? "pendingImages" : "failed") }}</strong>
          <span v-if="delivery.error">: {{ delivery.error }}</span>
          <template v-if="delivery.status === 'pending-images'">
            <span>{{ translate(language, "stopImageHelp") }}</span>
            <button type="button" class="nip05-button" :disabled="working || !canSign"
              @click="emit('cancel', delivery.id)">{{ translate(language, "stopImageUpload") }}</button>
          </template>
        </p>
        <button type="button" class="nip05-button" :disabled="working || !canSign"
          @click="emit('retry', pendingProfiles.map(delivery => delivery.id))">{{ t("retry") }}</button>
      </div>
      <div v-if="rejectedProfile" class="nip05-notice" role="alert">
        <p>{{ t("rejected") }}</p>
        <p v-if="rejectedProfile.error">{{ rejectedProfile.error }}</p>
      </div>
      <p v-if="!hasKey">{{ t("noKey") }}</p>
      <p v-else-if="state.identity.locked">{{ t("unlock") }}</p>
      <p v-if="!state.termsAccepted">{{ t("terms") }}</p>
      <p v-if="linked" class="nip05-notice">{{ t("linkedHelp") }}</p>
      <template v-else-if="!pendingProfiles.length">
        <p v-if="!fresh">{{ t("needsMatch") }}</p>
        <button type="button" class="nip05-button nip05-primary" :disabled="!canPublish" @click="publish">{{ t("publish") }}</button>
      </template>
    </section>
    <div class="nip05-actions">
      <button type="button" class="nip05-button" :disabled="busy" @click="emit('close')">{{ t("close") }}</button>
    </div>
  </section>
</template>
