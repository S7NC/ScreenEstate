<script setup lang="ts">
import { computed, onBeforeUnmount, ref, useId, watch } from "vue";
import * as api from "./api";
import { profileCopy } from "./profile-copy";
import type { Language, PictureAttachment, Profile } from "./types";
import "./profile-fields.css";

const profile = defineModel<Profile>({ required: true });
const attachment = defineModel<PictureAttachment | null>("attachment", {
  default: null,
});
const props = defineProps<{
  language: Language;
  disabled?: boolean;
  uploadDestination?: string;
  field?: "name" | "businessName" | "website" | "picture";
  requiredWebsite?: boolean;
  defaultPictureMode?: "upload" | "url";
  error?: string;
}>();
const emit = defineEmits<{ selecting: [busy: boolean] }>();
const id = useId();
const mode = ref<"upload" | "url">(attachment.value ? "upload" : props.defaultPictureMode ?? "url");
const pending = ref(false);
const selectionError = ref(false);
const brokenPreview = ref(false);
const disabled = computed(() => !!props.disabled || pending.value);
let active = true;
const copy = (key: Parameters<typeof profileCopy>[1]) =>
  profileCopy(props.language, key);
const describedBy = (help: string) =>
  `${id}-${help}${props.error ? ` ${id}-error` : ""}`;
const initials = computed(() =>
  profile.value.businessName.trim().split(/\s+/)
    .map((word) => word.match(/[\p{L}\p{N}]/u)?.[0] ?? "")
    .filter(Boolean).slice(0, 2).join("").toLocaleUpperCase(props.language) || "?",
);

const preview = computed(() => {
  const value = attachment.value?.preview ?? "";
  // Only local raster data is allowed; never load a remote URL or active SVG.
  return /^data:image\/(?:png|jpeg|gif|webp|avif);base64,[A-Za-z0-9+/]+={0,2}$/.test(value)
    ? value
    : null;
});
const filename = computed(() =>
  attachment.value?.name
    .split(/[\\/]/).pop()
    ?.replace(/[\u0000-\u001f\u007f-\u009f\u200e-\u200f\u202a-\u202e\u2066-\u2069]/g, "")
    .trim().slice(0, 160) || copy("fileFallback"),
);
const uploadHelp = computed(() => {
  try {
    const url = new URL(props.uploadDestination ?? "");
    if (url.protocol === "https:" || url.protocol === "http:") {
      return profileCopy(props.language, "destinationHelp", { destination: url.origin });
    }
  } catch { /* No configured public server to display. */ }
  return copy("uploadHelp");
});

watch(() => attachment.value?.preview, () => { brokenPreview.value = false; });

function updateField(key: "name" | "businessName" | "website" | "phone" | "picture", event: Event) {
  if (disabled.value) return;
  const value = (event.target as HTMLInputElement).value;
  if (key === "picture") attachment.value = null;
  profile.value = { ...profile.value, [key]: key === "picture" ? value || null : value };
}

function setMode(value: "upload" | "url") {
  if (disabled.value) return;
  selectionError.value = false;
  mode.value = value;
  if (value === "url") attachment.value = null;
}

async function selectImage() {
  if (disabled.value) return;
  const source = profile.value;
  const previous = attachment.value;
  pending.value = true;
  selectionError.value = false;
  emit("selecting", true);
  try {
    const selected = await api.selectProfilePicture();
    // A closed form or a replaced source must not receive this picker result.
    if (!active || profile.value !== source || attachment.value !== previous) return;
    if (selected) attachment.value = selected;
  } catch {
    if (active && profile.value === source && attachment.value === previous) {
      selectionError.value = true;
    }
  } finally {
    if (active) {
      pending.value = false;
      emit("selecting", false);
    }
  }
}

function removeImage() {
  if (disabled.value) return;
  selectionError.value = false;
  attachment.value = null;
}

onBeforeUnmount(() => {
  active = false;
  if (pending.value) emit("selecting", false);
});
</script>

