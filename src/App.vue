<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import * as api from "./api";
import Icon from "./Icon.vue";
import ProfileFields from "./ProfileFields.vue";
import ProfileSetup from "./ProfileSetup.vue";
import PublishActivity from "./PublishActivity.vue";
import ListingEditor from "./ListingEditor.vue";
import ScanActivity from "./ScanProgress.vue";
import WorkflowSteps from "./WorkflowSteps.vue";
import CoverPhoto from "./CoverPhoto.vue";
import Nip05Setup from "./Nip05Setup.vue";
import UpdateCheck from "./UpdateCheck.vue";
import LocalAiSettings from "./LocalAiSettings.vue";
import ImportContext from "./ImportContext.vue";
import "./account-setup.css";
import "./publication-overview.css";
import { publishCopy, type PublishCopyKey } from "./publish-copy";
import { journeyText, type JourneyKey } from "./journey-text";
import { suggestLanguage } from "./language";
import { verificationLabel, nip05Linked } from "./nip05-copy";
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
  type PictureAttachment,
  type Change,
  type PublishProgress,
} from "./types";

const desktop = api.available();
const state = ref<AppState | null>(null);
const screen = ref<"splash" | "onboarding" | "connect" | "verification" | "listings">("splash");
const language = ref<Language>(suggestLanguage());
const languageEdited = ref(false);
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
const pictureAttachment = ref<PictureAttachment | null>(null);
const consent = ref([false, false, false]);
const sourceUrl = ref("");
const sourceOwned = ref(false);
const busy = ref("");
const activeScanId = ref<string | null>(null);
const publishProgress = ref<PublishProgress | null>(null);
const publishing = ref(false);
const publicationHasDemo = ref(false);
let stopPublishEvents: (() => void) | undefined;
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
const coverRequests = ref(new Map<string, string>());
const coversLoading = ref<string[]>([]);
const attemptedCovers = new Map<string, string>();
const profileRejection = ref<string | null>(null);
const reviewQueue = ref<string[]>([]);
const approvals = ref<{ id: string; revision: string }[]>([]);
const t = (key: Message, values: Record<string, string | number> = {}) =>
  translate(language.value, key, values);
const j = (key: JourneyKey) => journeyText(key, language.value);
const p = (key: PublishCopyKey, values?: Record<string, string | number>) =>
  publishCopy(language.value, key, values);
