<script setup lang="ts">
import { computed, nextTick, ref, useId, watch } from "vue";
import { validImportUrl } from "./import-source";
import { listingImportCopy, type ListingImportKey } from "./listing-import-copy";
import type { Language } from "./types";
import "./listing-import.css";

const url = defineModel<string>("url", { required: true });
const consent = defineModel<boolean>("consent", { required: true });
const props = defineProps<{ language: Language; disabled?: boolean }>();
const emit = defineEmits<{ submit: [] }>();

const id = useId();
const valid = computed(() => validImportUrl(url.value));
const domain = computed(() => valid.value ? new URL(url.value).hostname : "");
const sourceOpen = ref(!valid.value);
const source = ref<HTMLDetailsElement>();
const input = ref<HTMLInputElement>();
const submitting = ref(false);
const copy = (key: ListingImportKey) => listingImportCopy(props.language, key);

watch(url, () => {
  consent.value = false;
  if (!valid.value) sourceOpen.value = true;
}, { flush: "sync" });

function showInvalidSource() {
  sourceOpen.value = true;
  // Open synchronously before focusing: native validation can run while closed.
  if (source.value) source.value.open = true;
  input.value?.focus();
}

async function submit() {
  if (props.disabled || submitting.value) return;
  if (!validImportUrl(url.value)) {
    showInvalidSource();
    return;
  }
  if (!consent.value) return;
  // Cover repeated events before the parent's busy prop reaches this component.
  submitting.value = true;
  try {
    emit("submit");
  } finally {
    await nextTick();
    submitting.value = false;
  }
}
</script>

<template>
  <form class="listing-import-form" :lang="language" :aria-describedby="`${id}-preview`"
    :aria-busy="!!disabled || submitting" @submit.prevent="submit">
    <p :id="`${id}-preview`" class="listing-import-preview">{{ copy("preview") }}</p>

    <details ref="source" class="import-source" :open="sourceOpen"
      @toggle="sourceOpen = !!source?.open">
      <summary>
        <span class="import-source-label">{{ copy("source") }}</span>
        <span v-if="domain" class="import-source-domain">{{ domain }}</span>
        <span class="import-source-chevron" aria-hidden="true"></span>
      </summary>
      <div class="import-source-field">
        <label :for="`${id}-source-url`">{{ copy("sourceUrl") }}</label>
        <input :id="`${id}-source-url`" ref="input" v-model="url" type="url" name="source-url" required
          :disabled="disabled" :aria-invalid="!valid || undefined"
          :aria-describedby="`${id}-source-help${valid ? '' : ` ${id}-source-error`}`"
          autocapitalize="none" :spellcheck="false" @invalid.prevent="showInvalidSource" />
        <p :id="`${id}-source-help`" class="import-source-help">{{ copy("sourceHelp") }}</p>
      </div>
    </details>
    <p v-if="!valid" :id="`${id}-source-error`" class="import-source-error" role="alert">
      {{ copy("sourceInvalid") }}
    </p>

    <label class="check listing-import-consent" :for="`${id}-consent`">
      <input :id="`${id}-consent`" v-model="consent" type="checkbox" name="consent" required
        :disabled="disabled" :aria-describedby="`${id}-preview`" />
      <span>{{ copy("consent") }}</span>
    </label>
    <button type="submit" class="button primary listing-import-start"
      :disabled="!valid || !consent || disabled || submitting">{{ copy("start") }}</button>
  </form>
</template>
