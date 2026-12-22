<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, useId, watch } from "vue";
import * as api from "./api";
import { identityHandoffCopy } from "./identity-handoff-copy";
import type { AppState, IdentityReveal, Language } from "./types";
import "./identity-handoff.css";

const props = withDefaults(defineProps<{
  identity: AppState["identity"];
  language: Language;
  disabled?: boolean;
  active?: boolean;
}>(), { active: true });
const emit = defineEmits<{
  export: [];
  continue: [];
  back: [];
  unlock: [];
}>();

const id = useId();
const copy = (key: Parameters<typeof identityHandoffCopy>[1]) => identityHandoffCopy(props.language, key);
const revealed = shallowRef<IdentityReveal | null>(null);
const pending = ref(false);
const revealError = ref(false);
const copyStatus = ref<"copied" | "copyError" | null>(null);
const desktop = api.available();
const blocked = computed(() => !!props.disabled || !props.active);
const privateBlocked = computed(() => blocked.value || props.identity.locked
  || !props.identity.publicKey || !props.identity.npub || !desktop);
let requestId = 0;
let copyRequestId = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
let alive = true;

function hide() {
  // Invalidate even for the same key: a previous view must never repopulate this one.
  requestId++;
  revealed.value = null;
  pending.value = false;
  revealError.value = false;
  clearTimeout(timer);
  timer = undefined;
}

function reset() {
  hide();
  copyRequestId++;
  copyStatus.value = null;
}

watch([
  () => props.identity,
  () => props.identity.publicKey,
  () => props.identity.npub,
  () => props.identity.locked,
  () => props.disabled,
  () => props.active,
], reset, { flush: "sync" });

function isHidden() {
  return document.visibilityState === "hidden";
}

function visibilityChanged() {
  if (isHidden()) reset();
}

onMounted(() => {
  window.addEventListener("blur", reset);
  document.addEventListener("visibilitychange", visibilityChanged);
});
onBeforeUnmount(() => {
  alive = false;
  reset();
  window.removeEventListener("blur", reset);
  document.removeEventListener("visibilitychange", visibilityChanged);
});

async function reveal() {
  if (privateBlocked.value || pending.value || !alive || isHidden()) return;
  hide();
  const currentRequest = requestId;
  const publicKey = props.identity.publicKey;
  const npub = props.identity.npub;
  pending.value = true;
  try {
    const result: unknown = await api.revealIdentity(publicKey!);
    if (!alive || currentRequest !== requestId || privateBlocked.value
      || isHidden()) return;
    // Shape checks only. Native code owns key and mnemonic validation.
    const data = result as IdentityReveal | null;
    if (!data || typeof data !== "object"
      || data.publicKey !== publicKey || data.publicKey !== props.identity.publicKey
      || data.npub !== npub || data.npub !== props.identity.npub
      || typeof data.nsec !== "string" || !/^nsec1[023456789acdefghjklmnpqrstuvwxyz]{58}$/.test(data.nsec)
      || (data.recoveryPhrase !== null && (typeof data.recoveryPhrase !== "string"
        || data.recoveryPhrase.length > 1024
        || !/^[a-z]+(?:\s+[a-z]+){23}$/.test(data.recoveryPhrase.trim())))) {
      revealError.value = true;
      return;
    }
    revealed.value = {
      publicKey: data.publicKey,
      npub: data.npub,
      nsec: data.nsec,
      recoveryPhrase: data.recoveryPhrase,
    };
    timer = setTimeout(hide, 60_000);
  } catch {
    if (alive && currentRequest === requestId) revealError.value = true;
  } finally {
    if (alive && currentRequest === requestId) pending.value = false;
  }
}

async function copyPublic() {
  if (blocked.value || !props.identity.npub || !alive) return;
  const currentRequest = ++copyRequestId;
  const npub = props.identity.npub;
  copyStatus.value = null;
  try {
    await navigator.clipboard.writeText(npub);
    if (alive && currentRequest === copyRequestId) copyStatus.value = "copied";
  } catch {
    if (alive && currentRequest === copyRequestId) copyStatus.value = "copyError";
  }
}

function act(action: "export" | "continue" | "back" | "unlock") {
  if (blocked.value || !alive) return;
  if (action === "continue" && (!props.identity.keyExported || props.identity.locked)) return;
  if (action === "export" && privateBlocked.value) return;
  if (action === "unlock" && (!props.identity.locked || !desktop)) return;
  reset();
  if (action === "export") emit("export");
  else if (action === "continue") emit("continue");
  else if (action === "unlock") emit("unlock");
  else emit("back");
}
</script>

