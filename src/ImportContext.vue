<script setup lang="ts">
import { computed, ref, useId, watch } from "vue";
import { importContextCopy, type ImportContextKey } from "./import-context-copy";
import type { Change, Language, Listing } from "./types";
import "./import-context.css";

const props = defineProps<{ language: Language; changes: Change[]; busy?: boolean }>();
const emit = defineEmits<{
  apply: [updates: Array<{ id: string; revision: string; listing: Listing }>];
}>();
const id = useId();
const country = ref("");
const jurisdiction = ref("");
const building = ref("");
const acknowledged = ref(false);
const copy = (key: ImportContextKey, values?: Record<string, string | number>) =>
  importContextCopy(props.language, key, values);
const fields = ["country", "jurisdiction", "has_building"] as const;
type ContextField = typeof fields[number];
const regions = computed(() => country.value === "BE" ? ["BE-VLG", "BE-BRU", "BE-WAL"]
  : country.value === "NL" ? ["NL"] : []);
const contextValid = computed(() => ["BE", "NL"].includes(country.value)
  && regions.value.includes(jurisdiction.value));
const incomplete = computed(() => !!(country.value || jurisdiction.value) && !contextValid.value);
const requested = computed(() => {
  const result: Partial<Record<ContextField, string>> = {};
  if (incomplete.value) return result;
  if (contextValid.value) {
    result.country = country.value;
    result.jurisdiction = jurisdiction.value;
  }
  if (["true", "false"].includes(building.value)) result.has_building = building.value;
  return result;
});

// Static native URL restrictions only; this component never fetches or resolves a source.
function publicSource(value: string | null): boolean {
  if (!value?.startsWith("https://") || new TextEncoder().encode(value).length > 2048
    || /[\s\u0000-\u001f\u007f-\u009f\\#]/.test(value)
    || value.slice(8).split(/[/?]/, 1)[0]?.includes("@")) return false;
  try {
    const url = new URL(value);
    const host = url.hostname;
    return url.protocol === "https:" && !url.port && !url.username && !url.password
      && !url.hash && host.length <= 253 && host.includes(".")
      && host.split(".").every((label) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))
      && !/^\d+\.\d+\.\d+\.\d+$/.test(host)
      && !/(?:^|\.)(?:localhost|local|internal|invalid|test|example|onion|home|arpa)$/.test(host);
  } catch {
    return false;
  }
}

const review = computed(() => {
  const targets: Array<{ change: Change; patch: Partial<Record<ContextField, string>> }> = [];
  const skipped: Array<{ change: Change; reason: ImportContextKey }> = [];
  let candidates = 0;
  for (const change of props.changes) {
    const facts = change.draft.facts;
    let reason: ImportContextKey | undefined;
    if (!["new", "update"].includes(change.kind) || !change.id || !change.revision
      || change.listingId !== change.draft.id
      || props.changes.filter((other) => other.id === change.id
        || other.listingId === change.listingId).length !== 1) reason = "identityHold";
    else if (!publicSource(change.draft.sourceUrl)) reason = "sourceHold";
    else if (change.publicationBlocker || [...change.issues, ...change.draft.warnings].some((text) =>
      /conflict|ambig|duplicat|disagrees|malformed|unsafe|unsupported|unresolved|inventory unavailable|matching.*review|remote revision|baseline.*changed|reload.*reconcil|price currency needs review|inferred transaction|not currently offered/i.test(text))) reason = "reviewHold";

    if (!reason && fields.some((field) => !Object.hasOwn(facts, field))) candidates++;
    const patch: Partial<Record<ContextField, string>> = {};
    if (!reason && Object.keys(requested.value).length) {
      // A present-but-empty or multi-valued country/region is not permission to guess.
      if (contextValid.value && (["country", "jurisdiction"] as const).some((field) =>
        Object.hasOwn(facts, field) && facts[field] !== requested.value[field])) reason = "contextMismatch";

      let baseline: Record<string, unknown> = {};
      if (!reason && change.kind === "update") {
        for (const diff of change.fields.filter((field) => field.field === "facts" && field.before !== "")) {
          try {
            const parsed: unknown = JSON.parse(diff.before);
            if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) throw new Error();
            baseline = { ...baseline, ...parsed };
          } catch {
            reason = "publicFactHold";
          }
        }
      }
      for (const field of fields) {
        const value = requested.value[field];
        if (reason || value === undefined) continue;
        const missing = !Object.hasOwn(facts, field);
        const contextFill = field !== "has_building" && contextValid.value
          && (!Object.hasOwn(facts, "country") || !Object.hasOwn(facts, "jurisdiction"));
        const source = facts[`source_${field}`];
        if ((missing || contextFill) && Object.hasOwn(facts, `source_${field}`) && source !== value
          && !(Array.isArray(source) && source.length > 0 && source.every((entry) => entry === value))) {
          reason = "sourceConflict";
          break;
        }
        if (!missing) continue;
        if (Object.hasOwn(baseline, field)) {
          reason = "publicFactHold";
          break;
        }
        patch[field] = value;
      }
      if (!reason && !Object.keys(patch).length) reason = "nothingMissing";
    }
    if (reason) skipped.push({ change, reason });
    else if (Object.keys(patch).length) targets.push({ change, patch });
  }
  return { targets, skipped, candidates };
});

