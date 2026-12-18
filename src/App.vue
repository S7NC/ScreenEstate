<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import * as api from "./api";
import Icon from "./Icon.vue";
import ProfileFields from "./ProfileFields.vue";
import ListingEditor from "./ListingEditor.vue";
import ScanActivity from "./ScanProgress.vue";
import { translate, type Message } from "./i18n";
import { priceLabel, reviewFields } from "./format";
import { editorText, fieldLabel } from "./publication-fields";
import {
  defaultSettings,
  type AppState,
  type Language,
  type Listing,
  type Profile,
  type ScanProgress,
  type Settings,
} from "./types";

const desktop = api.available();
const state = ref<AppState | null>(null);
const screen = ref<"splash" | "onboarding" | "connect" | "listings">("splash");
const language = ref<Language>("en");
const step = ref(1);
const loginMode = ref(false);
const secret = ref("");
const passphrase = ref("");
const profile = ref<Profile>({
  name: "",
  businessName: "",
  website: "",
  phone: "",
  picture: null,
});
const settings = ref<Settings>(defaultSettings());
const consent = ref([false, false, false]);
const sourceUrl = ref("");
const sourceOwned = ref(false);
const busy = ref("");
const activeScanId = ref<string | null>(null);
const scanProgress = ref<ScanProgress | null>(null);
const scanHistory = ref<ScanProgress[]>([]);
const liveScanUpdates = ref(true);
const scanRunning = computed(() => activeScanId.value !== null);
let stopScanEvents: (() => void) | undefined;
let disposed = false;
const error = ref("");
const notice = ref("");
const filter = ref<"all" | "review">("all");
const query = ref("");
const selected = ref<string[]>([]);
const modal = ref<"scan" | "batch" | "settings" | "profile" | null>(null);
const editing = ref<Listing | null>(null);
const reviewQueue = ref<string[]>([]);
const approvals = ref<{ id: string; revision: string }[]>([]);
const t = (key: Message, values: Record<string, string | number> = {}) =>
  translate(language.value, key, values);
const changeMap = computed(
  () => new Map(state.value?.changes.map((c) => [c.listingId, c]) ?? []),
);
const listings = computed(() =>
  (state.value?.listings ?? []).filter(
    (l) =>
      (filter.value === "all" || changeMap.value.has(l.id)) &&
      `${l.title} ${l.location} ${l.reference ?? ""}`
        .toLocaleLowerCase()
        .includes(query.value.toLocaleLowerCase()),
  ),
);
const selectedChanges = computed(
  () => state.value?.changes.filter((c) => selected.value.includes(c.id)) ?? [],
);
const visibleChanges = computed(() =>
  listings.value.flatMap((l) => {
    const change = changeMap.value.get(l.id);
    return change ? [change] : [];
  }),
);
const hiddenSelected = computed(
  () =>
    selectedChanges.value.filter(
      (c) => !listings.value.some((l) => l.id === c.listingId),
    ).length,
);
const selectedReady = computed(
  () => selectedChanges.value.filter((c) => c.canPublish).length,
);
const batch = computed(() =>
  approvals.value
    .map((a) => state.value?.changes.find((c) => c.id === a.id))
    .filter((c) => c !== undefined),
);
const batchReady = computed(
  () =>
    approvals.value.length > 0 &&
    approvals.value.every((a) =>
      state.value?.changes.some(
        (c) => c.id === a.id && c.revision === a.revision && c.canPublish,
      ),
    ),
);
const reviewIndex = computed(() =>
  reviewQueue.value.indexOf(editing.value?.id ?? ""),
);
const nextReviewId = computed(() =>
  reviewIndex.value >= 0 ? reviewQueue.value[reviewIndex.value + 1] : undefined,
);
const retryable = computed(
  () =>
    state.value?.deliveries.filter((d) =>
      ["failed", "pending-images"].includes(d.status),
    ) ?? [],
);
const modalOpen = computed(
  () => !!modal.value || !!editing.value || scanRunning.value,
);
const blankImage = `data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="640" height="400"><rect width="640" height="400" fill="#edeee9"/><path d="m262 210 58-48 58 48v73H262Z" fill="none" stroke="#bdc3b9" stroke-width="3"/><path d="M309 283v-40h22v40" fill="none" stroke="#bdc3b9" stroke-width="3"/></svg>')}`;

