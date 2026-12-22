import registry from "./publication-registry.json";
import { translate, type Message } from "./i18n";
import type { Language, Listing } from "./types";

export interface Field {
  readonly key: string;
  readonly label: string;
  readonly group: string;
  readonly type: string;
  readonly inputControl?: string;
  readonly options?: readonly string[];
  readonly categories?: readonly string[];
  readonly transaction?: string;
  readonly jurisdictions?: readonly string[];
  readonly appliesWhen?: {
    readonly field: string;
    readonly op: string;
    readonly value?: string | readonly string[];
  };
  readonly repeat?: boolean;
  readonly requiredByProfile: boolean;
  readonly minimum?: string;
  readonly maximum?: string;
  readonly unit?: string;
}

// Metadata identifies the upstream registry, not the bytes of this projection.
export const publicationRegistry = registry;
export const publicationFields: readonly Field[] = registry.fields;
export const publicationGroups = [
  ...new Set(publicationFields.map((f) => f.group)),
];

// English source captions remain the fallback for the full, extensible catalogue.
// Editor-specific captions are kept here rather than adding a second i18n system.
const editorMessages: Record<
  string,
  readonly [string, string, string, string]
> = {
  context: [
    "Property context",
    "Vastgoedcontext",
    "Type de bien",
    "Immobilienkontext",
  ],
  summary: ["Summary", "Samenvatting", "Résumé", "Zusammenfassung"],
  unanswered: ["Unknown", "Onbekend", "Inconnu", "Unbekannt"],
  draftHelp: [
    "Unspecified property details remain unknown and need not be completed to publish. Save a draft at any time; nothing is published here.",
    "Niet-ingevulde vastgoedgegevens blijven onbekend en hoeven niet te worden aangevuld om te publiceren. Je kunt altijd een concept opslaan; hier wordt niets gepubliceerd.",
    "Les caractéristiques non renseignées restent inconnues et ne doivent pas être complétées pour publier. Enregistrez un brouillon à tout moment ; rien n'est publié ici.",
    "Nicht angegebene Immobiliendaten bleiben unbekannt und müssen zur Veröffentlichung nicht ergänzt werden. Entwürfe können jederzeit gespeichert werden; hier wird nichts veröffentlicht.",
  ],
  optionalHelp: [
    "Add only what you know. Unspecified details remain unknown, not no, and are not saved as facts. Changing context retains hidden values.",
    "Vul alleen in wat je weet. Niet-ingevulde gegevens blijven onbekend, niet nee, en worden niet als feiten opgeslagen. Verborgen waarden blijven bij contextwijzigingen bewaard.",
    "Ajoutez uniquement ce que vous savez. Les données non renseignées restent inconnues, ne signifient pas une réponse négative et ne sont pas enregistrées comme faits. Les valeurs masquées sont conservées.",
    "Ergänze nur Bekanntes. Nicht angegebene Daten bleiben unbekannt, nicht nein, und werden nicht als Fakten gespeichert. Ausgeblendete Werte bleiben bei Kontextwechseln erhalten.",
  ],
  essentials: [
    "Property essentials",
    "Belangrijkste vastgoedgegevens",
    "Caractéristiques principales",
    "Wesentliche Immobilienangaben",
  ],
  essentialsHelp: [
    "Optional details for this property type. Add what you know; unknown details do not prevent publication.",
    "Optionele gegevens voor dit vastgoedtype. Vul in wat je weet; onbekende gegevens verhinderen publicatie niet.",
    "Caractéristiques facultatives pour ce type de bien. Renseignez ce que vous savez ; les données inconnues n'empêchent pas la publication.",
    "Optionale Angaben für diesen Immobilientyp. Ergänze Bekanntes; unbekannte Angaben verhindern die Veröffentlichung nicht.",
  ],
  price_mode: [
    "Price display",
    "Prijsweergave",
    "Affichage du prix",
    "Preisanzeige",
  ],
  fixed: ["Show price", "Prijs tonen", "Afficher le prix", "Preis anzeigen"],
  from: ["From", "Vanaf", "À partir de", "Ab"],
  "offers-from": [
    "Offers from",
    "Bieden vanaf",
    "Offres à partir de",
    "Gebote ab",
  ],
  auction: ["Auction", "Veiling", "Vente aux enchères", "Auktion"],
  priceHelp: [
    "Choosing price on request clears the amount, currency, rental period and area rates. Switching back restores them during this session.",
    "Prijs op aanvraag wist bedrag, valuta, huurperiode en oppervlakteprijzen. Terugschakelen herstelt ze tijdens deze sessie.",
    "Le prix sur demande efface le montant, la devise, la période et les tarifs de surface. Revenir en arrière les restaure pendant cette session.",
    "Preis auf Anfrage löscht Betrag, Währung, Mietzeitraum und Flächenpreise. Beim Zurückwechseln werden sie in dieser Sitzung wiederhergestellt.",
  ],
  retainedPrice: [
    "Imported pricing is preserved. Review the retained amounts or rental period before publishing.",
    "Geïmporteerde prijsgegevens blijven bewaard. Controleer bedragen en huurperiode voor publicatie.",
    "Les prix importés sont conservés. Vérifiez les montants et la période avant publication.",
    "Importierte Preisangaben bleiben erhalten. Prüfe Beträge und Mietzeitraum vor der Veröffentlichung.",
  ],
  frequency: [
    "Rental period",
    "Huurperiode",
    "Période de location",
    "Mietzeitraum",
  ],
  minimum_lease_months: [
    "Minimum lease duration (months)",
    "Minimale huurduur (maanden)",
    "Durée minimale de location (mois)",
    "Mindestmietdauer (Monate)",
  ],
  deposit: [
    "Rental deposit (listing currency)",
    "Huurwaarborg (advertentievaluta)",
    "Dépôt de garantie (devise de l’annonce)",
    "Mietkaution (Angebotswährung)",
  ],
  service_charges: [
    "Service charges (listing currency)",
    "Servicekosten (advertentievaluta)",
    "Charges locatives (devise de l’annonce)",
    "Nebenkosten (Angebotswährung)",
  ],
  floor: [
    "Floor number (ground = 0; basements negative)",
    "Verdieping (begane grond = 0; kelders negatief)",
    "Étage (rez-de-chaussée = 0 ; sous-sols négatifs)",
    "Etage (Erdgeschoss = 0; Keller negativ)",
  ],
  jurisdiction: ["Region", "Regio", "Région", "Region"],
  BE: ["Belgium", "België", "Belgique", "Belgien"],
  NL: ["Netherlands", "Nederland", "Pays-Bas", "Niederlande"],
  "BE-VLG": ["Flanders", "Vlaanderen", "Flandre", "Flandern"],
  "BE-BRU": ["Brussels", "Brussel", "Bruxelles", "Brüssel"],
  "BE-WAL": ["Wallonia", "Wallonië", "Wallonie", "Wallonien"],
  subtype: ["Property type", "Vastgoedtype", "Type de bien", "Immobilientyp"],
  customSubtype: [
    "Custom property type",
    "Eigen vastgoedtype",
    "Type de bien personnalisé",
    "Eigener Immobilientyp",
  ],
  subtypeHelp: [
    "Choose a category to see property types, or leave the type unknown.",
    "Kies een categorie om vastgoedtypes te zien, of laat het type onbekend.",
    "Choisissez une catégorie pour voir les types de biens, ou laissez le type inconnu.",
    "Wähle eine Kategorie, um Immobilientypen zu sehen, oder lass den Typ unbekannt.",
  ],
  other: ["Other", "Anders", "Autre", "Andere"],
  subtypeReview: [
    "This type belongs to another category. The previous value is preserved until you choose a new type.",
    "Dit type hoort bij een andere categorie. De vorige waarde blijft bewaard totdat je een nieuw type kiest.",
    "Ce type appartient à une autre catégorie. La valeur précédente est conservée jusqu'à votre nouveau choix.",
    "Dieser Typ gehört zu einer anderen Kategorie. Der bisherige Wert bleibt bis zur neuen Auswahl erhalten.",
  ],
  availability: [
    "Availability",
    "Beschikbaarheid",
    "Disponibilité",
    "Verfügbarkeit",
  ],
  available: ["Available", "Beschikbaar", "Disponible", "Verfügbar"],
  "under-offer": ["Under offer", "Onder bod", "Sous offre", "Unter Angebot"],
  reserved: ["Reserved", "Gereserveerd", "Réservé", "Reserviert"],
  sold: ["Sold", "Verkocht", "Vendu", "Verkauft"],
  let: ["Let", "Verhuurd", "Loué", "Vermietet"],
  withdrawn: ["Withdrawn", "Ingetrokken", "Retiré", "Zurückgezogen"],
  availabilityReview: [
    "Review conflicting or unknown availability values before changing them.",
    "Controleer tegenstrijdige of onbekende beschikbaarheid voordat je die wijzigt.",
    "Vérifiez les disponibilités contradictoires ou inconnues avant modification.",
    "Prüfe widersprüchliche oder unbekannte Verfügbarkeit vor einer Änderung.",
  ],
  publicationLanguage: [
    "Publication language",
    "Publicatietaal",
    "Langue de publication",
    "Veröffentlichungssprache",
  ],
  customLanguage: [
    "Custom publication language (BCP 47)",
    "Eigen publicatietaal (BCP 47)",
    "Langue personnalisée (BCP 47)",
    "Eigene Veröffentlichungssprache (BCP 47)",
  ],
  languageHelp: [
    "The language of the listing, not the language of this page. Other languages and regional variants use BCP 47, for example es-AR.",
    "De taal van de advertentie, niet van deze pagina. Gebruik BCP 47 voor andere talen en regiovarianten, bijvoorbeeld es-AR.",
    "La langue de l'annonce, pas de cette page. Utilisez BCP 47 pour les autres langues et variantes régionales, par exemple es-AR.",
    "Die Sprache des Angebots, nicht dieser Seite. Andere Sprachen und regionale Varianten verwenden BCP 47, zum Beispiel es-AR.",
  ],
  has_building: [
    "Does the property include a building?",
    "Omvat het vastgoed een gebouw?",
    "Le bien comprend-il un bâtiment ?",
    "Umfasst die Immobilie ein Gebäude?",
  ],
  locationHelp: [
    "Only enter address and coordinates you are entitled to publish. No address or map precision is inferred.",
    "Vul alleen adres en coördinaten in die je mag publiceren. Adres en kaartnauwkeurigheid worden niet afgeleid.",
    "Ne renseignez que les adresses et coordonnées que vous pouvez publier. Aucune adresse ni précision n'est déduite.",
    "Gib nur Adressen und Koordinaten ein, die du veröffentlichen darfst. Adresse und Kartengenauigkeit werden nicht abgeleitet.",
  ],
  repeatHelp: [
    "One distinct value per line.",
    "Eén unieke waarde per regel.",
    "Une valeur distincte par ligne.",
    "Ein unterschiedlicher Wert pro Zeile.",
  ],
  photos: ["photos", "foto's", "photos", "Fotos"],
  Identity: [
    "Availability and reference",
    "Beschikbaarheid en referentie",
    "Disponibilité et référence",
    "Verfügbarkeit und Referenz",
  ],
  Location: [
    "Address and map location",
    "Adres en kaartlocatie",
    "Adresse et localisation",
    "Adresse und Kartenposition",
  ],
  Price: [
    "Additional pricing details",
    "Aanvullende prijsgegevens",
    "Détails supplémentaires du prix",
    "Weitere Preisangaben",
  ],
  Rental: [
    "Rental terms",
    "Huurvoorwaarden",
    "Conditions de location",
    "Mietbedingungen",
  ],
  Areas: [
    "Sizes and areas",
    "Maten en oppervlakten",
    "Dimensions et surfaces",
    "Maße und Flächen",
  ],
  Residential: [
    "Rooms and living spaces",
    "Kamers en woonruimten",
    "Pièces et espaces de vie",
    "Zimmer und Wohnräume",
  ],
  Building: [
    "Building and construction",
    "Gebouw en constructie",
    "Bâtiment et construction",
    "Gebäude und Bauweise",
  ],
  Amenities: [
    "Features and amenities",
    "Kenmerken en voorzieningen",
    "Équipements et prestations",
    "Ausstattung und Einrichtungen",
  ],
  Energy: [
    "Energy and sustainability",
    "Energie en duurzaamheid",
    "Énergie et durabilité",
    "Energie und Nachhaltigkeit",
  ],
  Business: [
    "Business facilities",
    "Bedrijfsvoorzieningen",
    "Installations professionnelles",
    "Gewerbliche Einrichtungen",
  ],
  Industrial: [
    "Industrial facilities",
    "Industriële voorzieningen",
    "Installations industrielles",
    "Industrieanlagen",
  ],
  "Regional disclosures": [
    "Local disclosures",
    "Regionale informatie",
    "Informations locales",
    "Regionale Angaben",
  ],
  Planning: [
    "Planning and permitted use",
    "Ruimtelijke ordening en toegelaten gebruik",
    "Urbanisme et usage autorisé",
    "Planung und zulässige Nutzung",
  ],
  Plot: [
    "Plot details",
    "Perceelgegevens",
    "Détails du terrain",
    "Grundstücksangaben",
  ],
  Media: [
    "Documents and media",
    "Documenten en media",
    "Documents et médias",
    "Dokumente und Medien",
  ],
  Contact: [
    "Contact and publisher",
    "Contact en uitgever",
    "Contact et annonceur",
    "Kontakt und Anbieter",
  ],
  Association: [
    "Owners' association",
    "Vereniging van eigenaars",
    "Copropriété",
    "Eigentümergemeinschaft",
  ],
  Ownership: [
    "Ownership and leasehold",
    "Eigendom en erfpacht",
    "Propriété et emphytéose",
    "Eigentum und Erbbaurecht",
  ],
  Parking: [
    "Parking facilities",
    "Parkeervoorzieningen",
    "Stationnement",
    "Parkmöglichkeiten",
  ],
  Development: [
    "Development and completion",
    "Ontwikkeling en oplevering",
    "Projet et achèvement",
    "Entwicklung und Fertigstellung",
  ],
  condition: ["Condition", "Staat", "État", "Zustand"],
  street: ["Street", "Straat", "Rue", "Straße"],
  house_number: ["House number", "Huisnummer", "Numéro", "Hausnummer"],
  unit: [
    "Apartment or unit number",
    "Appartement- of eenheidsnummer",
    "Numéro d’appartement ou d’unité",
    "Wohnungs- oder Einheitsnummer",
  ],
  postal_code: ["Postal code", "Postcode", "Code postal", "Postleitzahl"],
  municipality: [
    "Town or city",
    "Gemeente of stad",
    "Commune ou ville",
    "Ort oder Stadt",
  ],
};