const publishable = (change: Change) => change.canPublish && change.fields.length > 0 && !change.publicationBlocker;
const readyChanges = computed(() => state.value?.changes.filter(publishable) ?? []);
const blockedChanges = computed(() => state.value?.changes.filter((change) => !publishable(change)) ?? []);
const hasDemoChanges = computed(() => state.value?.changes.some((change) => change.demo) ?? false);
const aiEvidence = (listing: Listing) => listing.warnings.filter((warning) => warning.startsWith("Local AI suggestion:"));
const aiAssistedCount = computed(() => state.value?.changes.filter((change) => aiEvidence(change.draft).length).length ?? 0);
const clock = ref(Date.now() / 1000);
let clockTimer: ReturnType<typeof setInterval> | undefined;
const verificationSkipped = computed(() => state.value?.nip05.setup === "skipped");
const verificationStatus = computed(() => state.value
  ? verificationLabel(state.value, language.value, clock.value)
  : "");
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
  () => selectedChanges.value.filter(publishable).length,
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
        (c) => c.id === a.id && c.revision === a.revision && publishable(c),
      ),
    ),
);
const batchHasDemo = computed(() => batch.value.some((change) => change.demo));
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
const pendingProfiles = computed(() =>
  (state.value?.deliveries ?? []).filter(
    (d) => d.kind === "profile" && ["failed", "pending-images"].includes(d.status),
  ),
);
const profileProblems = computed(() => {
  if (pendingProfiles.value.length) return pendingProfiles.value;
  const latest = state.value?.deliveries.find((d) => d.kind === "profile");
  return latest?.status === "rejected" &&
    (!state.value?.onboarded || latest.id === profileRejection.value)
    ? [latest]
    : [];
});
const modalOpen = computed(
   () => !!modal.value || !!editing.value || scanRunning.value || !!publishProgress.value,
);
function apply(next: AppState) {
  if (next.identity.publicKey !== state.value?.identity.publicKey) {
    coverRequests.value = new Map();
    attemptedCovers.clear();
    profileRejection.value = null;
    pictureAttachment.value = null;
  } else {
    // Evicted cached covers should get a fresh attempt, not a permanent placeholder.
    for (const id of Object.keys(state.value?.previews ?? {})) {
      if (!next.previews[id]) attemptedCovers.delete(id);
    }
  }
  state.value = next;
  selected.value = selected.value.filter((id) =>
    next.changes.some((c) => c.id === id),
  );
}
function requestCover(id: string) {
  const source = state.value?.listings.find((l) => l.id === id)?.images[0];
  if (!source || state.value?.previews[id] || attemptedCovers.get(id) === source)
    return;
  coverRequests.value = new Map(coverRequests.value).set(id, source);
}
function retryCover(id: string) {
  attemptedCovers.delete(id);
  requestCover(id);
}
function failedCover(id: string) {
  const source = state.value?.listings.find((listing) => listing.id === id)?.images[0];
  if (!source || !state.value) return;
  attemptedCovers.set(id, source);
  delete state.value.previews[id];
  state.value.previewErrors[id] = t("coverUnavailable");
}
async function loadCovers() {
  if (disposed || !desktop || busy.value || coversLoading.value.length) return;
  const requests = [...coverRequests.value]
    .filter(([id, source]) =>
      state.value?.listings.some((l) => l.id === id && l.images[0] === source) &&
      !state.value.previews[id],
    )
    .slice(0, 24);
  if (!requests.length) return;
  const identity = state.value!.identity.publicKey;
  const remaining = new Map(coverRequests.value);
  for (const [id, source] of requests) {
    remaining.delete(id);
    attemptedCovers.set(id, source);
  }
  coversLoading.value = requests.map(([id]) => id);
  coverRequests.value = remaining;
  try {
    const next = await api.loadPreviews(coversLoading.value);
    if (disposed || !state.value || state.value.identity.publicKey !== identity)
      return;
    // A cover response must never replace newer drafts, selections or account state.
    for (const [id, source] of requests) {
      if (!state.value.listings.some((l) => l.id === id && l.images[0] === source)) continue;
      if (next.previews[id]) {
        state.value.previews[id] = next.previews[id];
        delete state.value.previewErrors[id];
      } else if (next.previewErrors[id]) state.value.previewErrors[id] = next.previewErrors[id];
    }
  } catch {
    if (state.value?.identity.publicKey === identity) {
      for (const [id, source] of requests) {
        if (state.value.listings.some((listing) => listing.id === id && listing.images[0] === source)) {
          state.value.previewErrors[id] = t("coverUnavailable");
        }
      }
    }
  } finally {
    coversLoading.value = [];
  }
}
watch([busy, coverRequests, coversLoading], () => void loadCovers(), {
  flush: "post",
});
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
    step.value = state.value?.identity.publicKey
      ? state.value.termsAccepted && pendingProfiles.value.length ? 3 : 2
      : 1;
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
    else step.value = state.value?.termsAccepted && pendingProfiles.value.length ? 3 : 2;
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
  const previous = new Set(state.value?.deliveries.map((d) => d.id));
  const success = await action(t("signing"), () =>
    api.saveProfile({ ...profile.value }, true, pictureAttachment.value?.id ?? null),
  );
  reconcilePicture(previous);
  if (success && state.value?.onboarded && !pendingProfiles.value.length) {
    pictureAttachment.value = null;
    sourceUrl.value = profile.value.website;
    screen.value = "connect";
  }
}
async function retry(ids: string[]) {
  const previousPicture = state.value?.profile?.picture ?? null;
  const success = await action(t("working"), () => api.retry(ids));
  if (!success) return;
  if (profile.value.picture === previousPicture && state.value?.profile) {
    profile.value = { ...profile.value, picture: state.value.profile.picture };
  }
  const rejection = state.value?.deliveries.find(
    (d) => ids.includes(d.id) && d.kind === "profile" && d.status === "rejected",
  );
  profileRejection.value = rejection?.id ?? null;
  if (screen.value === "onboarding" && state.value?.onboarded && !pendingProfiles.value.length) {
    pictureAttachment.value = null;
    screen.value = "connect";
    sourceUrl.value = state.value.profile?.website ?? "";
  } else if (modal.value === "profile" && !profileProblems.value.length) {
    notice.value = t("profileRetried");
  }
}
function reconcilePicture(previous: Set<string>) {
  const queued = state.value?.deliveries.find((d) => d.kind === "profile" && !previous.has(d.id));
  if (!queued) return;
  pictureAttachment.value = null;
  if (["accepted", "pending-images"].includes(queued.status) && state.value?.profile) {
    profile.value = { ...profile.value, picture: state.value.profile.picture };
  }
}
async function stopProfileUpload(id: string) {
  if (await action(t("working"), () => api.cancelProfileUpload(id))) {
    if (screen.value === "onboarding" && state.value?.onboarded)
      screen.value = "connect";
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
async function loadExisting() {
  if (await action(t("loading"), api.load))
    screen.value = "listings";
}
function openVerification() {
  if (busy.value) return;
  if (publishProgress.value?.phase === "complete") filter.value = "all";
  publishProgress.value = null;
  modal.value = null;
  screen.value = "verification";
}
async function skipVerification() {
  if (await action(t("working"), api.skipNip05)) screen.value = "listings";
}
async function continueReview() {
  if (state.value && nip05Linked(state.value, state.value.profile?.nip05 ?? "")) screen.value = "listings";
  else await skipVerification();
}
async function checkDomain(identifier: string) {
  await action(t("loading"), () => api.checkNip05(identifier));
  clock.value = Date.now() / 1000;
}
async function publishDomain(identifier: string) {
  await action(t("signing"), () => api.publishNip05(identifier));
}
async function exportDomain(identifier: string) {
  if (busy.value) return;
  busy.value = t("working");
  error.value = "";
  notice.value = "";
  try {
    if (await api.exportNip05(identifier)) notice.value = "nostr.json";
  } catch (cause) {
    error.value = String(cause);
  } finally {
    busy.value = "";
  }
}
function selectingPicture(selecting: boolean) {
  busy.value = selecting ? t("working") : "";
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
  if (!batchReady.value || busy.value || publishing.value || state.value?.identity.locked || !state.value?.termsAccepted) return;
  const approved = approvals.value.map((a) => ({ ...a }));
  const batchId = crypto.randomUUID();
  publicationHasDemo.value = batchHasDemo.value;
  publishProgress.value = {
    batchId, phase: "preparing", total: approved.length, processed: 0,
    accepted: 0, pendingImages: 0, failed: 0, rejected: 0, held: 0,
    notAttempted: approved.length, currentTitle: null, message: "",
    outcomes: approved.map((approval) => ({
      id: approval.id, title: state.value?.changes.find((c) => c.id === approval.id)?.title ?? "",
      status: "not-attempted", eventId: null, error: null,
    })),
  };
  publishing.value = true;
  busy.value = t("signing");
  error.value = "";
  notice.value = "";
  modal.value = null;
  try {
    try {
      const stop = await api.onPublishProgress((progress) => {
        if (!disposed && publishing.value && publishProgress.value?.batchId === batchId && progress.batchId === batchId) {
          publishProgress.value = progress;
        }
      });
      if (disposed) { stop(); return; }
      stopPublishEvents = stop;
    } catch { /* The command result remains authoritative if live events are unavailable. */ }
    if (disposed) return;
    const result = await api.publish(approved, batchId);
    if (disposed) return;
    if (result.state) apply(result.state);
    publishProgress.value = result.summary;
  } catch (cause) {
    if (disposed) return;
    publishProgress.value = { ...publishProgress.value!, phase: "failed", currentTitle: null, message: String(cause) };
    try { apply(await api.state()); } catch { /* Keep the batch summary if recovery fails. */ }
  } finally {
    publishing.value = false;
    busy.value = "";
    await clearPublishEvents();
  }
}
function publishAll() {
  if (busy.value || !readyChanges.value.length) return;
  approvals.value = readyChanges.value.map((change) => ({ id: change.id, revision: change.revision }));
  void publish();
}
async function clearPublishEvents() {
  const stop = stopPublishEvents;
  stopPublishEvents = undefined;
  try { await stop?.(); } catch { /* A closed WebView must not hide a completed batch. */ }
}
async function retryBatch(ids: string[]) {
  if (busy.value || !publishProgress.value || state.value?.identity.locked) return;
  const summary = publishProgress.value;
  const eligible = summary.outcomes.filter((outcome) => outcome.eventId !== null
    && ["failed", "pending-images", "not-attempted"].includes(outcome.status) && ids.includes(outcome.id));
  if (!eligible.length) return;
  const succeeded = await action(t("working"), () => api.retry(eligible.map((outcome) => outcome.id)));
  if (disposed) return;
  const outcomes = summary.outcomes.map((outcome) => {
    if (!eligible.some((item) => item.id === outcome.id)) return outcome;
    const delivery = state.value?.deliveries.find((item) => item.id === outcome.id);
    return delivery && ["accepted", "failed", "pending-images", "rejected"].includes(delivery.status)
      ? { ...outcome, status: delivery.status as typeof outcome.status, error: delivery.error }
      : outcome;
  });
  const count = (status: typeof outcomes[number]["status"]) => outcomes.filter((outcome) => outcome.status === status).length;
  publishProgress.value = {
    ...summary, outcomes, accepted: count("accepted"), pendingImages: count("pending-images"),
    failed: count("failed"), rejected: count("rejected"), held: count("held"), notAttempted: count("not-attempted"),
    processed: outcomes.filter((outcome) => !["held", "not-attempted"].includes(outcome.status)).length,
    phase: succeeded && outcomes.every((outcome) => ["accepted", "demo"].includes(outcome.status)) ? "complete" : "failed",
    message: succeeded ? "" : error.value,
  };
}
function closePublication() {
  if (busy.value || publishing.value) return;
  const completed = publishProgress.value?.phase === "complete";
  publishProgress.value = null;
  if (completed) filter.value = "all";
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
async function applyImportContext(updates: { id: string; revision: string; listing: Listing }[]) {
  if (busy.value || !updates.length || state.value?.identity.locked) return;
  busy.value = t("completingImportContext");
  error.value = "";
  notice.value = "";
  let saved = 0;
  try {
    for (const update of updates) {
      if (!state.value?.changes.some((change) => change.id === update.id && change.revision === update.revision)) {
        error.value = t("importContextChanged");
        break;
      }
      apply(await api.edit(update.listing));
      saved++;
    }
  } catch (reason) {
    error.value = String(reason);
    try { apply(await api.state()); } catch { /* Preserve completed private edits. */ }
  } finally {
    if (saved) notice.value = t("importContextSaved", { n: saved });
    busy.value = "";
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
  profileRejection.value = null;
  pictureAttachment.value = null;
  modal.value = "profile";
}
async function saveProfile() {
  const previous = new Set(state.value?.deliveries.map((d) => d.id));
  const success = await action(t("signing"), () =>
      api.saveProfile({ ...profile.value }, false, pictureAttachment.value?.id ?? null),
    );
  reconcilePicture(previous);
  if (success) {
    const rejection = state.value?.deliveries.find(
      (d) => d.kind === "profile" && d.status === "rejected" && !previous.has(d.id),
    );
    profileRejection.value = rejection?.id ?? null;
    if (pendingProfiles.value.length || rejection) return;
    pictureAttachment.value = null;
    modal.value = null;
  }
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
    if (publishProgress.value) closePublication();
    else if (editing.value) editing.value = null;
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
        "cancelled-images": "cancelledImages",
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
}, { immediate: true });
watch([screen, step], async () => {
  await nextTick();
  if (modalOpen.value) return;
  if (screen.value === "onboarding" && step.value === 2) return;
  const heading = document.querySelector<HTMLElement>("main h1, main h2");
  heading?.setAttribute("tabindex", "-1");
  heading?.focus({ preventScroll: true });
});
onMounted(async () => {
  document.addEventListener("keydown", keyboard);
  clockTimer = setInterval(() => { clock.value = Date.now() / 1000; }, 30000);
  if (!desktop) return;
  await action(t("working"), api.state);
  if (!state.value) return;
  if (!languageEdited.value) {
    language.value = state.value.languageChosen ? state.value.settings.language : suggestLanguage();
  }
  settings.value = { ...state.value.settings };
  if (state.value.profile) profile.value = { ...state.value.profile };
  sourceUrl.value = state.value.profile?.website ?? "";
  if (state.value.onboarded) screen.value = "listings";
  else if (state.value.identity.publicKey) {
    screen.value = "onboarding";
    step.value = state.value.termsAccepted && pendingProfiles.value.length ? 3 : 2;
  }
});
onUnmounted(() => {
  disposed = true;
  clearInterval(clockTimer);
  activeScanId.value = null;
  void clearScanEvents();
  void clearPublishEvents();
  document.removeEventListener("keydown", keyboard);
  document.body.style.overflow = "";
});
</script>

<template>
  <div class="client">
    <header class="topbar" :inert="modalOpen">
      <button
        class="wordmark"
        :disabled="!!busy"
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
          v-if="screen !== 'splash'"
          v-model="language"
          @change="languageEdited = true"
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

      <div v-if="screen !== 'splash'" class="journey-page journey-progress">
        <WorkflowSteps
          :language="language"
          :setup="screen === 'onboarding'"
          :current="screen === 'onboarding' ? step : screen === 'connect' ? 1 : screen === 'verification' ? 4 : 2"
          :verification-skipped="verificationSkipped"
        />
      </div>

      <section v-if="screen === 'splash'" class="welcome-screen">
        <div class="welcome-copy">
          <div class="eyebrow">SCREEN ESTATE</div>
          <h1>{{ j("welcomeTitle") }}</h1>
          <p class="lead">{{ j("welcomeBody") }}</p>
          <label class="welcome-language">
            {{ j("chooseLanguage") }}
            <select v-model="language" :disabled="!!busy" :aria-label="t('language')" @change="languageEdited = true">
              <option value="en">English</option>
              <option value="nl">Nederlands</option>
              <option value="fr">Français</option>
              <option value="de">Deutsch</option>
            </select>
          </label>
          <div class="welcome-actions"><button
            class="button primary large"
            :disabled="!desktop || !!busy"
            @click="start"
          >
            {{ t("continue") }}<Icon name="arrow" :size="18" />
          </button>
          <div class="privacy-line">
            <Icon name="lock" :size="14" />{{ t("privateByDesign") }}
          </div></div>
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
      </section>

      <section v-else-if="screen === 'onboarding'" class="onboarding">
        <div class="setup-utilities">
          <p><Icon name="lock" :size="14" />{{ t("privateByDesign") }}</p>
          <button class="text-button" :disabled="!!busy" @click="openSettings">
            {{ t("settings") }}
          </button>
        </div>
        <div class="wizard-card account-card" :class="{ 'guided-account-card': step === 2 }">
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
          <template v-if="step === 1">
            <header class="account-heading">
              <span class="account-heading-icon"><Icon name="lock" :size="22" /></span>
              <div><h2>{{ t("identityTitle") }}</h2><p>{{ t("identityBody") }}</p></div>
            </header>
            <div class="account-body">
            <div class="segmented" role="group" :aria-label="t('identity')">
              <button
                :class="{ active: !loginMode }"
                :aria-pressed="!loginMode"
                @click="loginMode = false"
              >
                {{ t("accountNew") }}</button
              ><button :class="{ active: loginMode }" :aria-pressed="loginMode" @click="loginMode = true">
                {{ t("accountExisting") }}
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
              <div class="identity-choice-copy">
                <h3>{{ t("identityChoiceTitle") }}</h3>
                <p>{{ t("identityChoiceHelp") }}</p>
              </div>
              <button
                class="button primary"
                :disabled="!desktop || !!busy"
                @click="create"
              >
                {{ t("createAccount") }}<Icon name="arrow" :size="17" />
              </button>
            </div>
            </div>
          </template>
          <template v-else-if="step === 2">
            <ProfileSetup v-model="profile" v-model:attachment="pictureAttachment"
              :language="language" :disabled="!!busy" :upload-destination="state?.settings.blossomUrl"
              @selecting="selectingPicture" @back="step = 1" @complete="step = 3" />
          </template>
          <template v-else>
            <header class="account-heading">
              <span class="account-heading-icon"><Icon name="check" :size="22" /></span>
              <div><h2>{{ t("keyTitle") }}</h2><p>{{ t("keyBody") }}</p></div>
            </header>
            <div class="account-body">
            <div class="key-export">
              <Icon name="lock" :size="24" />
              <div>
                <strong>{{ t("keyBackup") }}</strong>
                <code>{{ state?.identity.npub }}</code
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
            <div v-if="profileProblems.length" class="inline-warning" role="status">
              <p>{{ t(pendingProfiles.length ? "pendingProfileHelp" : "rejectedProfileHelp") }}</p>
              <p v-for="delivery in profileProblems" :key="delivery.id">
                {{ delivery.title }}: {{ delivery.error }}
                <template v-if="delivery.status === 'pending-images'">
                  <span>{{ t("stopImageHelp") }}</span>
                  <button class="text-button" :disabled="!!busy || state?.identity.locked"
                    @click="stopProfileUpload(delivery.id)">{{ t("stopImageUpload") }}</button>
                </template>
              </p>
              <button
                v-if="pendingProfiles.length"
                class="button secondary"
                :disabled="!!busy || state?.identity.locked"
                @click="retry(pendingProfiles.map((d) => d.id))"
              >
                {{ t("retryProfile") }}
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
                  pendingProfiles.length > 0 ||
                  state?.identity.locked
                "
                @click="finish"
              >
                {{ t("finishOnboarding") }}<Icon name="arrow" :size="16" />
              </button></div>
            </div>
          </template>
        </div>
      </section>

      <section v-else-if="screen === 'connect'" class="connect-card">
        <div class="import-heading">
          <h2>{{ t("connectTitle") }}</h2>
          <span class="account-info-label"><Icon name="search" :size="14" />{{ t("previewOnly") }}</span>
        </div>
        <p class="section-description">{{ t("connectBody") }}</p>
        <form @submit.prevent="scan">
          <label
            >{{ t("scanWebsite")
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
          @click="loadExisting"
        >
          {{ t("skip") }}
        </button>
      </section>

      <section v-else-if="screen === 'verification' && state" class="verification-card">
        <Nip05Setup :state="state" :language="language" :busy="!!busy" :website="sourceUrl"
          @check="checkDomain" @publish="publishDomain" @export="exportDomain"
          @skip="skipVerification" @close="continueReview" @retry="retry" @cancel="stopProfileUpload" />
      </section>

      <section v-else class="portfolio">
        <button v-if="state?.nip05.setup !== 'not-started'" class="verification-badge" :disabled="!!busy" @click="openVerification">
          <Icon name="link" :size="14" />NIP-05: {{ verificationStatus }}
        </button>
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
        <section v-if="state?.changes.length" class="publication-overview" aria-labelledby="publication-ready-title">
          <div class="publication-overview-copy">
            <p class="eyebrow">{{ p('eyebrow') }}</p>
            <h2 id="publication-ready-title">{{ p('readyTitle') }}</h2>
            <p>{{ p(hasDemoChanges ? 'demoReadyBody' : 'readyBody') }}</p>
            <div class="publication-readiness" role="status">
              <span><Icon name="check" :size="15" />{{ p('readyCount', { count: readyChanges.length }) }}</span>
              <span v-if="blockedChanges.length" class="publication-attention">{{ p('attentionCount', { count: blockedChanges.length }) }}</span>
            </div>
            <p v-if="state.scan && !state.scan.complete" class="publication-scan-warning">{{ p('scanIncomplete') }}</p>
            <p class="publication-scope">{{ p('scopeNote') }}</p>
            <p v-if="hasDemoChanges" class="publication-scope publication-demo-note">{{ p('demoNote') }}</p>
            <p v-if="aiAssistedCount" class="publication-scan-warning">{{ t('aiReviewNote', { n: aiAssistedCount }) }}</p>
            <p class="publication-target">{{ t('listingRelay') }}: <code>{{ state.settings.relayUrl }}</code></p>
            <ImportContext :language="language" :changes="state.changes" :busy="!!busy || state.identity.locked" @apply="applyImportContext" />
            <details v-if="blockedChanges.length" class="publication-blockers">
              <summary>{{ p('attentionCount', { count: blockedChanges.length }) }}</summary>
              <p v-for="change in blockedChanges" :key="change.id"><strong>{{ change.title }}</strong><span>{{ change.publicationBlocker ? p('publicationBlocker') : change.issues.join(' · ') || t('needsDetails') }}</span></p>
            </details>
          </div>
          <div class="publication-overview-actions">
            <button v-if="state.identity.locked" class="button secondary" :disabled="!!busy" @click="action(t('working'), api.unlock)">{{ t('unlock') }}</button>
            <button class="button" :class="selected.length ? 'secondary' : 'primary'"
              :disabled="!readyChanges.length || !!busy || state.identity.locked || !state.termsAccepted" @click="publishAll">
              {{ p(blockedChanges.length ? 'publishReady' : 'publishAll', { count: readyChanges.length }) }}<Icon name="arrow" :size="17" />
            </button>
          </div>
        </section>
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
        <div v-if="state?.changes.length" class="approval-bar">
          <div>
            <strong class="selected-count">{{ t("selectionCount", { n: selected.length }) }}</strong>
            <span class="selection-readiness">{{ t("readyCount", { n: selectedReady }) }} · {{ t("needsDetailsCount", { n: selected.length - selectedReady }) }}</span>
            <button class="text-button" :disabled="!!busy || (!selected.length && !visibleChanges.length)" @click="selectAll">
              {{ t(selected.length ? "clearSelection" : "selectAll") }}
            </button>
            <p v-if="hiddenSelected" class="hidden-selection">{{ t("selectedHidden", { n: hiddenSelected }) }}</p>
            <p>{{ t("extraSafe") }}</p>
          </div>
          <button class="button primary" :disabled="!selectedChanges.length || !!busy" @click="previewBatch">
            {{ t("reviewSelected", { n: selected.length }) }}<Icon name="arrow" :size="16" />
          </button>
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
              <CoverPhoto
                :source="listing.images[0]"
                :preview="state?.previews[listing.id]"
                :title="listing.title"
                :language="language"
                :loading="coversLoading.includes(listing.id) || coverRequests.has(listing.id)"
                 @request="requestCover(listing.id)"
                 @failed="failedCover(listing.id)"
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
              <button
                v-if="listing.images[0] && !state?.previews[listing.id] && attemptedCovers.has(listing.id) && !coversLoading.includes(listing.id) && !coverRequests.has(listing.id)"
                class="text-button"
                :aria-label="`${t('retry')}: ${t('coverPhoto')}`"
                :disabled="!!busy"
                @click="retryCover(listing.id)"
              >{{ t("retry") }}</button>
              <p v-if="state?.previewErrors[listing.id]" class="preview-failure" role="status">{{ state.previewErrors[listing.id] }}</p>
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
              <details v-if="aiEvidence(listing).length" class="ai-evidence">
                <summary>{{ t('aiEvidenceTitle') }}</summary>
                <p v-for="(evidence, index) in aiEvidence(listing)" :key="index">{{ evidence }}</p>
              </details>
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
                    !publishable(changeMap.get(listing.id)!)
                      ? 'attention'
                      : changeMap.get(listing.id)!.kind,
                  ]"
                  >{{
                    t(
                      !publishable(changeMap.get(listing.id)!)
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
            <button
              v-if="delivery.kind === 'profile' && delivery.status === 'pending-images'"
              class="text-button" :disabled="!!busy || state.identity.locked"
              @click="stopProfileUpload(delivery.id)"
            >{{ t("stopImageUpload") }}</button>
          </div>
          <p class="form-help">{{ t("relayAcceptance") }}</p>
        </section>
      </section>
    </main>
    <footer :inert="modalOpen">
      <span>{{ t("appTag") }}</span
      ><span>SCREEN ESTATE <b>0.3.4</b></span>
    </footer>

    <div v-if="modalOpen" class="modal-backdrop" @click.self="closeModal">
      <section
        class="modal"
        :class="{
          'editor-modal': editing,
          'batch-modal': modal === 'batch',
          'scan-modal': scanRunning,
          'profile-modal': modal === 'profile',
          'import-modal': modal === 'scan' || scanRunning,
          'publish-modal': !!publishProgress,
        }"
        role="dialog"
        aria-modal="true"
        aria-labelledby="dialog-title"
        tabindex="-1"
      >
        <WorkflowSteps
          v-if="!publishProgress && (editing || modal === 'batch' || modal === 'scan' || scanRunning)"
          :language="language"
          :current="editing ? 2 : modal === 'batch' ? 3 : 1"
          :verification-skipped="verificationSkipped"
        />
        <PublishActivity v-if="publishProgress" :language="language" :progress="publishProgress"
          :running="publishing" :busy="!!busy" :includes-demo="publicationHasDemo"
          :offer-verification="state?.nip05.setup === 'not-started'"
          @close="closePublication" @retry="retryBatch" @verify="openVerification" />
        <ScanActivity
          v-else-if="scanRunning"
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
              <h2 id="dialog-title">{{ t("scanTitle") }}</h2>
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
                >{{ t("scanWebsite")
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
            <p class="section-description">{{ batchHasDemo ? p('demoBatchBody') : t("batchBody") }}</p>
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
                <span v-if="change.demo" class="badge">{{ p('demo') }}</span>
              </h3>
              <section v-if="change.kind === 'new'" class="new-listing-preview">
                <CoverPhoto
                  :source="change.draft.images[0]"
                  :preview="state?.previews[change.listingId]"
                  :title="change.draft.title"
                  :language="language"
                  :loading="coversLoading.includes(change.listingId) || coverRequests.has(change.listingId)"
                  @request="requestCover(change.listingId)"
                  @failed="failedCover(change.listingId)"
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
              </section>
              <div v-if="state?.previewErrors[change.listingId]" class="preview-failure" role="status">
                <p>{{ state.previewErrors[change.listingId] }}</p>
                <button class="text-button" :disabled="!!busy || coversLoading.includes(change.listingId)" @click="retryCover(change.listingId)">{{ t('retry') }}</button>
              </div>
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
              <p v-if="change.publicationBlocker" class="inline-warning">{{ p('publicationBlocker') }}</p>
              <details v-if="aiEvidence(change.draft).length" class="ai-evidence">
                <summary>{{ t('aiEvidenceTitle') }}</summary>
                <p v-for="(evidence, index) in aiEvidence(change.draft)" :key="index">{{ evidence }}</p>
              </details>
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
            <p class="form-help" :class="{ 'batch-demo-note': batchHasDemo }">{{ batchHasDemo ? p('demoNote') : t("deliveryNote") }}</p>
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
            <UpdateCheck :language="language" />
            <LocalAiSettings :language="language" :disabled="!!busy" />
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
              <h2 id="dialog-title">{{ t("profileTitle") }}</h2>
              <button
                class="close-button"
                :aria-label="t('close')"
                @click="closeModal"
              >
                &times;
              </button>
            </div>
            <p class="section-description">{{ t("profileBody") }}</p>
            <p v-if="error" class="inline-warning" role="alert">{{ error }}</p>
            <p v-if="notice" class="notice" role="status">{{ notice }}</p>
            <div v-if="profileProblems.length" class="inline-warning" role="status">
              <p>{{ t(pendingProfiles.length ? "pendingProfileHelp" : "rejectedProfileHelp") }}</p>
              <p v-for="delivery in profileProblems" :key="delivery.id">
                {{ delivery.error }}
                <template v-if="delivery.status === 'pending-images'">
                  <span>{{ t("stopImageHelp") }}</span>
                  <button class="text-button" :disabled="!!busy || state?.identity.locked"
                    @click="stopProfileUpload(delivery.id)">{{ t("stopImageUpload") }}</button>
                </template>
              </p>
              <button
                v-if="pendingProfiles.length"
                class="button secondary"
                :disabled="!!busy || state?.identity.locked"
                @click="retry(pendingProfiles.map((d) => d.id))"
              >{{ t("retryProfile") }}</button>
            </div>
            <form @submit.prevent="saveProfile">
              <ProfileFields v-model="profile" v-model:attachment="pictureAttachment"
                :language="language" :disabled="!!busy" :upload-destination="state?.settings.blossomUrl"
                @selecting="selectingPicture" />
              <button type="button" class="verification-badge" :disabled="!!busy" @click="openVerification">
                NIP-05: {{ verificationStatus }}
              </button>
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
                  :disabled="!!busy || state?.identity.locked || pendingProfiles.length > 0"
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
