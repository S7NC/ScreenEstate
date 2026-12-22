<script setup lang="ts">
import { computed, defineComponent, h, ref, watch, type PropType } from "vue";
import type { Language, Listing } from "./types";
import { translate } from "./i18n";
import {
  availabilityStatuses,
  availabilityValue,
  editorText,
  essentialFields,
  factValue,
  fieldIssues,
  fieldLabel,
  optionLabel,
  presentedFields,
  publicationFields,
  publicationGroups,
  publicationRegistry,
  subtypeChoices,
  type Field,
} from "./publication-fields";

const props = defineProps<{
  listing: Listing;
  language: Language;
  busy: boolean;
  issues?: string[];
  saveLabel?: string;
  canDiscard?: boolean;
}>();
const emit = defineEmits<{
  save: [listing: Listing];
  close: [];
  source: [url: string];
  discard: [];
}>();

const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value));
const draft = ref<Listing>(clone(props.listing));
const amount = ref("");
const currency = ref("");
const frequency = ref("");
const imageUrls = ref("");
const customSubtype = ref(false);
const customLanguage = ref(false);
const publicationLanguages = {
  nl: "Nederlands",
  fr: "Français",
  de: "Deutsch",
  en: "English",
};
let savedPricing: { price: Listing["price"]; facts: Listing["facts"] } | null =
  null;

watch(
  () => props.listing,
  (listing) => {
    draft.value = clone(listing);
    amount.value = listing.price?.amount ?? "";
    currency.value = listing.price?.currency ?? "";
    frequency.value = listing.price?.frequency ?? "";
    imageUrls.value = listing.images.join("\n");
    customSubtype.value = false;
    customLanguage.value =
      !!listing.language &&
      !Object.hasOwn(publicationLanguages, listing.language);
    savedPricing = null;
  },
  { immediate: true },
);

const t = (key: Parameters<typeof translate>[1]) =>
  translate(props.language, key);
const text = (key: string) => editorText(key, props.language);
const label = (key: string) => fieldLabel(key, props.language);
const option = (value: string) => optionLabel(value, props.language);
const fact = (key: string) => factValue(draft.value, key);
const issues = computed(() => props.issues ?? []);
const issueText = (key: string) =>
  fieldIssues(key, issues.value, props.language).join(" ");
const field = (key: string) => publicationFields.find((f) => f.key === key)!;
const subtypes = computed(() => subtypeChoices(fact("category")));
const subtypeReview = computed(
  () =>
    !!fact("subtype") &&
    !subtypes.value.includes(fact("subtype")) &&
    publicationRegistry.subtypeCatalogue.categories.some((c) =>
      c.subtypes.includes(fact("subtype")),
    ),
);
const subtypePicker = computed(() =>
  customSubtype.value
    ? "__custom__"
    : subtypes.value.includes(fact("subtype")) || subtypeReview.value
      ? fact("subtype")
      : fact("subtype")
        ? "__custom__"
        : "",
);
const languagePicker = computed(() =>
  customLanguage.value ? "__custom__" : draft.value.language,
);
const availability = computed(() => availabilityValue(draft.value));
const availabilityReview = computed(
  () => !availability.value && !!(fact("availability") || draft.value.status),
);
const retainedPricing = computed(
  () =>
    (fact("price_mode") === "on-request" &&
      !!(
        draft.value.price ||
        fact("price_basis") ||
        fact("rate_amount") ||
        fact("rate_area")
      )) ||
    (fact("transaction") !== "rent" && !!frequency.value),
);
const essentials = computed(() => essentialFields(draft.value));
const coreKeys = new Set([
  "category",
  "transaction",
  "subtype",
  "country",
  "jurisdiction",
  "price_mode",
  "price_basis",
  "availability",
  "has_building",
  "reference",
]);
const optionalGroups = computed(() => {
  const recommended = new Set(essentials.value.map((f) => f.key));
  const fields = presentedFields(draft.value).filter(
    (f) => !coreKeys.has(f.key) && !recommended.has(f.key),
  );
  return publicationGroups
    .map((group) => ({
      group,
      fields: fields.filter((f) => f.group === group),
    }))
    .filter((g) => g.fields.length);
});
const unknownFields = computed(() =>
  Object.keys(draft.value.facts).filter(
    (key) => !publicationFields.some((f) => f.key === key),
  ),
);
const unmappedIssues = computed(() => {
  const keys = [
    ...coreKeys,
    "title",
    "summary",
    "location",
    "publicationLanguage",
    "description",
    "images",
    ...essentials.value.map((f) => f.key),
    ...optionalGroups.value.flatMap((group) => group.fields.map((f) => f.key)),
    ...unknownFields.value,
  ];
  if (fact("price_mode") !== "on-request" || retainedPricing.value) {
    keys.push("amount", "currency");
    if (fact("transaction") === "rent" || frequency.value)
      keys.push("frequency");
  }
  const mapped = new Set(
    keys.flatMap((key) => fieldIssues(key, issues.value, props.language)),
  );
  return issues.value.filter((issue) => !mapped.has(issue));
});
const photoCount = computed(
  () => imageUrls.value.split("\n").filter((url) => url.trim()).length,
);