<template>
  <section class="identity-handoff" :lang="language" :aria-labelledby="`${id}-heading`">
    <header class="identity-handoff-header">
      <p class="identity-handoff-eyebrow">{{ copy('eyebrow') }}</p>
      <h2 :id="`${id}-heading`">{{ copy('heading') }}</h2>
      <p>{{ copy('intro') }}</p>
    </header>

    <section class="identity-handoff-public" :aria-labelledby="`${id}-public`">
      <h3 :id="`${id}-public`">{{ copy('publicKey') }}</h3>
      <p>{{ copy('publicHelp') }}</p>
      <code v-if="identity.npub" class="identity-handoff-key" data-testid="public-key">{{ identity.npub }}</code>
      <p v-else>{{ copy('missingPublic') }}</p>
      <button type="button" :disabled="blocked || !identity.npub" @click="copyPublic">{{ copy('copy') }}</button>
      <p v-if="copyStatus" role="status">{{ copy(copyStatus) }}</p>
    </section>

    <section class="identity-handoff-private" :aria-labelledby="`${id}-private`" :aria-busy="pending">
      <h3 :id="`${id}-private`">{{ copy('privateHeading') }}</h3>
      <p>{{ copy('privateHelp') }}</p>
      <p v-if="identity.locked">{{ copy('locked') }}</p>
      <p v-if="!desktop">{{ copy('desktopOnly') }}</p>
      <div :id="`${id}-details`" class="identity-handoff-details">
        <h4>{{ copy('privateKey') }}</h4>
        <code v-if="revealed" class="identity-handoff-key" data-testid="private-key">{{ revealed.nsec }}</code>
        <p v-else class="identity-handoff-mask"><span aria-hidden="true">&bull;&bull;&bull;&bull; &bull;&bull;&bull;&bull; &bull;&bull;&bull;&bull;</span><span>{{ copy('masked') }}</span></p>
        <h4 :id="`${id}-phrase`">{{ copy('phrase') }}</h4>
        <ol v-if="revealed?.recoveryPhrase" class="identity-handoff-words" lang="en" :aria-labelledby="`${id}-phrase`">
          <li v-for="(word, index) in revealed.recoveryPhrase.trim().split(/\s+/)" :key="index"><span aria-hidden="true">{{ index + 1 }}</span>{{ word }}</li>
        </ol>
        <p v-else-if="revealed" class="identity-handoff-unavailable">{{ copy('unavailablePhrase') }}</p>
        <p v-else class="identity-handoff-mask"><span aria-hidden="true">&bull;&bull;&bull;&bull; &bull;&bull;&bull;&bull; &bull;&bull;&bull;&bull;</span><span>{{ copy('masked') }}</span></p>
      </div>
      <button v-if="identity.locked" type="button" :disabled="blocked || !desktop" @click="act('unlock')">{{ copy('unlock') }}</button>
      <button v-else-if="revealed || pending" type="button" :aria-controls="`${id}-details`" :aria-expanded="!!revealed" @click="hide">{{ copy('hide') }}</button>
      <button v-else type="button" :disabled="privateBlocked" :aria-controls="`${id}-details`" aria-expanded="false" @click="reveal">{{ copy('reveal') }}</button>
      <p v-if="pending" role="status">{{ copy('revealing') }}</p>
      <p v-if="revealError" class="identity-handoff-error" role="alert">{{ copy('revealError') }}</p>
      <p class="identity-handoff-timeout">{{ copy('timeout') }}</p>
    </section>

    <section class="identity-handoff-backup" :aria-labelledby="`${id}-backup`">
      <h3 :id="`${id}-backup`">{{ copy('backup') }}</h3>
      <p>{{ copy('storage') }}</p>
      <p :id="`${id}-backup-warning`" class="identity-handoff-warning">{{ copy('backupWarning') }}</p>
      <button type="button" class="identity-handoff-save" :disabled="privateBlocked" :aria-describedby="`${id}-backup-warning`" @click="act('export')">{{ copy('backup') }}</button>
      <p :id="`${id}-backup-status`" role="status">{{ copy(identity.keyExported ? 'backupSaved' : 'backupNeeded') }}</p>
    </section>

    <footer class="identity-handoff-footer">
      <div class="identity-handoff-actions">
        <button type="button" :disabled="blocked" @click="act('back')">{{ copy('back') }}</button>
        <button type="button" class="identity-handoff-next" :disabled="blocked || identity.locked || !identity.keyExported" :aria-describedby="`${id}-backup-status`" @click="act('continue')">{{ copy('continue') }}<span aria-hidden="true">&rarr;</span></button>
      </div>
      <p>{{ copy('nextHelp') }}</p>
    </footer>
  </section>
</template>