watch(country, () => { jurisdiction.value = ""; }, { flush: "sync" });
// Consent belongs to the exact choices and full pending snapshot, not a search result.
watch(() => JSON.stringify([country.value, jurisdiction.value, building.value, props.changes]),
  () => { acknowledged.value = false; }, { flush: "sync" });

function apply() {
  if (props.busy || !acknowledged.value || incomplete.value || !review.value.targets.length) return;
  const updates = review.value.targets.map(({ change, patch }) => {
    const listing = JSON.parse(JSON.stringify(change.draft)) as Listing;
    Object.assign(listing.facts, patch);
    return { id: change.id, revision: change.revision, listing };
  });
  acknowledged.value = false;
  emit("apply", updates);
}

function valueLabel(field: ContextField, value: string): string {
  return field === "has_building" ? copy(value === "true" ? "buildingPresent" : "buildingAbsent")
    : copy(value as ImportContextKey);
}
</script>

<template>
  <details class="import-context" :lang="language">
    <summary>{{ copy("title") }} <span>{{ copy("optional") }}</span></summary>
    <form :aria-labelledby="`${id}-heading`" :aria-describedby="`${id}-help`"
      :aria-busy="!!busy" @submit.prevent="apply">
      <h3 :id="`${id}-heading`">{{ copy("heading") }}</h3>
      <p :id="`${id}-help`">{{ copy("help") }}</p>
      <p class="import-context-scope">{{ copy("scope", { count: review.candidates, total: changes.length }) }}</p>
      <p :id="`${id}-warning`" class="import-context-warning">{{ copy("warning") }}</p>
      <fieldset :disabled="!!busy">
        <legend class="import-context-legend">{{ copy("choices") }}</legend>
        <div class="import-context-fields">
          <label :for="`${id}-country`">{{ copy("country") }}
            <select :id="`${id}-country`" v-model="country" name="country">
              <option value="">{{ copy("unanswered") }}</option>
              <option value="BE">{{ copy("BE") }}</option>
              <option value="NL">{{ copy("NL") }}</option>
            </select>
          </label>
          <label :for="`${id}-jurisdiction`">{{ copy("jurisdiction") }}
            <select :id="`${id}-jurisdiction`" v-model="jurisdiction" name="jurisdiction" :disabled="!country || !!busy">
              <option value="">{{ copy("unanswered") }}</option>
              <option v-for="region in regions" :key="region" :value="region">{{ copy(region as ImportContextKey) }}</option>
            </select>
          </label>
          <label :for="`${id}-building`">{{ copy("has_building") }}
            <select :id="`${id}-building`" v-model="building" name="has_building" :aria-describedby="`${id}-warning`">
              <option value="">{{ copy("unanswered") }}</option>
              <option value="true">{{ copy("buildingPresent") }}</option>
              <option value="false">{{ copy("buildingAbsent") }}</option>
            </select>
          </label>
        </div>
        <p v-if="incomplete" role="status">{{ copy("incomplete") }}</p>
        <p class="import-context-count" role="status" aria-live="polite" aria-atomic="true">{{ copy("affected", { count: review.targets.length }) }}</p>
        <ul v-if="review.targets.length" class="import-context-list" :aria-label="copy('affectedList')" tabindex="0">
          <li v-for="{ change, patch } in review.targets" :key="change.id" :data-change-id="change.id">
            <strong>{{ change.title }}</strong>
            <span v-for="(value, field) in patch" :key="field">{{ copy(field) }}: {{ valueLabel(field, value!) }}</span>
          </li>
        </ul>
        <p v-else>{{ copy("noTargets") }}</p>
        <details v-if="review.skipped.length" class="import-context-skipped">
          <summary>{{ copy("skipped", { count: review.skipped.length }) }}</summary>
          <ul class="import-context-list" :aria-label="copy('skippedList')" tabindex="0">
            <li v-for="({ change, reason }, index) in review.skipped" :key="`${change.id}-${index}`">
              <strong>{{ change.title }}</strong><span>{{ copy(reason) }}</span>
            </li>
          </ul>
        </details>
        <label class="import-context-confirm" :for="`${id}-confirm`">
          <input :id="`${id}-confirm`" v-model="acknowledged" name="acknowledged" type="checkbox"
            :disabled="!!busy || !review.targets.length || incomplete" />
          <span>{{ copy("confirm", { count: review.targets.length }) }}</span>
        </label>
        <button type="submit" class="button secondary"
          :disabled="!!busy || !acknowledged || !review.targets.length || incomplete">{{ copy("apply", { count: review.targets.length }) }}</button>
      </fieldset>
      <p class="import-context-private">{{ copy("privateOnly") }}</p>
    </form>
  </details>
</template>