function setFact(key: string, value: string) {
  if (!value) delete draft.value.facts[key];
  else
    draft.value.facts[key] =
      field(key)?.repeat || Array.isArray(draft.value.facts[key])
        ? value.split("\n").filter(Boolean)
        : value;
  if (key === "reference") draft.value.reference = value || null;
}

function setTransaction(value: string) {
  if (value !== fact("transaction") && value === "sale") {
    frequency.value = "";
    if (draft.value.price) draft.value.price.frequency = null;
    if (savedPricing?.price) savedPricing.price.frequency = null;
  }
  setFact("transaction", value);
}

function setPrice(key: "amount" | "currency" | "frequency", value: string) {
  if (key === "amount") {
    amount.value = value;
    // This is derived only from an explicit total asking-price edit, never hydration.
    if (value.trim() && fact("price_mode") !== "on-request")
      draft.value.facts.price_basis = "total";
    else delete draft.value.facts.price_basis;
  } else if (key === "currency") currency.value = value;
  else frequency.value = value;
  draft.value.price =
    amount.value || currency.value || frequency.value
      ? {
          ...draft.value.price,
          amount: amount.value,
          currency: currency.value,
          frequency: frequency.value || null,
        }
      : null;
}

function setPriceMode(value: string) {
  const previous = fact("price_mode");
  if (value === "on-request") {
    savedPricing = { price: clone(draft.value.price), facts: {} };
    for (const key of ["price_basis", "rate_amount", "rate_area"]) {
      if (key in draft.value.facts)
        savedPricing.facts[key] = clone(draft.value.facts[key]!);
      delete draft.value.facts[key];
    }
    draft.value.price = null;
    amount.value = currency.value = frequency.value = "";
  } else if (previous === "on-request" && savedPricing) {
    draft.value.price = clone(savedPricing.price);
    Object.assign(draft.value.facts, savedPricing.facts);
    amount.value = draft.value.price?.amount ?? "";
    currency.value = draft.value.price?.currency ?? "";
    frequency.value = draft.value.price?.frequency ?? "";
    savedPricing = null;
  }
  setFact("price_mode", value);
}

function setSubtype(value: string) {
  customSubtype.value = value === "__custom__";
  setFact("subtype", customSubtype.value ? "" : value);
}

function setLanguage(value: string) {
  customLanguage.value = value === "__custom__";
  draft.value.language = customLanguage.value ? "" : value;
}

function setAvailability(value: string) {
  setFact("availability", value);
  draft.value.status = availabilityStatuses[value] ?? null;
}

function save() {
  if (props.busy) return;
  // Untouched values (including scalar repeatables, unknown facts and warnings) stay verbatim.
  emit("save", clone(draft.value));
}

// Reused only inside this form; the registry remains the single control catalogue.
const FieldControl = defineComponent({
  props: {
    field: { type: Object as PropType<Field>, required: true },
    value: { type: String, required: true },
    language: { type: String as PropType<Language>, required: true },
    issues: { type: Array as PropType<readonly string[]>, required: true },
  },
  emits: { edit: (_value: string) => true },
  setup(control, { emit: send }) {
    return () => {
      const { field: f, value, language } = control;
      const caption = fieldLabel(f.key, language);
      const errors = fieldIssues(f.key, control.issues, language);
      const options = f.type === "boolean" ? ["true", "false"] : f.options;
      const date =
        f.type === "date" &&
        (!value ||
          (/^(?!0000)\d{4}-\d{2}-\d{2}$/.test(value) &&
            Number.isFinite(Date.parse(value)) &&
            new Date(value).toISOString().slice(0, 10) === value));
      const attrs = {
        id: `editor-${f.key}`,
        name: f.key,
        value,
        "aria-invalid": errors.length ? "true" : undefined,
        "aria-describedby": errors.length
          ? `editor-${f.key}-issues`
          : undefined,
      };
      const edit = (event: Event) =>
        send("edit", (event.target as HTMLInputElement).value);
      const input = f.repeat
        ? h("textarea", { ...attrs, rows: 2, onInput: edit })
        : options
          ? h("select", { ...attrs, onChange: edit }, [
              h("option", { value: "" }, editorText("unanswered", language)),
              ...[
                ...new Set([
                  ...options,
                  ...(value && !options.includes(value) ? [value] : []),
                ]),
              ].map((v) =>
                h(
                  "option",
                  { value: v },
                  options.includes(v) ? optionLabel(v, language) : v,
                ),
              ),
            ])
          : h("input", {
              ...attrs,
              type: date ? "date" : "text",
              onInput: edit,
              inputmode: ["integer", "decimal"].includes(f.type)
                ? "decimal"
                : undefined,
              "data-minimum": f.minimum,
              "data-maximum": f.maximum,
            });
      return h("label", { "data-publication-field": f.key, for: attrs.id }, [
        h(
          "span",
          caption + (f.unit && !caption.includes("(") ? ` (${f.unit})` : ""),
        ),
        input,
        f.repeat ? h("small", editorText("repeatHelp", language)) : null,
        f.repeat && options
          ? h(
              "small",
              options
                .map((v) => `${optionLabel(v, language)} (${v})`)
                .join(", "),
            )
          : null,
        errors.length
          ? h(
              "small",
              { id: `editor-${f.key}-issues`, class: "field-issue" },
              errors.join(" "),
            )
          : null,
      ]);
    };
  },
});
</script>