<template>
  <div class="profile-fields" :class="{ 'profile-fields-single': field }" :aria-busy="pending">
    <section v-if="!field || field === 'name' || field === 'businessName'" class="profile-section" :aria-labelledby="!field ? `${id}-business-heading` : undefined">
      <h3 v-if="!field" :id="`${id}-business-heading`" class="profile-section-heading">
        {{ copy("businessDetails") }}
      </h3>
      <div class="profile-field-grid">
        <label v-if="!field || field === 'name'" class="profile-field">
          <span class="profile-field-label">
            {{ copy("name") }} <span class="profile-field-status">{{ copy("required") }}</span>
          </span>
          <input
            :value="profile.name"
            name="name"
            autocomplete="name"
            required
            maxlength="160"
            :disabled="disabled"
            :aria-describedby="describedBy('name-help')"
            :aria-invalid="error ? true : undefined"
            @input="updateField('name', $event)"
          />
          <small :id="`${id}-name-help`">{{ copy("nameHelp") }}</small>
        </label>
        <label v-if="!field || field === 'businessName'" class="profile-field">
          <span class="profile-field-label">
            {{ copy("businessName") }} <span class="profile-field-status">{{ copy("required") }}</span>
          </span>
          <input
            :value="profile.businessName"
            name="business"
            autocomplete="organization"
            required
            maxlength="160"
            :disabled="disabled"
            :aria-describedby="describedBy('business-help')"
            :aria-invalid="error ? true : undefined"
            @input="updateField('businessName', $event)"
          />
          <small :id="`${id}-business-help`">{{ copy("businessHelp") }}</small>
        </label>
      </div>
    </section>
    <section v-if="!field || field === 'website'" class="profile-section" :aria-labelledby="!field ? `${id}-contact-heading` : undefined">
      <h3 v-if="!field" :id="`${id}-contact-heading`" class="profile-section-heading">
        {{ copy("contactDetails") }}
      </h3>
      <div class="profile-field-grid">
        <label class="profile-field">
          <span class="profile-field-label">
            {{ copy("website") }} <span class="profile-field-status">{{ copy(requiredWebsite ? "required" : "optional") }}</span>
          </span>
          <input
            :value="profile.website"
            name="website"
            type="url"
            autocomplete="url"
            :required="requiredWebsite"
            :pattern="requiredWebsite ? '[Hh][Tt][Tt][Pp][Ss]://.+' : undefined"
            placeholder="https://your-agency.be"
            :disabled="disabled"
            :aria-describedby="describedBy('website-help')"
            :aria-invalid="error ? true : undefined"
            @input="updateField('website', $event)"
          />
          <small :id="`${id}-website-help`">{{ copy("websiteHelp") }}</small>
        </label>
        <label v-if="!field" class="profile-field">
          <span class="profile-field-label">
            {{ copy("phone") }} <span class="profile-field-status">{{ copy("optional") }}</span>
          </span>
          <input
            :value="profile.phone"
            name="phone"
            type="tel"
            autocomplete="tel"
            maxlength="80"
            :disabled="disabled"
            :aria-describedby="`${id}-phone-help`"
            @input="updateField('phone', $event)"
          />
          <small :id="`${id}-phone-help`">{{ copy("phoneHelp") }}</small>
        </label>
      </div>
    </section>
    <fieldset v-if="!field || field === 'picture'" class="profile-picture-field" :disabled="disabled" :aria-describedby="`${id}-privacy-help`">
      <legend class="profile-section-heading">
        {{ copy("profileImage") }} <span class="profile-field-status">{{ copy("optional") }}</span>
      </legend>
      <div class="profile-image-editor">
        <div v-if="attachment && mode === 'upload'" class="picture-preview">
          <img
            v-if="preview && !brokenPreview"
            :src="preview"
            :alt="copy('previewAlt')"
            @error="brokenPreview = true"
          />
          <div v-else class="profile-avatar" aria-hidden="true">{{ initials }}</div>
          <div class="picture-file">
            <span>{{ filename }}</span>
            <small v-if="!preview || brokenPreview">{{ copy("previewUnavailable") }}</small>
          </div>
        </div>
        <div v-else class="profile-avatar" aria-hidden="true">{{ initials }}</div>
        <div class="profile-image-controls">
          <div class="picture-modes" role="group" :aria-label="copy('picture')">
            <button type="button" :aria-pressed="mode === 'upload'" @click="setMode('upload')">
              {{ copy("uploadMode") }}
            </button>
            <button type="button" :aria-pressed="mode === 'url'" @click="setMode('url')">
              {{ copy("linkMode") }}
            </button>
          </div>
          <div v-if="mode === 'upload'" class="picture-actions">
            <button
              type="button"
              class="button secondary"
              :aria-describedby="`${id}-local-help ${id}-upload-help ${id}-server-help ${id}-privacy-help`"
              @click="selectImage"
            >
              {{ copy(pending ? "selecting" : attachment ? "replaceImage" : "chooseImage") }}
            </button>
            <button v-if="attachment" type="button" class="text-button" @click="removeImage">
              {{ copy("removeImage") }}
            </button>
          </div>
          <label v-else class="profile-field">
            <span class="profile-field-label">
              {{ copy("linkLabel") }} <span class="profile-field-status">{{ copy("optional") }}</span>
            </span>
            <input
              :value="profile.picture ?? ''"
              name="picture"
              type="url"
              placeholder="https://your-agency.be/logo.png"
              :aria-describedby="`${describedBy('link-help')} ${id}-privacy-help`"
              :aria-invalid="error ? true : undefined"
              @input="updateField('picture', $event)"
            />
            <small :id="`${id}-link-help`">{{ copy("linkHelp") }}</small>
          </label>
        </div>
      </div>
      <div v-if="mode === 'upload'" class="picture-upload-help">
        <p :id="`${id}-local-help`" class="form-help">{{ copy("localHelp") }}</p>
        <p :id="`${id}-upload-help`" class="form-help">{{ uploadHelp }}</p>
        <p :id="`${id}-server-help`" class="form-help">{{ copy("serverHelp") }}</p>
      </div>
      <p v-if="selectionError" class="inline-warning" role="alert">{{ copy("selectionError") }}</p>
      <p :id="`${id}-privacy-help`" class="form-help profile-image-privacy">{{ copy("privacyHelp") }}</p>
    </fieldset>
    <p v-if="error" :id="`${id}-error`" class="inline-warning" role="alert">{{ error }}</p>
  </div>
</template>