const languageIndex: Record<Language, number> = { en: 0, nl: 1, fr: 2, de: 3 };
export function editorText(key: string, language: Language): string {
  return editorMessages[key]?.[languageIndex[language]] ?? key;
}

const aliases: Record<string, Message> = {
  living_area: "livingArea",
  plot_area: "plotArea",
  bedrooms: "bedrooms",
  bathrooms: "bathrooms",
  construction_year: "constructionYear",
  energy_label: "energyLabel",
  energy_score: "energyScore",
  energy_reference: "energyReference",
  reference: "reference",
  country: "country",
  category: "category",
  transaction: "transaction",
  title: "title",
  description: "description",
  location: "location",
  images: "images",
  amount: "amount",
  price: "price",
  currency: "currency",
};

export function fieldLabel(key: string, language: Language): string {
  const core: Record<string, string> = {
    status: "availability",
    language: "publicationLanguage",
    "price.amount": "amount",
    "price.currency": "currency",
    "price.frequency": "frequency",
  };
  if (Object.hasOwn(core, key)) return fieldLabel(core[key]!, language);
  if (editorMessages[key]) return editorText(key, language);
  if (aliases[key]) return translate(language, aliases[key]);
  const factKey = key.replace(/^facts\./, "");
  if (factKey !== key) return fieldLabel(factKey, language);
  return publicationFields.find((f) => f.key === key)?.label ?? humanize(key);
}