<template>
  <form class="editor-form" novalidate @submit.prevent="save">
    <div class="modal-heading">
      <div>
        <div class="eyebrow">{{ listing.reference || listing.id }}</div>
        <h2 id="dialog-title">{{ t("editTitle") }}</h2>
      </div>
      <button
        type="button"
        class="close-button"
        :aria-label="t('close')"
        @click="emit('close')"
      >
        &times;
      </button>
    </div>
    <p class="muted">{{ text("draftHelp") }}</p>
    <div
      v-if="unmappedIssues.length"
      class="inline-warning editor-unmapped-issues"
      role="status"
    >
      <p v-for="(issue, index) in unmappedIssues" :key="index">{{ issue }}</p>
    </div>

    <fieldset class="publication-context">
      <legend>{{ text("context") }}</legend>
      <div class="form-grid">
        <FieldControl
          :field="field('transaction')"
          :value="fact('transaction')"
          :language="language"
          :issues="issues"
          @edit="setTransaction"
        />
        <FieldControl
          :field="field('category')"
          :value="fact('category')"
          :language="language"
          :issues="issues"
          @edit="setFact('category', $event)"
        />
        <label data-publication-field="subtype">
          {{ label("subtype") }}
          <select
            name="subtype"
            :value="subtypePicker"
            :disabled="!subtypes.length"
            :aria-invalid="issueText('subtype') ? 'true' : undefined"
            @change="setSubtype(($event.target as HTMLSelectElement).value)"
          >
            <option value="">{{ text("unanswered") }}</option>
            <option v-if="subtypeReview" :value="fact('subtype')">
              {{ option(fact("subtype")) }}
            </option>
            <option v-for="value in subtypes" :key="value" :value="value">
              {{ option(value) }}
            </option>
            <option value="__custom__">{{ text("customSubtype") }}</option>
          </select>
          <small v-if="!subtypes.length" class="field-hint">{{
            text("subtypeHelp")
          }}</small>
          <small v-if="subtypeReview" class="field-hint">{{
            text("subtypeReview")
          }}</small>
          <small v-if="issueText('subtype')" class="field-issue">{{
            issueText("subtype")
          }}</small>
        </label>
        <label v-if="subtypePicker === '__custom__'"
          >{{ text("customSubtype") }}
          <input
            name="customSubtype"
            :value="fact('subtype')"
            @input="
              setFact('subtype', ($event.target as HTMLInputElement).value)
            "
          />
        </label>
      </div>
    </fieldset>

    <label data-publication-field="title"
      >{{ t("title") }}
      <input
        v-model="draft.title"
        name="title"
        maxlength="160"
        :aria-invalid="issueText('title') ? 'true' : undefined"
      />
      <small v-if="issueText('title')" class="field-issue">{{
        issueText("title")
      }}</small>
    </label>
    <label data-publication-field="summary"
      >{{ text("summary") }}
      <textarea
        name="summary"
        :value="draft.summary ?? ''"
        rows="2"
        @input="draft.summary = ($event.target as HTMLTextAreaElement).value"
      />
      <small v-if="issueText('summary')" class="field-issue">{{
        issueText("summary")
      }}</small>
    </label>

    <fieldset class="publication-location">
      <legend>{{ t("location") }}</legend>
      <p class="muted">{{ text("locationHelp") }}</p>
      <div class="form-grid">
        <FieldControl
          :field="{ ...field('country'), options: ['BE', 'NL'] }"
          :value="fact('country')"
          :language="language"
          :issues="issues"
          @edit="setFact('country', $event)"
        />
        <FieldControl
          :field="field('jurisdiction')"
          :value="fact('jurisdiction')"
          :language="language"
          :issues="issues"
          @edit="setFact('jurisdiction', $event)"
        />
      </div>
      <label data-publication-field="location"
        >{{ t("location") }}
        <input v-model="draft.location" name="location" />
        <small v-if="issueText('location')" class="field-issue">{{
          issueText("location")
        }}</small>
      </label>
    </fieldset>

    <fieldset class="publication-pricing">
      <legend>{{ t("price") }}</legend>
      <FieldControl
        :field="field('price_mode')"
        :value="fact('price_mode')"
        :language="language"
        :issues="issues"
        @edit="setPriceMode"
      />
      <p class="muted">{{ text("priceHelp") }}</p>
      <div
        v-if="fact('price_mode') !== 'on-request' || retainedPricing"
        class="form-grid price-fields"
      >
        <label data-publication-field="amount"
          >{{ t("amount") }}
          <input
            name="amount"
            type="text"
            inputmode="decimal"
            :value="amount"
            :aria-invalid="issueText('amount') ? 'true' : undefined"
            @input="
              setPrice('amount', ($event.target as HTMLInputElement).value)
            "
          />
          <small v-if="issueText('amount')" class="field-issue">{{
            issueText("amount")
          }}</small>
        </label>
        <label data-publication-field="currency"
          >{{ t("currency") }}
          <input
            name="currency"
            maxlength="3"
            :value="currency"
            :aria-invalid="issueText('currency') ? 'true' : undefined"
            @input="
              setPrice('currency', ($event.target as HTMLInputElement).value)
            "
          />
          <small v-if="issueText('currency')" class="field-issue">{{
            issueText("currency")
          }}</small>
        </label>
        <label
          v-if="fact('transaction') === 'rent' || frequency"
          data-publication-field="frequency"
          >{{ text("frequency") }}
          <select
            name="frequency"
            :value="frequency"
            @change="
              setPrice('frequency', ($event.target as HTMLSelectElement).value)
            "
          >
            <option value="">{{ text("unanswered") }}</option>
            <option
              v-if="
                frequency &&
                !['hour', 'day', 'week', 'month', 'year'].includes(frequency)
              "
              :value="frequency"
            >
              {{ frequency }}
            </option>
            <option
              v-for="unit in ['hour', 'day', 'week', 'month', 'year']"
              :key="unit"
              :value="unit"
            >
              {{ option(unit) }}
            </option>
          </select>
          <small v-if="issueText('frequency')" class="field-issue">{{
            issueText("frequency")
          }}</small>
        </label>
      </div>
      <p v-if="retainedPricing" class="inline-warning">
        {{ text("retainedPrice") }}
      </p>
      <button
        v-if="fact('price_mode') === 'on-request' && retainedPricing"
        type="button"
        class="text-button"
        @click="setPriceMode('on-request')"
      >
        {{ t("onRequest") }}
      </button>
      <small v-if="issueText('price_basis')" class="field-issue">{{
        issueText("price_basis")
      }}</small>
    </fieldset>

    <div class="form-grid publication-details">
      <label data-publication-field="availability"
        >{{ text("availability") }}
        <select
          name="availability"
          :value="availability"
          @change="setAvailability(($event.target as HTMLSelectElement).value)"
        >
          <option value="">{{ text("unanswered") }}</option>
          <option
            v-for="(_, value) in availabilityStatuses"
            :key="value"
            :value="value"
          >
            {{ option(value) }}
          </option>
        </select>
        <small v-if="availabilityReview" class="field-hint"
          >{{ text("availabilityReview") }} ({{
            fact("availability") || text("unanswered")
          }}
          / {{ draft.status || text("unanswered") }})</small
        >
        <small v-if="issueText('availability')" class="field-issue">{{
          issueText("availability")
        }}</small>
      </label>
      <label data-publication-field="publicationLanguage"
        >{{ text("publicationLanguage") }}
        <select
          name="publicationLanguage"
          :value="languagePicker"
          @change="setLanguage(($event.target as HTMLSelectElement).value)"
        >
          <option value="">{{ text("unanswered") }}</option>
          <option
            v-for="(caption, value) in publicationLanguages"
            :key="value"
            :value="value"
          >
            {{ caption }}
          </option>
          <option value="__custom__">{{ text("customLanguage") }}</option>
        </select>
        <small class="field-hint">{{ text("languageHelp") }}</small>
        <small v-if="issueText('publicationLanguage')" class="field-issue">{{
          issueText("publicationLanguage")
        }}</small>
      </label>
      <label v-if="customLanguage"
        >{{ text("customLanguage") }}
        <input
          v-model="draft.language"
          name="customLanguage"
          autocomplete="off"
          spellcheck="false"
        />
      </label>
      <FieldControl
        :field="field('has_building')"
        :value="fact('has_building')"
        :language="language"
        :issues="issues"
        @edit="setFact('has_building', $event)"
      />
      <FieldControl
        :field="field('reference')"
        :value="fact('reference') || draft.reference || ''"
        :language="language"
        :issues="issues"
        @edit="setFact('reference', $event)"
      />
    </div>

    <section v-if="essentials.length" class="publication-recommended-fields">
      <h3>{{ text("essentials") }}</h3>
      <p class="muted">{{ text("essentialsHelp") }}</p>
      <div class="form-grid">
        <FieldControl
          v-for="f in essentials"
          :key="f.key"
          :field="f"
          :value="fact(f.key)"
          :language="language"
          :issues="issues"
          @edit="setFact(f.key, $event)"
        />
      </div>
    </section>

    <label data-publication-field="description"
      >{{ t("description") }}
      <textarea
        v-model="draft.description"
        name="description"
        rows="6"
        :aria-invalid="issueText('description') ? 'true' : undefined"
      />
      <small v-if="issueText('description')" class="field-issue">{{
        issueText("description")
      }}</small>
    </label>
    <label data-publication-field="images"
      >{{ t("images") }} ({{ photoCount }} {{ text("photos") }})
      <textarea
        name="images"
        :value="imageUrls"
        rows="3"
        @input="
          imageUrls = ($event.target as HTMLTextAreaElement).value;
          draft.images = imageUrls
            .split('\n')
            .map((s) => s.trim())
            .filter(Boolean);
        "
      />
      <small>{{ t("imagesHelp") }}</small>
      <small v-if="issueText('images')" class="field-issue">{{
        issueText("images")
      }}</small>
    </label>

    <details
      class="extra-details publication-optional-sections"
      :open="
        optionalGroups.some((group) => group.fields.some((f) => issueText(f.key))) ||
        unknownFields.some((key) => issueText(key))
      "
    >
      <summary>{{ t("moreDetails") }}</summary>
      <p class="muted">{{ text("optionalHelp") }}</p>
      <details
        v-for="group in optionalGroups"
        :key="group.group"
        class="publication-fact-group"
        :data-publication-group="group.group"
        :open="group.fields.some((f) => issueText(f.key))"
      >
        <summary>{{ text(group.group) }} ({{ group.fields.length }})</summary>
        <div class="form-grid">
          <FieldControl
            v-for="f in group.fields"
            :key="f.key"
            :field="f"
            :value="fact(f.key)"
            :language="language"
            :issues="issues"
            @edit="setFact(f.key, $event)"
          />
        </div>
      </details>
      <details
        v-if="unknownFields.length"
        class="publication-fact-group"
        :open="unknownFields.some((key) => issueText(key))"
      >
        <summary>{{ t("otherFacts") }} ({{ unknownFields.length }})</summary>
        <div class="form-grid">
          <FieldControl
            v-for="key in unknownFields"
            :key="key"
            :field="{
              key,
              label: label(key),
              group: 'Other',
              type: 'text',
              repeat: Array.isArray(draft.facts[key]),
              requiredByProfile: false,
            }"
            :value="fact(key)"
            :language="language"
            :issues="issues"
            @edit="setFact(key, $event)"
          />
        </div>
      </details>
    </details>

    <div
      v-if="draft.warnings.length"
      class="inline-warning editor-source-warnings"
    >
      <p v-for="(warning, index) in draft.warnings" :key="index">
        {{ warning }}
      </p>
    </div>
    <div class="modal-actions">
      <button
        v-if="listing.sourceUrl"
        type="button"
        class="text-button"
        @click="emit('source', listing.sourceUrl)"
      >
        {{ t("source") }}
      </button>
      <button
        v-if="canDiscard"
        type="button"
        class="button secondary"
        :disabled="busy"
        @click="emit('discard')"
      >
        {{ t("discard") }}
      </button>
      <button type="button" class="button secondary" @click="emit('close')">
        {{ t("cancel") }}
      </button>
      <button type="submit" class="button primary" :disabled="busy">
        {{ saveLabel || t("saveDraft") }}
      </button>
    </div>
  </form>
</template>
