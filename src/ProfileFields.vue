<script setup lang="ts">
import type { Language, Profile } from "./types";
import { translate } from "./i18n";
const profile = defineModel<Profile>({ required: true });
defineProps<{ language: Language }>();
</script>
<template>
  <div class="form-grid">
    <label
      >{{ translate(language, "name")
      }}<input
        v-model="profile.name"
        name="name"
        autocomplete="name"
        required
        maxlength="160"
    /></label>
    <label
      >{{ translate(language, "businessName")
      }}<input
        v-model="profile.businessName"
        name="business"
        autocomplete="organization"
        required
        maxlength="160"
    /></label>
    <label
      >{{ translate(language, "website")
      }}<input
        v-model="profile.website"
        name="website"
        type="url"
        placeholder="https://your-agency.be"
    /></label>
    <label
      >{{ translate(language, "phone")
      }}<input
        v-model="profile.phone"
        name="phone"
        type="tel"
        autocomplete="tel"
        maxlength="80"
    /></label>
    <label class="wide"
      >{{ translate(language, "picture")
      }}<input
        :value="profile.picture ?? ''"
        name="picture"
        type="url"
        placeholder="https://your-agency.be/logo.png"
        @input="
          profile.picture = ($event.target as HTMLInputElement).value || null
        "
    /></label>
  </div>
</template>