function apply(next: AppState) {
  state.value = next;
  selected.value = selected.value.filter((id) =>
    next.changes.some((c) => c.id === id),
  );
}
async function action(
  label: string,
  operation: () => Promise<AppState>,
  message?: string,
): Promise<boolean> {
  if (busy.value) return false;
  busy.value = label;
  error.value = "";
  notice.value = "";
  try {
    apply(await operation());
    if (message) notice.value = message;
    return true;
  } catch (cause) {
    error.value = String(cause);
    try {
      apply(await api.state());
    } catch {
      /* Preserve visible data if native state is unavailable. */
    }
    return false;
  } finally {
    busy.value = "";
  }
}
async function start() {
  if (
    await action(t("working"), () =>
      api.saveSettings({ ...settings.value, language: language.value }),
    )
  ) {
    settings.value = { ...state.value!.settings };
    screen.value = state.value?.onboarded ? "listings" : "onboarding";
    step.value = state.value?.identity.publicKey ? 2 : 1;
  }
}
async function create() {
  if (await action(t("working"), api.createIdentity)) step.value = 2;
}
async function login() {
  const enteredSecret = secret.value,
    enteredPassphrase = passphrase.value;
  secret.value = "";
  passphrase.value = "";
  if (
    await action(t("working"), () =>
      api.login(enteredSecret, enteredPassphrase),
    )
  ) {
    if (state.value?.profile) profile.value = { ...state.value.profile };
    if (state.value?.onboarded && state.value.termsAccepted)
      screen.value = "listings";
    else step.value = 2;
  }
}
async function exportKey() {
  if (busy.value) return;
  busy.value = t("working");
  error.value = "";
  notice.value = "";
  try {
    if (await api.exportKey()) {
      apply(await api.state());
      notice.value = t("keyExportedNotice");
    }
  } catch (cause) {
    error.value = String(cause);
  } finally {
    busy.value = "";
  }
}
async function finish() {
  if (!consent.value.every(Boolean)) return;
  const success = await action(t("signing"), () =>
    api.saveProfile({ ...profile.value }, true),
  );
  if (success && state.value?.onboarded) {
    sourceUrl.value = profile.value.website;
    screen.value = "connect";
  }
}
async function retry(ids: string[]) {
  const success = await action(t("working"), () => api.retry(ids));
  if (success && screen.value === "onboarding" && state.value?.onboarded) {
    screen.value = "connect";
    sourceUrl.value = state.value.profile?.website ?? "";
  }
}
async function scan() {
  if (!sourceOwned.value || busy.value || scanRunning.value) return;
  const scanId = crypto.randomUUID();
  activeScanId.value = scanId;
  scanProgress.value = null;
  scanHistory.value = [];
  liveScanUpdates.value = true;
  try {
    try {
      const stop = await api.onScanProgress((progress) => {
        if (disposed || progress.scanId !== activeScanId.value) return;
        scanProgress.value = progress;
        if (
          JSON.stringify(scanHistory.value.at(-1)) !== JSON.stringify(progress)
        ) {
          scanHistory.value = [...scanHistory.value.slice(-5), progress];
        }
      });
      if (disposed) {
        await stop();
        return;
      }
      stopScanEvents = stop;
    } catch {
      liveScanUpdates.value = false;
    }
    if (disposed) return;
    const success = await action(
      t("scanning"),
      () => api.scan(sourceUrl.value.trim(), scanId),
      t("previewNotice"),
    );
    if (disposed) return;
    modal.value = null;
    if (success) {
      screen.value = "listings";
      filter.value = "review";
    }
  } finally {
    await clearScanEvents();
    activeScanId.value = null;
  }
}
async function clearScanEvents() {
  const stop = stopScanEvents;
  stopScanEvents = undefined;
  try {
    await stop?.();
  } catch {
    /* A closed WebView must not hide a completed scan. */
  }
}
function openScan() {
  sourceUrl.value ||= state.value?.profile?.website ?? "";
  sourceOwned.value = false;
  modal.value = "scan";
}
function toggle(id: string) {
  if (busy.value || !state.value?.changes.some((c) => c.id === id)) return;
  selected.value = selected.value.includes(id)
    ? selected.value.filter((x) => x !== id)
    : [...selected.value, id];
}
function selectAll() {
  if (busy.value) return;
  selected.value = selected.value.length
    ? []
    : visibleChanges.value.map((c) => c.id);
}
function previewBatch() {
  if (busy.value || !selectedChanges.value.length) return;
  approvals.value = selectedChanges.value.map((c) => ({
    id: c.id,
    revision: c.revision,
  }));
  modal.value = "batch";
}
async function publish() {
  if (!batchReady.value) return;
  const approved = approvals.value.map((a) => ({ ...a }));
  if (
    await action(
      t("signing"),
      () => api.publish(approved),
      t("publishedNotice"),
    )
  ) {
    const remaining = selectedChanges.value.filter((c) =>
      approved.some((a) => a.id === c.id),
    );
    if (remaining.length) {
      notice.value = t("heldNotice");
      approvals.value = remaining.map((c) => ({
        id: c.id,
        revision: c.revision,
      }));
    } else modal.value = null;
  }
}
function openEditor(listing: Listing) {
  reviewQueue.value = changeMap.value.has(listing.id)
    ? modal.value === "batch"
      ? batch.value.map((c) => c.listingId)
      : visibleChanges.value.map((c) => c.listingId)
    : [];
  editing.value = listing;
}
function nextReview() {
  const next = state.value?.listings.find((l) => l.id === nextReviewId.value);
  editing.value = next ?? null;
}
async function saveDraft(listing: Listing) {
  const nextId = nextReviewId.value;
  if (await action(t("working"), () => api.edit(listing), t("draftNotice"))) {
    if (modal.value === "batch")
      approvals.value = selectedChanges.value.map((c) => ({
        id: c.id,
        revision: c.revision,
      }));
    editing.value = state.value?.listings.find((l) => l.id === nextId) ?? null;
  }
}
async function discardDraft() {
  if (!editing.value) return;
  const id = changeMap.value.get(editing.value.id)?.id;
  if (id && (await action(t("working"), () => api.discard([id])))) {
    if (modal.value === "batch")
      approvals.value = selectedChanges.value.map((c) => ({
        id: c.id,
        revision: c.revision,
      }));
    nextReview();
  }
}
function openSettings() {
  settings.value = { ...(state.value?.settings ?? defaultSettings()) };
  modal.value = "settings";
}
async function saveSettings() {
  if (
    await action(t("working"), () =>
      api.saveSettings({ ...settings.value, language: language.value }),
    )
  )
    modal.value = null;
}
function editProfile() {
  if (state.value?.profile) profile.value = { ...state.value.profile };
  modal.value = "profile";
}
async function saveProfile() {
  if (
    await action(t("signing"), () =>
      api.saveProfile({ ...profile.value }, false),
    )
  )
    modal.value = null;
}
async function openExternal(url: string) {
  try {
    await api.openExternal(url);
  } catch (cause) {
    error.value = String(cause);
  }
}
async function logout() {
  if (await action(t("working"), api.logout)) {
    screen.value = "splash";
    selected.value = [];
    consent.value = [false, false, false];
    profile.value = {
      name: "",
      businessName: "",
      website: "",
      phone: "",
      picture: null,
    };
  }
}
function closeModal() {
  if (!busy.value && !scanRunning.value) {
    if (editing.value) editing.value = null;
    else modal.value = null;
  }
}
function displayPrice(listing: Listing) {
  return priceLabel(
    listing.price,
    listing.facts.price_mode === "on-request"
      ? t("onRequest")
      : t("missingValue"),
    language.value,
  );
}
function statusLabel(status: string) {
  return t(
    (
      {
        accepted: "accepted",
        failed: "failed",
        rejected: "rejected",
        "pending-images": "pendingImages",
      } as Record<string, Message>
    )[status] ?? "failed",
  );
}
const fact = (listing: Listing, key: string) => {
  const value = listing.facts[key];
  return Array.isArray(value) ? value.join(", ") : value;
};
let previousFocus: HTMLElement | null = null;
watch(modalOpen, async (open) => {
  if (open) previousFocus = document.activeElement as HTMLElement | null;
  document.body.style.overflow = open ? "hidden" : "";
  await nextTick();
  if (open) {
    const dialog = document.querySelector<HTMLElement>('[role="dialog"]');
    (dialog?.querySelector<HTMLElement>("input,button") ?? dialog)?.focus();
  } else previousFocus?.focus();
});
watch(editing, async () => {
  if (!modalOpen.value) return;
  await nextTick();
  const dialog = document.querySelector<HTMLElement>('[role="dialog"]');
  dialog?.scrollTo?.(0, 0);
  dialog
    ?.querySelector<HTMLElement>("input,button")
    ?.focus({ preventScroll: true });
});
function keyboard(event: KeyboardEvent) {
  if (!modalOpen.value) return;
  if (event.key === "Escape") closeModal();
  if (event.key !== "Tab") return;
  const nodes = [
    ...document.querySelectorAll<HTMLElement>(
      '[role="dialog"] button:not(:disabled),[role="dialog"] input:not(:disabled),[role="dialog"] select:not(:disabled),[role="dialog"] textarea:not(:disabled),[role="dialog"] summary',
    ),
  ].filter((el) => el.getClientRects().length > 0);
  const first = nodes[0],
    last = nodes.at(-1);
  if (!nodes.length) {
    event.preventDefault();
    return;
  }
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last?.focus();
  }
  if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first?.focus();
  }
}
watch(language, (value) => {
  document.documentElement.lang = value;
});
onMounted(async () => {
  document.addEventListener("keydown", keyboard);
  if (!desktop) return;
  await action(t("working"), api.state);
  if (!state.value) return;
  language.value = state.value.settings.language;
  settings.value = { ...state.value.settings };
  if (state.value.profile) profile.value = { ...state.value.profile };
  sourceUrl.value = state.value.profile?.website ?? "";
  if (state.value.onboarded) screen.value = "listings";
  else if (state.value.identity.publicKey) {
    screen.value = "onboarding";
    step.value = 2;
  }
});
onUnmounted(() => {
  disposed = true;
  activeScanId.value = null;
  void clearScanEvents();
  document.removeEventListener("keydown", keyboard);
  document.body.style.overflow = "";
});
</script>

