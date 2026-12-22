export type Language = "nl" | "fr" | "en" | "de";
export interface UpdateCheck {
  current_version: string;
  latest_version: string | null;
  release_url: string | null;
  update_available: boolean;
}
export interface Settings {
  relayUrl: string;
  profileRelayUrl: string;
  blossomUrl: string;
  language: Language;
}
export interface Profile {
  name: string;
  businessName: string;
  website: string;
  phone: string;
  picture: string | null;
  nip05?: string | null;
}
export interface PictureAttachment {
  id: string;
  name: string;
  preview: string;
}
export interface Nip05State {
  setup: "not-started" | "skipped" | "configured";
  identifier: string | null;
  checkedAt: number | null;
  status: "unchecked" | "match" | "mismatch" | "unavailable" | "invalid" | "stale";
  message: string | null;
}
export interface Nip05Document {
  identifier: string;
  url: string;
  json: string;
}
export interface Price {
  amount: string;
  currency: string;
  frequency: string | null;
}
export interface Listing {
  id: string;
  eventId: string | null;
  reference: string | null;
  title: string;
  summary?: string | null;
  status?: string | null;
  description: string;
  location: string;
  price: Price | null;
  images: string[];
  facts: Record<string, string | string[]>;
  language: string;
  sourceUrl: string | null;
  updatedAt: number | null;
  warnings: string[];
}
export interface Change {
  id: string;
  listingId: string;
  title: string;
  kind: "new" | "update";
  fields: { field: string; before: string; after: string }[];
  draft: Listing;
  revision: string;
  canPublish: boolean;
  demo?: boolean;
  publicationBlocker?: "pending-delivery" | null;
  issues: string[];
}
export interface Delivery {
  id: string;
  kind: "profile" | "listing";
  title: string;
  status: "accepted" | "pending-images" | "failed" | "rejected" | "cancelled-images";
  error: string | null;
  eventId: string | null;
}
export type PublishStatus = "accepted" | "demo" | "pending-images" | "failed" | "rejected" | "held" | "not-attempted";
export interface PublishProgress {
  batchId: string;
  phase: "preparing" | "publishing" | "complete" | "failed";
  total: number;
  processed: number;
  accepted: number;
  pendingImages: number;
  failed: number;
  rejected: number;
  held: number;
  notAttempted: number;
  currentTitle: string | null;
  message: string;
  outcomes: {
    id: string;
    title: string;
    status: PublishStatus;
    eventId: string | null;
    error: string | null;
  }[];
}
export interface PublishResponse {
  state: AppState | null;
  summary: PublishProgress;
}
export interface ScanReport {
  pagesDiscovered: number;
  pagesScanned: number;
  listingPages: number;
  complete: boolean;
  errors: { url: string; message: string }[];
}
export interface ScanProgress {
  scanId: string;
  phase:
    | "robots"
    | "sitemap"
    | "page"
    | "interpreting"
    | "matching"
    | "thumbnails"
    | "complete"
    | "failed";
  currentUrl: string | null;
  sitemapsRead: number;
  pagesDiscovered: number;
  pagesScanned: number;
  listingPages: number;
  uniqueListings: number;
  errors: number;
  thumbnailsProcessed: number;
  thumbnailsTotal: number;
  interpreted: number;
  interpretationTotal: number;
  complete: boolean | null;
  message: string;
  lastError: string | null;
}
export interface IdentityReveal {
  publicKey: string;
  npub: string;
  nsec: string;
  recoveryPhrase: string | null;
}
export interface AppState {
  languageChosen: boolean;
  nip05: Nip05State;
  identity: {
    publicKey: string | null;
    npub: string | null;
    locked: boolean;
    keyExported: boolean;
    creationPending?: boolean;
  };
  profile: Profile | null;
  settings: Settings;
  termsAccepted: boolean;
  onboarded: boolean;
  listings: Listing[];
  scan: ScanReport | null;
  changes: Change[];
  deliveries: Delivery[];
  previews: Record<string, string>;
  previewErrors: Record<string, string>;
}
export const defaultSettings = (): Settings => ({
  relayUrl: "wss://relay.vastgoed.net",
  profileRelayUrl: "wss://relay.damus.io",
  blossomUrl: "https://blossom.vastgoed.net",
  language: "nl",
});
