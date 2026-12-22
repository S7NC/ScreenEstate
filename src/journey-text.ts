import type { Language } from "./types";

const en = {
  welcomeTitle: "Welcome!",
  welcomeBody:
    "Choose your language to get started with ScreenEstate.",
  chooseLanguage: "Choose your language",
  signature: "Signed by you",
  domainIdentity: "Domain identity",
  optional: "Optional",
  skipped: "Skipped",
  workflowCount: "Step {n} of {total}",
  setupHelp1: "Add the public brokerage details you want others to see.",
  setupHelp2: "Save your identity key, review the terms, then approve your public profile.",
  workflowHelp1: "Load listings from your website or Nostr to get started.",
  workflowHelp2:
    "Review the imported listings, then publish all ready changes or choose individual listings.",
  workflowHelp3: "Approve the exact changes and follow their publication progress.",
  workflowHelp4: "Optionally link your identity to your domain after publishing. You can do this later.",
};

export type JourneyKey = keyof typeof en;

const messages: Record<Language, Record<JourneyKey, string>> = {
  en,
  nl: {
    welcomeTitle: "Welkom!",
    welcomeBody:
      "Kies je taal om met ScreenEstate aan de slag te gaan.",
    chooseLanguage: "Kies je taal",
    signature: "Door jou ondertekend",
    domainIdentity: "Domeinidentiteit",
    optional: "Optioneel",
    skipped: "Overgeslagen",
    workflowCount: "Stap {n} van {total}",
    setupHelp1: "Voeg de openbare kantoorgegevens toe die je met anderen wilt delen.",
    setupHelp2: "Bewaar je identiteitssleutel, lees de voorwaarden en keur je openbare profiel goed.",
    workflowHelp1: "Laad aanbod van je website of Nostr om te beginnen.",
    workflowHelp2:
      "Controleer het aanbod en publiceer alle publiceerklare wijzigingen of kies afzonderlijke zoekertjes.",
    workflowHelp3: "Keur de exacte wijzigingen goed en volg de publicatie.",
    workflowHelp4: "Koppel na publicatie desgewenst je identiteit aan je domein. Dit kan ook later.",
  },
  fr: {
    welcomeTitle: "Bienvenue !",
    welcomeBody:
      "Choisissez votre langue pour commencer avec ScreenEstate.",
    chooseLanguage: "Choisissez votre langue",
    signature: "Signé par vous",
    domainIdentity: "Identité de domaine",
    optional: "Facultatif",
    skipped: "Ignoré",
    workflowCount: "Étape {n} sur {total}",
    setupHelp1: "Ajoutez les coordonnées publiques de votre agence que vous souhaitez partager.",
    setupHelp2: "Sauvegardez votre clé d’identité, lisez les conditions et approuvez votre profil public.",
    workflowHelp1: "Chargez les annonces de votre site ou de Nostr pour commencer.",
    workflowHelp2:
      "Vérifiez les annonces, puis publiez toutes les modifications prêtes ou choisissez des annonces individuelles.",
    workflowHelp3: "Approuvez les modifications exactes et suivez leur publication.",
    workflowHelp4: "Associez votre identité à votre domaine après publication si vous le souhaitez. Vous pouvez le faire plus tard.",
  },
  de: {
    welcomeTitle: "Willkommen!",
    welcomeBody:
      "Wähle deine Sprache, um mit ScreenEstate zu beginnen.",
    chooseLanguage: "Wähle deine Sprache",
    signature: "Von dir signiert",
    domainIdentity: "Domain-Identität",
    optional: "Optional",
    skipped: "Übersprungen",
    workflowCount: "Schritt {n} von {total}",
    setupHelp1: "Ergänze die öffentlichen Maklerdaten, die du mit anderen teilen möchtest.",
    setupHelp2: "Sichere deinen Identitätsschlüssel, lies die Bedingungen und genehmige dein öffentliches Profil.",
    workflowHelp1: "Lade Angebote von deiner Website oder Nostr, um zu beginnen.",
    workflowHelp2:
      "Prüfe die Angebote und veröffentliche alle bereiten Änderungen oder wähle einzelne Angebote aus.",
    workflowHelp3: "Genehmige die genauen Änderungen und verfolge ihre Veröffentlichung.",
    workflowHelp4: "Verknüpfe deine Identität nach der Veröffentlichung optional mit deiner Domain. Das geht auch später.",
  },
};

export function journeyText(
  key: JourneyKey,
  language: Language,
  values: Record<string, string | number> = {},
): string {
  return messages[language][key].replace(/\{(\w+)\}/g, (placeholder, name: string) =>
    values[name] === undefined ? placeholder : String(values[name]),
  );
}