<template>
  <div class="client">
    <header class="topbar" :inert="modalOpen">
      <button
        class="wordmark"
        :aria-label="'Screen Estate'"
        @click="screen = state?.onboarded ? 'listings' : 'splash'"
      >
        <span class="brand-mark"><Icon name="home" :size="19" /></span
        >screen<span>estate.</span>
      </button>
      <div class="header-actions">
        <span
          v-if="state?.profile && screen === 'listings'"
          class="business-label"
          >{{ state.profile.businessName }}</span
        ><select
          v-model="language"
          :aria-label="t('language')"
          class="language-picker"
        >
          <option value="en">EN</option>
          <option value="nl">NL</option>
          <option value="fr">FR</option>
          <option value="de">DE</option></select
        ><button
          v-if="screen === 'listings'"
          class="icon-button"
          :aria-label="t('settings')"
          @click="openSettings"
        >
          <Icon name="settings" />
        </button>
      </div>
    </header>
    <main :inert="modalOpen">
      <div v-if="!desktop" class="notice browser-notice" role="status">
        <Icon name="lock" :size="17" />
        <p>{{ t("browserNotice") }}</p>
      </div>
      <div v-if="error" class="notice error-notice" role="alert">
        <Icon name="warning" :size="18" />
        <p>{{ error }}</p>
        <button
          class="icon-button"
          :aria-label="t('close')"
          @click="error = ''"
        >
          <Icon name="close" :size="16" />
        </button>
      </div>
      <div v-if="notice" class="notice success-notice" role="status">
        <Icon name="check" :size="17" />
        <p>{{ notice }}</p>
        <button
          class="icon-button"
          :aria-label="t('close')"
          @click="notice = ''"
        >
          <Icon name="close" :size="16" />
        </button>
      </div>

      <section v-if="screen === 'splash'" class="splash">
        <div class="splash-copy">
          <div class="eyebrow">SCREEN ESTATE / NOSTR PROPERTY CLIENT</div>
          <h1>{{ t("splashTitle") }}</h1>
          <p class="lead">{{ t("splashBody") }}</p>
          <button
            class="button primary large"
            :disabled="!desktop || !!busy"
            @click="start"
          >
            {{ t("getStarted") }}<Icon name="arrow" :size="18" />
          </button>
          <div class="privacy-line">
            <Icon name="lock" :size="14" />{{ t("privateByDesign") }}
          </div>
        </div>
        <div class="splash-art" aria-hidden="true">
          <div class="art-label">ONE SOURCE. YOUR SIGNATURE.</div>
          <svg viewBox="0 0 400 360" fill="none">
            <path
              d="M66 288h268M91 288V144l109-79 109 79v144"
              stroke="currentColor"
              stroke-width="2"
            />
            <path
              d="M68 162 200 65l132 97M174 288v-80h52v80M123 166h33v39h-33zM244 166h33v39h-33zM123 229h33v35h-33zM244 229h33v35h-33z"
              stroke="currentColor"
              stroke-width="2"
            />
            <path
              d="M200 25v15M345 87l-12 9M55 87l12 9"
              stroke="#c96545"
              stroke-width="2"
            />
            <circle
              cx="304"
              cy="276"
              r="37"
              fill="#f7f5ee"
              stroke="#c96545"
              stroke-width="1.5"
            />
            <path d="m288 276 10 10 20-23" stroke="#c96545" stroke-width="2" />
          </svg>
          <div class="art-bottom">
            <span>30402</span><span>SIGNED BY YOU</span>
          </div>
        </div>
        <div class="splash-steps">
          <span><b>01</b>{{ t("connect") }}</span
          ><i></i><span><b>02</b>{{ t("review") }}</span
          ><i></i><span><b>03</b>{{ t("publish") }}</span>
        </div>
      </section>

      <section v-else-if="screen === 'onboarding'" class="onboarding">
        <aside class="onboarding-rail">
          <div class="eyebrow">{{ t("step", { n: step }) }}</div>
          <ol>
            <li
              v-for="(label, i) in ['identity', 'brokerage', 'finish'] as const"
              :key="label"
              :class="{ active: step === i + 1, done: step > i + 1 }"
            >
              <span>{{ i + 1 }}</span
              >{{ t(label) }}
            </li>
          </ol>
          <p><Icon name="lock" :size="14" />{{ t("privateByDesign") }}</p>
          <button class="text-button" :disabled="!!busy" @click="openSettings">
            {{ t("settings") }}
          </button>
        </aside>
        <div class="wizard-card">
          <div
            v-if="state?.identity.locked && state.identity.publicKey"
            class="unlock-line"
          >
            <span><Icon name="lock" :size="16" />{{ t("locked") }}</span
            ><button
              class="button secondary small"
              :disabled="!!busy"
              @click="action(t('working'), api.unlock)"
            >
              {{ t("unlock") }}
            </button>
          </div>
          <template v-if="step === 1"
            ><div class="eyebrow">01 / NOSTR IDENTITY</div>
            <h2>{{ t("identityTitle") }}</h2>
            <p class="section-description">{{ t("identityBody") }}</p>
            <div class="segmented">
              <button
                :class="{ active: !loginMode }"
                @click="loginMode = false"
              >
                {{ t("newIdentity") }}</button
              ><button :class="{ active: loginMode }" @click="loginMode = true">
                {{ t("login") }}
              </button>
            </div>
            <form v-if="loginMode" @submit.prevent="login">
              <label
                >{{ t("secretLabel")
                }}<textarea
                  v-model="secret"
                  name="secret"
                  rows="3"
                  autocomplete="off"
                  autocapitalize="off"
                  spellcheck="false"
                  required
                />
              </label>
              <details>
                <summary>{{ t("passphrase") }}</summary>
                <input
                  v-model="passphrase"
                  name="passphrase"
                  type="password"
                  autocomplete="off"
                  :aria-label="t('passphrase')"
                />
              </details>
              <p class="form-help">{{ t("secretHelp") }}</p>
              <button
                class="button primary full"
                :disabled="!desktop || !!busy"
              >
                {{ t("login") }}<Icon name="arrow" :size="17" />
              </button>
            </form>
            <div v-else class="new-key-panel">
              <Icon name="lock" :size="34" />
              <p>{{ t("privateByDesign") }}</p>
              <button
                class="button primary full"
                :disabled="!desktop || !!busy"
                @click="create"
              >
                {{ t("newIdentity") }}<Icon name="arrow" :size="17" />
              </button></div
          ></template>
          <template v-else-if="step === 2"
            ><div class="eyebrow">02 / PUBLIC PROFILE</div>
            <h2>{{ t("profileTitle") }}</h2>
            <p class="section-description">{{ t("profileBody") }}</p>
            <form @submit.prevent="step = 3">
              <ProfileFields v-model="profile" :language="language" />
              <div class="wizard-actions">
                <button
                  type="button"
                  class="text-button"
                  :disabled="!!busy"
                  @click="step = 1"
                >
                  {{ t("back") }}</button
                ><button class="button primary" :disabled="!!busy">
                  {{ t("continue") }}<Icon name="arrow" :size="16" />
                </button>
              </div></form
          ></template>
          <template v-else
            ><div class="eyebrow">03 / YOUR KEY & YOUR RIGHTS</div>
            <h2>{{ t("keyTitle") }}</h2>
            <p class="section-description">{{ t("keyBody") }}</p>
            <div class="key-export">
              <Icon name="lock" :size="24" />
              <div>
                <code>{{ state?.identity.npub?.slice(0, 27) }}…</code
                ><span>{{ t("keyNotPublic") }}</span>
              </div>
              <button
                class="button secondary small"
                :disabled="!!busy || state?.identity.locked"
                @click="exportKey"
              >
                <Icon
                  :name="state?.identity.keyExported ? 'check' : 'arrow'"
                  :size="16"
                />{{ t(state?.identity.keyExported ? "keySaved" : "saveKey") }}
              </button>
            </div>
            <div class="terms">
              <label
                v-for="(key, i) in [
                  'termsAsIs',
                  'termsOwnership',
                  'termsCc0',
                ] as const"
                :key="key"
                class="check"
                ><input
                  v-model="consent[i]"
                  type="checkbox"
                  :disabled="!!busy"
                /><span>{{ t(key) }}</span></label
              ><button
                class="text-button"
                @click="
                  openExternal(
                    'https://creativecommons.org/publicdomain/zero/1.0/',
                  )
                "
              >
                {{ t("officialLicense") }}<Icon name="external" :size="13" />
              </button>
            </div>
            <p class="form-help">
              {{
                t("publicProfileNote", {
                  relay:
                    state?.settings.profileRelayUrl ?? settings.profileRelayUrl,
                })
              }}
            </p>
            <div v-if="retryable.length" class="inline-warning">
              <p v-for="delivery in retryable" :key="delivery.id">
                {{ delivery.title }}: {{ delivery.error }}
              </p>
              <button
                class="button secondary"
                :disabled="!!busy || state?.identity.locked"
                @click="retry(retryable.map((d) => d.id))"
              >
                {{ t("retry") }}
              </button>
            </div>
            <div class="wizard-actions">
              <button class="text-button" :disabled="!!busy" @click="step = 2">
                {{ t("back") }}</button
              ><button
                class="button primary"
                :disabled="
                  !state?.identity.keyExported ||
                  !consent.every(Boolean) ||
                  !!busy ||
                  state?.identity.locked
                "
                @click="finish"
              >
                {{ t("finishOnboarding") }}<Icon name="arrow" :size="16" />
              </button></div
          ></template>
        </div>
      </section>

      <section v-else-if="screen === 'connect'" class="connect-card">
        <div class="eyebrow">YOUR WEBSITE / YOUR PORTFOLIO</div>
        <h2>{{ t("connectTitle") }}</h2>
        <p class="section-description">{{ t("connectBody") }}</p>
        <form @submit.prevent="scan">
          <label
            >{{ t("website")
            }}<input
              v-model="sourceUrl"
              type="url"
              placeholder="https://your-agency.be"
              required /></label
          ><label class="check"
            ><input v-model="sourceOwned" type="checkbox" />{{
              t("ownWebsite")
            }}</label
          ><button
            class="button primary full"
            :disabled="!!busy || !sourceOwned || state?.identity.locked"
          >
            {{ t("pullListings") }}<Icon name="arrow" :size="17" />
          </button>
        </form>
        <button
          class="text-button skip-button"
          :disabled="!!busy"
          @click="
            screen = 'listings';
            action(t('loading'), api.load);
          "
        >
          {{ t("skip") }}
        </button>
      </section>

      <section v-else class="portfolio">
        <div class="portfolio-heading">
          <div>
            <div class="eyebrow">
              {{ state?.profile?.businessName || "SCREEN ESTATE" }}
            </div>
            <h1>{{ t("listingsTitle") }}</h1>
            <p>{{ t("listingsSubtitle") }}</p>
          </div>
          <div class="portfolio-actions">
            <button
              v-if="state?.identity.locked"
              class="button secondary"
              :disabled="!!busy"
              @click="action(t('working'), api.unlock)"
            >
              <Icon name="lock" :size="16" />{{ t("unlock") }}</button
            ><button
              class="button secondary"
              :disabled="!!busy"
              @click="action(t('loading'), api.load)"
            >
              <Icon name="refresh" :size="16" />{{ t("refresh") }}</button
            ><button
              class="button primary"
              :disabled="!!busy || state?.identity.locked"
              @click="openScan"
            >
              <Icon name="link" :size="16" />{{ t("syncWebsite") }}
            </button>
          </div>
        </div>
        <div class="inventory-toolbar">
          <div class="tabs">
            <button
              :class="{ active: filter === 'all' }"
              @click="filter = 'all'"
            >
              {{ t("allListings")
              }}<span>{{ state?.listings.length ?? 0 }}</span></button
            ><button
              :class="{ active: filter === 'review' }"
              @click="filter = 'review'"
            >
              {{ t("toReview") }}<span>{{ state?.changes.length ?? 0 }}</span>
            </button>
          </div>
          <label class="search"
            ><Icon name="search" :size="17" /><input
              v-model="query"
              :aria-label="t('search')"
              :placeholder="t('search')"
          /></label>
        </div>
        <div
          v-if="state?.changes.length"
          class="selection-summary"
          role="status"
          aria-live="polite"
        >
          <strong>{{ t("selectionCount", { n: selected.length }) }}</strong>
          <span>{{ t("selectionHelp") }}</span>
        </div>
        <div
          v-if="state?.scan"
          :class="['scan-summary', { incomplete: !state.scan.complete }]"
        >
          <div>
            <Icon
              :name="state.scan.complete ? 'check' : 'warning'"
              :size="16"
            /><strong>{{
              t(state.scan.complete ? "completeScan" : "incompleteScan")
            }}</strong
            ><span>{{
              t("scanCounts", {
                checked: state.scan.pagesScanned,
                found: state.scan.pagesDiscovered,
                listings: state.scan.listingPages,
              })
            }}</span>
          </div>
          <details v-if="state.scan.errors.length">
            <summary>
              {{ t("scanErrors") }} ({{ state.scan.errors.length }})
            </summary>
            <p v-for="(item, i) in state.scan.errors" :key="i">
              <code>{{ item.url }}</code
              ><span>{{ item.message }}</span>
            </p>
          </details>
        </div>
        <div v-if="!listings.length" class="empty-state">
          <Icon name="home" :size="38" />
          <h2>{{ t(state?.listings.length ? "noMatches" : "emptyTitle") }}</h2>
          <p>{{ t("emptyBody") }}</p>
          <button
            class="button primary"
            :disabled="!!busy || state?.identity.locked"
            @click="openScan"
          >
            {{ t("syncWebsite") }}<Icon name="arrow" :size="17" />
          </button>
        </div>
        <div v-else class="listing-grid">
          <article
            v-for="listing in listings"
            :key="listing.id"
            class="listing-card"
            :class="{
              selected: selectedChanges.some((c) => c.listingId === listing.id),
            }"
            :data-listing-id="listing.id"
          >
            <button
              class="listing-image"
              :aria-label="`${t('edit')}: ${listing.title}`"
              @click="openEditor(listing)"
            >
              <img
                :src="state?.previews[listing.id] || blankImage"
                :alt="listing.title"
                loading="lazy"
              /><span v-if="fact(listing, 'transaction')" class="transaction">{{
                fact(listing, "transaction") === "sale"
                  ? t("sale")
                  : fact(listing, "transaction") === "rent"
                    ? t("rent")
                    : fact(listing, "transaction")
              }}</span
              ><span
                v-if="selectedChanges.some((c) => c.listingId === listing.id)"
                class="selected-marker"
                ><Icon name="check" :size="14" />{{
                  t("selectedForUpload")
                }}</span
              ><span v-if="listing.images.length" class="photo-count"
                >{{ listing.images.length }}
                {{ editorText("photos", language) }}</span
              >
            </button>
            <div class="listing-body">
              <div class="listing-meta">
                <span>{{ listing.location || t("missingValue") }}</span
                ><span v-if="listing.reference">{{ listing.reference }}</span>
              </div>
              <h3>
                <button @click="openEditor(listing)">
                  {{ listing.title || t("missingValue") }}
                </button>
              </h3>
              <div class="listing-price">
                {{ displayPrice(listing)
                }}<small v-if="listing.price?.frequency">
                  /
                  {{
                    ["hour", "day", "week", "month", "year"].includes(
                      listing.price.frequency,
                    )
                      ? t(listing.price.frequency as Message)
                      : listing.price.frequency
                  }}</small
                >
              </div>
              <div class="listing-bottom">
                <label v-if="changeMap.get(listing.id)" class="selection"
                  ><input
                    type="checkbox"
                    :aria-label="t('select', { title: listing.title })"
                    :checked="selected.includes(changeMap.get(listing.id)!.id)"
                    :disabled="!!busy"
                    @change="toggle(changeMap.get(listing.id)!.id)"
                  /><span class="include-label">{{
                    t("includeUpload")
                  }}</span></label
                >
                <span
                  v-if="changeMap.get(listing.id)"
                  :class="[
                    'badge',
                    !changeMap.get(listing.id)!.canPublish
                      ? 'attention'
                      : changeMap.get(listing.id)!.kind,
                  ]"
                  >{{
                    t(
                      !changeMap.get(listing.id)!.canPublish
                        ? "needsDetails"
                        : changeMap.get(listing.id)!.kind === "new"
                          ? "new"
                          : "changed",
                    )
                  }}</span
                ><span v-else class="synced"
                  ><Icon name="check" :size="13" />{{ t("inSync") }}</span
                ><button class="text-button" @click="openEditor(listing)">
                  {{ t(changeMap.has(listing.id) ? "reviewDetails" : "edit")
                  }}<Icon name="arrow" :size="13" />
                </button>
              </div>
              <ul
                v-if="changeMap.get(listing.id)?.issues.length"
                class="card-issues"
              >
                <li
                  v-for="issue in changeMap.get(listing.id)!.issues"
                  :key="issue"
                >
                  {{ issue }}
                </li>
              </ul>
            </div>
          </article>
        </div>
        <div v-if="state?.changes.length" class="approval-bar">
          <div>
            <strong class="selected-count">{{
              t("selectionCount", { n: selected.length })
            }}</strong>
            <span class="selection-readiness"
              >{{ t("readyCount", { n: selectedReady }) }} ·
              {{
                t("needsDetailsCount", { n: selected.length - selectedReady })
              }}</span
            >
            <button
              class="text-button"
              :disabled="!!busy || (!selected.length && !visibleChanges.length)"
              @click="selectAll"
            >
              {{ t(selected.length ? "clearSelection" : "selectAll") }}
            </button>
            <p v-if="hiddenSelected" class="hidden-selection">
              {{ t("selectedHidden", { n: hiddenSelected }) }}
            </p>
            <p>{{ t("extraSafe") }}</p>
          </div>
          <button
            class="button primary"
            :disabled="!selectedChanges.length || !!busy"
            @click="previewBatch"
          >
            {{ t("reviewSelected", { n: selected.length })
            }}<Icon name="arrow" :size="16" />
          </button>
        </div>
        <section v-if="state?.deliveries.length" class="delivery-results">
          <div class="delivery-heading">
            <h2>{{ t("deliveries") }}</h2>
            <button
              v-if="retryable.length"
              class="text-button"
              :disabled="!!busy || state.identity.locked"
              @click="retry(retryable.map((d) => d.id))"
            >
              {{ t("retry") }} ({{ retryable.length }})
            </button>
          </div>
          <div
            v-for="delivery in state.deliveries"
            :key="delivery.id"
            class="delivery-row"
          >
            <Icon
              :name="delivery.status === 'accepted' ? 'check' : 'warning'"
              :size="16"
            />
            <div>
              <strong>{{ delivery.title }}</strong>
              <p v-if="delivery.error">{{ delivery.error }}</p>
              <code v-if="delivery.eventId" :title="delivery.eventId"
                >{{ delivery.eventId.slice(0, 20) }}…</code
              >
            </div>
            <span :class="['badge', delivery.status]">{{
              statusLabel(delivery.status)
            }}</span
            ><button
              v-if="['failed', 'pending-images'].includes(delivery.status)"
              class="text-button"
              :disabled="!!busy || state.identity.locked"
              @click="retry([delivery.id])"
            >
              {{ t("retry") }}
            </button>
          </div>
          <p class="form-help">{{ t("relayAcceptance") }}</p>
        </section>
      </section>
    </main>
    <footer :inert="modalOpen">
      <span>{{ t("appTag") }}</span
      ><span>SCREEN ESTATE <b>0.2.0</b></span>
    </footer>

    <div v-if="modalOpen" class="modal-backdrop" @click.self="closeModal">
      <section
        class="modal"
        :class="{
          'editor-modal': editing,
          'batch-modal': modal === 'batch',
          'scan-modal': scanRunning,
        }"
        role="dialog"
        aria-modal="true"
        aria-labelledby="dialog-title"
        tabindex="-1"
      >
        <ScanActivity
          v-if="scanRunning"
          :progress="scanProgress"
          :history="scanHistory"
          :language="language"
          :source="sourceUrl"
          :live="liveScanUpdates"
        />
        <template v-else>
          <div v-if="editing && reviewQueue.length" class="review-navigation">
            <strong>{{
              t("reviewProgress", {
                current: reviewIndex + 1,
                total: reviewQueue.length,
              })
            }}</strong>
            <button class="text-button" :disabled="!!busy" @click="nextReview">
              {{ t(nextReviewId ? "skip" : "reviewComplete")
              }}<Icon name="arrow" :size="14" />
            </button>
          </div>
          <ListingEditor
            v-if="editing"
            :listing="editing"
            :language="language"
            :busy="!!busy"
            :issues="changeMap.get(editing.id)?.issues ?? []"
            :save-label="
              t(
                nextReviewId
                  ? 'saveAndNext'
                  : modal === 'batch'
                    ? 'saveAndReturn'
                    : 'saveDraft',
              )
            "
            :can-discard="changeMap.has(editing.id)"
            @save="saveDraft"
            @close="closeModal"
            @source="openExternal"
            @discard="discardDraft"
          />
          <template v-else-if="modal === 'scan'"
            ><div class="modal-heading">
              <h2 id="dialog-title">{{ t("syncWebsite") }}</h2>
              <button
                class="close-button"
                :aria-label="t('close')"
                @click="closeModal"
              >
                &times;
              </button>
            </div>
            <p class="section-description">{{ t("connectBody") }}</p>
            <form @submit.prevent="scan">
              <label
                >{{ t("website")
                }}<input
                  v-model="sourceUrl"
                  type="url"
                  required
                  placeholder="https://your-agency.be" /></label
              ><label class="check"
                ><input v-model="sourceOwned" type="checkbox" />{{
                  t("ownWebsite")
                }}</label
              >
              <p class="form-help">{{ t("extraSafe") }}</p>
              <div class="modal-actions">
                <button
                  type="button"
                  class="button secondary"
                  @click="closeModal"
                >
                  {{ t("cancel") }}</button
                ><button
                  class="button primary"
                  :disabled="!!busy || !sourceOwned"
                >
                  {{ t("pullListings") }}<Icon name="arrow" :size="16" />
                </button>
              </div></form
          ></template>
          <template v-else-if="modal === 'batch'"
            ><div class="modal-heading">
              <div>
                <div class="eyebrow">
                  {{ t("reviewSelected", { n: approvals.length }) }}
                </div>
                <h2 id="dialog-title">{{ t("batchTitle") }}</h2>
              </div>
              <button
                class="close-button"
                :aria-label="t('close')"
                @click="closeModal"
              >
                &times;
              </button>
            </div>
            <p class="section-description">{{ t("batchBody") }}</p>
            <div class="target-line">
              <span>{{ t("listingRelay") }}</span
              ><code>{{ state?.settings.relayUrl }}</code>
            </div>
            <div
              v-if="!batchReady"
              id="batch-blockers"
              class="inline-warning"
              role="status"
            >
              {{ t("blockingSelection") }}
            </div>
            <article v-for="change in batch" :key="change.id" class="diff-card">
              <h3>
                {{ change.title || t("missingValue")
                }}<span :class="['badge', change.kind]">{{
                  t(change.kind === "new" ? "new" : "changed")
                }}</span>
              </h3>
              <section v-if="change.kind === 'new'" class="new-listing-preview">
                <img
                  :src="state?.previews[change.listingId] || blankImage"
                  :alt="change.draft.title"
                />
                <div>
                  <span class="eyebrow">{{ t("firstPublication") }}</span
                  ><strong class="preview-price">{{
                    displayPrice(change.draft)
                  }}</strong>
                  <p>{{ change.draft.location || t("missingValue") }}</p>
                  <p v-if="change.draft.summary">{{ change.draft.summary }}</p>
                </div>
                <p class="review-description">
                  {{ change.draft.description || t("missingValue") }}
                </p>
                <dl class="preview-facts">
                  <div
                    v-for="field in reviewFields(
                      change.fields.filter((f) => f.field === 'facts'),
                      language,
                      t('missingValue'),
                    )"
                    :key="field.field"
                  >
                    <dt>{{ field.label }}</dt>
                    <dd>{{ field.after }}</dd>
                  </div>
                  <div>
                    <dt>{{ fieldLabel("language", language) }}</dt>
                    <dd>{{ change.draft.language || t("missingValue") }}</dd>
                  </div>
                </dl>
                <details
                  v-if="change.draft.images.length"
                  class="preview-images"
                >
                  <summary>
                    {{ change.draft.images.length }}
                    {{ editorText("photos", language) }}
                  </summary>
                  <ol>
                    <li
                      v-for="(url, index) in change.draft.images"
                      :key="index"
                    >
                      <code>{{ url }}</code>
                    </li>
                  </ol>
                </details>
              </section>
              <div
                v-for="field in change.kind === 'new'
                  ? []
                  : reviewFields(change.fields, language, t('missingValue'))"
                :key="field.field"
                class="diff-row"
              >
                <strong>{{ field.label }}</strong>
                <div>
                  <span>{{ t("before") }}</span
                  ><del>{{ field.before }}</del>
                </div>
                <Icon name="arrow" :size="15" />
                <div>
                  <span>{{ t("after") }}</span
                  ><ins>{{ field.after }}</ins>
                </div>
              </div>
              <ul v-if="change.issues.length" class="review-issues">
                <li v-for="issue in change.issues" :key="issue">{{ issue }}</li>
              </ul>
              <button
                class="button secondary small"
                :disabled="!!busy"
                @click="openEditor(change.draft)"
              >
                {{ t("reviewDetails") }}<Icon name="arrow" :size="14" />
              </button>
            </article>
            <p class="form-help">{{ t("deliveryNote") }}</p>
            <div class="modal-actions">
              <button
                class="button secondary"
                :disabled="!!busy"
                @click="closeModal"
              >
                {{ t("back") }}</button
              ><button
                v-if="state?.identity.locked"
                class="button secondary"
                :disabled="!!busy"
                @click="action(t('working'), api.unlock)"
              >
                {{ t("unlock") }}</button
              ><button
                class="button primary"
                :disabled="
                  !!busy ||
                  !batchReady ||
                  state?.identity.locked ||
                  !state?.termsAccepted
                "
                :aria-describedby="!batchReady ? 'batch-blockers' : undefined"
                @click="publish"
              >
                {{ t("approve") }}<Icon name="send" :size="16" />
              </button></div
          ></template>
          <template v-else-if="modal === 'settings'"
            ><div class="modal-heading">
              <h2 id="dialog-title">{{ t("settingsTitle") }}</h2>
              <button
                class="close-button"
                :aria-label="t('close')"
                @click="closeModal"
              >
                &times;
              </button>
            </div>
            <form @submit.prevent="saveSettings">
              <label
                >{{ t("listingRelay")
                }}<input
                  v-model="settings.relayUrl"
                  type="url"
                  required /></label
              ><label
                >{{ t("profileRelay")
                }}<input
                  v-model="settings.profileRelayUrl"
                  type="url"
                  required
                /><small>{{ t("profileRelayHelp") }}</small></label
              ><label
                >{{ t("blossom")
                }}<input v-model="settings.blossomUrl" type="url" required
              /></label>
              <div class="modal-actions">
                <button
                  type="button"
                  class="button secondary"
                  @click="closeModal"
                >
                  {{ t("cancel") }}</button
                ><button class="button primary" :disabled="!!busy">
                  {{ t("saveSettings") }}
                </button>
              </div>
            </form>
            <div v-if="state?.identity.publicKey" class="account-settings">
              <code>{{ state.identity.npub }}</code>
              <div>
                <button
                  class="text-button"
                  :disabled="!!busy || state.identity.locked"
                  @click="
                    modal = 'profile';
                    editProfile();
                  "
                >
                  {{ t("profile") }}</button
                ><button
                  class="text-button"
                  :disabled="!!busy || state.identity.locked"
                  @click="exportKey"
                >
                  {{ t("saveKey") }}</button
                ><button
                  class="text-button danger-text"
                  :disabled="!!busy"
                  @click="
                    closeModal();
                    logout();
                  "
                >
                  {{ t("logout") }}
                </button>
              </div>
            </div></template
          >
          <template v-else-if="modal === 'profile'"
            ><div class="modal-heading">
              <h2 id="dialog-title">{{ t("profile") }}</h2>
              <button
                class="close-button"
                :aria-label="t('close')"
                @click="closeModal"
              >
                &times;
              </button>
            </div>
            <p class="section-description">{{ t("profileBody") }}</p>
            <form @submit.prevent="saveProfile">
              <ProfileFields v-model="profile" :language="language" />
              <p class="form-help">
                {{
                  t("publicProfileNote", {
                    relay: state?.settings.profileRelayUrl ?? "",
                  })
                }}
              </p>
              <div class="modal-actions">
                <button
                  type="button"
                  class="button secondary"
                  @click="closeModal"
                >
                  {{ t("cancel") }}</button
                ><button
                  class="button primary"
                  :disabled="!!busy || state?.identity.locked"
                >
                  {{ t("saveProfile") }}
                </button>
              </div>
            </form></template
          >
        </template>
      </section>
    </div>
    <div v-if="busy && !scanRunning" class="busy-toast" role="status">
      <Icon name="refresh" class="spinning" :size="16" />{{ busy }}
    </div>
  </div>
</template>
