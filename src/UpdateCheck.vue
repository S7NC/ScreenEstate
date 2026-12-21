<script setup lang="ts">
import { ref } from "vue";
import { version } from "../package.json";
import * as api from "./api";
import { translate, type Message } from "./i18n";
import type { Language, UpdateCheck } from "./types";

const props = defineProps<{ language: Language }>();
const desktop = api.available();
const checking = ref(false);
const opening = ref(false);
const result = ref<UpdateCheck | null>(null);
const error = ref<Message | null>(null);
const t = (key: Message, values: Record<string, string | number> = {}) =>
  translate(props.language, key, values);

async function check() {
  if (!desktop || checking.value) return;
  checking.value = true;
  result.value = null;
  error.value = null;
  try {
    result.value = await api.checkForUpdates();
  } catch {
    error.value = "updateCheckFailed";
  } finally {
    checking.value = false;
  }
}

async function openRelease() {
  if (!result.value?.release_url || opening.value) return;
  opening.value = true;
  error.value = null;
  try {
    await api.openExternal(result.value.release_url);
  } catch {
    error.value = "updateOpenFailed";
  } finally {
    opening.value = false;
  }
}
</script>

<template>
  <section class="account-settings update-check" aria-labelledby="updates-title">
    <h3 id="updates-title">{{ t("updatesTitle") }}</h3>
    <p class="form-help">{{ t("installedVersion", { version: result?.current_version ?? version }) }}</p>
    <p class="form-help">{{ t(desktop ? "updatesHelp" : "updatesDesktopOnly") }}</p>
    <p role="status" aria-live="polite">
      <template v-if="checking">{{ t("checkingUpdates") }}</template>
      <template v-else-if="result">{{ result.update_available
        ? t("updateAvailable", { version: result.latest_version! })
        : t(result.latest_version ? "noUpdates" : "noPublishedRelease") }}</template>
    </p>
    <p v-if="error" class="inline-warning" role="alert">{{ t(error) }}</p>
    <div>
      <button type="button" class="button secondary" :disabled="!desktop || checking || opening" @click="check">
        {{ t("checkUpdates") }}
      </button>
      <button v-if="result?.update_available && result.release_url" type="button" class="text-button"
        :disabled="opening" @click="openRelease">{{ t("viewRelease") }}</button>
    </div>
  </section>
</template>

<style scoped>
.update-check h3 {
  margin: 0 0 10px;
  font-size: 16px;
}
.update-check p {
  overflow-wrap: anywhere;
}
.update-check > div {
  align-items: center;
}
.update-check .button {
  white-space: normal;
}
</style>
