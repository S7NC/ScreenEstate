export type Language = "nl" | "fr" | "en" | "de";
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
  issues: string[];
}
export interface Delivery {
  id: string;
  title: string;
  status: "accepted" | "pending-images" | "failed" | "rejected";
  error: string | null;
  eventId: string | null;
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
  complete: boolean | null;
  message: string;
  lastError: string | null;
}
export interface AppState {
  identity: {
    publicKey: string | null;
    npub: string | null;
    locked: boolean;
    keyExported: boolean;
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
}
export const defaultSettings = (): Settings => ({
  relayUrl: "wss://relay.vastgoed.net",
  profileRelayUrl: "wss://relay.damus.io",
  blossomUrl: "https://blossom.vastgoed.net",
  language: "nl",
});
