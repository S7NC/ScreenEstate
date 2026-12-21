<script setup lang="ts">
import { computed, nextTick, onMounted, ref, useId, watch } from "vue";
import ProfileFields from "./ProfileFields.vue";
import { profileSetupCopy } from "./profile-setup-copy";
import type { Language, PictureAttachment, Profile } from "./types";
import "./profile-setup.css";

const profile = defineModel<Profile>({ required: true });
const attachment = defineModel<PictureAttachment | null>("attachment", { default: null });
const props = defineProps<{
  language: Language;
  disabled?: boolean;
  uploadDestination?: string;
}>();
const emit = defineEmits<{
  selecting: [busy: boolean];
  back: [];
  complete: [];
}>();

const screens = [
  { field: "name", heading: "nameHeading", help: "nameHelp" },
  { field: "businessName", heading: "businessHeading", help: "businessHelp" },
  { field: "website", heading: "websiteHeading", help: "websiteHelp" },
  { field: "picture", heading: "pictureHeading", help: "pictureHelp" },
] as const;
const step = ref(0);
const screen = computed(() => screens[step.value]!);
const pending = ref(false);
const disabled = computed(() => !!props.disabled || pending.value);
const errorKey = ref<"nameRequired" | "businessRequired" | "websiteInvalid" | "pictureInvalid" | null>(null);
const form = ref<HTMLFormElement>();
const id = useId();
const copy = (key: Parameters<typeof profileSetupCopy>[1]) => profileSetupCopy(props.language, key);

function focusField() {
  form.value?.querySelector<HTMLElement>(
    ".profile-fields input:not(:disabled), .profile-fields .picture-actions button:not(:disabled)",
  )?.focus();
}

onMounted(focusField);
watch(step, focusField, { flush: "post" });

function selecting(busy: boolean) {
  pending.value = busy;
  emit("selecting", busy);
}

function back() {
  if (disabled.value) return;
  errorKey.value = null;
  if (step.value === 0) emit("back");
  else step.value--;
}

function httpsLink(value: string, normalize = false): string | null {
  let link = value.trim();
  if (normalize) {
    if (link.startsWith("//")) link = `https:${link}`;
    else if (/^[a-z0-9-]+(?:\.[a-z0-9-]+)+(?::\d+)?(?:[/?#]|$)/i.test(link)) {
      link = `https://${link}`;
    }
  }
  link = link.replace(/^https:\/\//i, "https://");
  // Match net::https_url's static restrictions; DNS/address checks stay native.
  if (!link.startsWith("https://") || new TextEncoder().encode(link).length > 2048
    || /[\s\u0000-\u001f\u007f-\u009f\\#]/.test(link)) return null;
  const authority = link.slice(8).split(/[/?]/, 1)[0];
  if (!authority || authority.includes("@")) return null;
  try {
    const url = new URL(link);
    if (url.protocol !== "https:" || (url.port && url.port !== "443")
      || url.username || url.password || url.hash) return null;
    const host = url.hostname;
    if (host.length > 253 || !host.includes(".")
      || host.split(".").some((label) => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))
      || /^\d+\.\d+\.\d+\.\d+$/.test(host)
      || /(?:^|\.)(?:localhost|local|internal|invalid|test|example|onion|home|arpa)$/.test(host)) return null;
    return link;
  } catch {
    return null;
  }
}

async function advance(skipImage = false) {
  if (disabled.value) return;
  errorKey.value = null;
  let invalidStep = -1;
  let website: string | null = null;
  let picture: string | null = null;
  // Recheck earlier screens too: the parent may have replaced the draft.
  if (!profile.value.name.trim()) {
    invalidStep = 0;
    errorKey.value = "nameRequired";
  } else if (step.value >= 1 && !profile.value.businessName.trim()) {
    invalidStep = 1;
    errorKey.value = "businessRequired";
  } else if (step.value >= 2 && !(website = httpsLink(profile.value.website, true))) {
    invalidStep = 2;
    errorKey.value = "websiteInvalid";
  } else if (step.value === 3 && !skipImage && !attachment.value && profile.value.picture
    && !(picture = httpsLink(profile.value.picture))) {
    invalidStep = 3;
    errorKey.value = "pictureInvalid";
  }
  if (invalidStep !== -1) {
    step.value = invalidStep;
    await nextTick();
    focusField();
    return;
  }
  if (website !== null && website !== profile.value.website) {
    profile.value = { ...profile.value, website };
  }
  if (step.value < 3) {
    step.value++;
    return;
  }
  if (skipImage) {
    attachment.value = null;
    profile.value = { ...profile.value, picture: null };
  } else if (picture !== null && picture !== profile.value.picture) {
    profile.value = { ...profile.value, picture };
  }
  emit("complete");
}
</script>

<template>
  <form
    ref="form"
    class="profile-setup"
    :lang="language"
    :aria-labelledby="`${id}-heading`"
    :aria-describedby="`${id}-help`"
    :aria-busy="pending"
    novalidate
    @submit.prevent="advance()"
    @input="errorKey = null"
  >
    <header class="profile-setup-header">
      <p class="profile-setup-counter" role="status" aria-live="polite" aria-atomic="true">
        {{ profileSetupCopy(language, 'counter', { current: String(step + 1), total: String(screens.length) }) }}
      </p>
      <div class="profile-setup-progress" aria-hidden="true">
        <span v-for="(_, index) in screens" :key="index" :class="{ filled: index <= step }" />
      </div>
      <h2 :id="`${id}-heading`">{{ copy(screen.heading) }}</h2>
      <p :id="`${id}-help`" class="profile-setup-help">{{ copy(screen.help) }}</p>
    </header>

    <div :key="screen.field" class="profile-setup-screen">
      <ProfileFields
        v-model="profile"
        v-model:attachment="attachment"
        :field="screen.field"
        :language="language"
        :disabled="disabled"
        :upload-destination="uploadDestination"
        :error="errorKey ? copy(errorKey) : undefined"
        required-website
        default-picture-mode="upload"
        @update:attachment="errorKey = null"
        @selecting="selecting"
      />
    </div>

    <div class="profile-setup-actions">
      <button type="button" class="profile-setup-back" :disabled="disabled" @click="back">
        {{ copy('back') }}
      </button>
      <button type="submit" class="profile-setup-next" :disabled="disabled">
        {{ copy(step === 3 ? 'review' : 'continue') }}
        <span aria-hidden="true">&rarr;</span>
      </button>
      <button v-if="step === 3" type="button" class="profile-setup-skip" :disabled="disabled" @click="advance(true)">
        {{ copy('skip') }}
      </button>
    </div>
    <p class="profile-setup-review-help">{{ copy('reviewHelp') }}</p>
  </form>
</template>