function humanize(value: string) {
  const text = value.replace(/[-_]/g, " ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function optionLabel(value: string, language: Language): string {
  if (editorMessages[value]) return editorText(value, language);
  const known: Record<string, Message> = {
    true: "yes",
    false: "no",
    sale: "sale",
    rent: "rent",
    land: "land",
    residential: "residential",
    commercial: "commercial",
    industrial: "industrial",
    "on-request": "onRequest",
    hour: "hour",
    day: "day",
    week: "week",
    month: "month",
    year: "year",
  };
  const friendly: Record<string, string> = {
    "garage-box": "Enclosed garage",
    "indoor-space": "Indoor parking space",
    "outdoor-space": "Outdoor parking space",
    "cold-storage": "Refrigerated storage",
    agricultural: "Agricultural land",
    practice: "Professional practice",
    care: "Care facility",
  };
  return known[value]
    ? translate(language, known[value])
    : (friendly[value] ?? humanize(value));
}

export function factValue(listing: Listing, key: string): string {
  const value = listing.facts[key];
  return Array.isArray(value) ? value.join("\n") : (value ?? "");
}

/** Same applicability policy as the web encoder: undecided facts are not exemptions. */
export function applicableFields(listing: Listing): Field[] {
  const value = (key: string) => factValue(listing, key);
  return publicationFields.filter((field) => {
    if (
      field.categories &&
      value("category") &&
      !field.categories.includes(value("category"))
    )
      return false;
    if (
      field.transaction &&
      value("transaction") &&
      field.transaction !== value("transaction")
    )
      return false;
    if (
      field.jurisdictions &&
      value("jurisdiction") &&
      !field.jurisdictions.includes(value("jurisdiction"))
    )
      return false;
    const condition = field.appliesWhen;
    if (!condition || !value(condition.field)) return true;
    return condition.op === "eq"
      ? value(condition.field) === condition.value
      : condition.op === "in" && Array.isArray(condition.value)
        ? condition.value.includes(value(condition.field))
        : true;
  });
}

/** Presentation is stricter than applicability; it never changes the stored facts. */
export function presentedFields(listing: Listing): Field[] {
  if (
    !registry.subtypeCatalogue.categories.some(
      (c) => c.category === factValue(listing, "category"),
    )
  )
    return [];
  return applicableFields(listing).filter(
    (field) =>
      (!field.transaction || !!factValue(listing, "transaction")) &&
      (!field.jurisdictions || !!factValue(listing, "jurisdiction")) &&
      (!field.appliesWhen || !!factValue(listing, field.appliesWhen.field)),
  );
}

export function subtypeChoices(category: string): readonly string[] {
  return (
    registry.subtypeCatalogue.categories.find((c) => c.category === category)
      ?.subtypes ?? []
  );
}

// Recommendations copied from web presentation policy, not additional requirements.
export function essentialFields(listing: Listing): Field[] {
  const category = factValue(listing, "category"),
    subtype = factValue(listing, "subtype");
  const parking = [
    "garage-box",
    "indoor-space",
    "outdoor-space",
    "parking-building",
  ].includes(subtype);
  const keys = new Set(
    category === "land"
      ? parking
        ? [
            "usable_area",
            "parking_spaces",
            "parking_width",
            "parking_length",
            "parking_clearance",
            "parking_access",
          ]
        : ["plot_area", "frontage", "road_access", "utilities", "zoning"]
      : category === "residential"
        ? [
            "living_area",
            "bedrooms",
            "bathrooms",
            "condition",
            ...(["house", "villa"].includes(subtype) ? ["plot_area"] : []),
            ...([
              "apartment",
              "studio",
              "penthouse",
              "duplex",
              "service-flat",
            ].includes(subtype)
              ? ["floor", "lift"]
              : []),
          ]
        : category === "commercial"
          ? [
              "lettable_area",
              "usable_area",
              "frontage",
              "parking_spaces",
              "occupancy",
              "condition",
            ]
          : category === "industrial"
            ? [
                "warehouse_area",
                "office_area",
                "clear_height",
                "floor_load",
                "overhead_doors",
                "power_capacity",
                ...(subtype === "cold-storage"
                  ? ["temperature_min", "temperature_max"]
                  : []),
              ]
            : [],
  );
  if (factValue(listing, "transaction") === "rent")
    [
      "deposit",
      "minimum_lease_months",
      "service_charges",
      "charges_frequency",
      "furnishing",
    ].forEach((key) => keys.add(key));
  return presentedFields(listing).filter((field) => keys.has(field.key));
}

export const availabilityStatuses: Readonly<Record<string, string>> = {
  available: "active",
  "under-offer": "active",
  reserved: "active",
  sold: "sold",
  let: "rented",
  withdrawn: "withdrawn",
};

export function availabilityValue(listing: Listing): string {
  const detailed = factValue(listing, "availability");
  if (detailed)
    return availabilityStatuses[detailed] === listing.status ? detailed : "";
  const fallback: Record<string, string> = {
    active: "available",
    sold: "sold",
    rented: "let",
    withdrawn: "withdrawn",
  };
  return listing.status && Object.hasOwn(fallback, listing.status)
    ? fallback[listing.status]!
    : "";
}

export function fieldIssues(
  key: string,
  issues: readonly string[],
  language: Language,
): string[] {
  const names = [
    key,
    humanize(key),
    fieldLabel(key, language),
    fieldLabel(key, "en"),
  ];
  if (key === "amount") names.push("price", "total price");
  if (key === "price_mode") names.push("on-request", "price mode");
  if (key === "frequency") names.push("recurrence");
  if (key === "images") names.push("gallery", "image");
  if (key === "availability") names.push("status");
  if (key === "publicationLanguage") names.push("language", "BCP 47");
  return issues.filter((issue) =>
    names.some((name) => {
      const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      return new RegExp(`(^|[^a-z0-9_])${escaped}($|[^a-z0-9_])`, "i").test(
        issue,
      );
    }),
  );
}
