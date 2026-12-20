import type { Language } from "./types";

const en = {
  welcomeTitle: "Welcome!",
  welcomeBody:
    "Choose your language to get started with ScreenEstate.",
  chooseLanguage: "Choose your language",
  domainIdentity: "Domain identity",
  optional: "Optional",
  skipped: "Skipped",
  workflowCount: "Step {n} of {total}",
  setupHelp1: "Create a brokerage identity or use the Nostr key you already own.",
  setupHelp2: "Add the public brokerage details you want others to see.",
  setupHelp3: "Save your key, review the terms, then approve your public profile.",
  workflowHelp1: "Load listings from your website or Nostr to get started.",
  workflowHelp2:
    "Optionally link your Nostr identity to your domain. You can skip this and continue.",
  workflowHelp3: "Select listings and review their details before publishing.",
  workflowHelp4: "Check the selected changes, then approve and publish.",
};

export type JourneyKey = keyof typeof en;

const messages: Record<Language, Record<JourneyKey, string>> = {
  en,
  nl: {
    welcomeTitle: "Welkom!",
    welcomeBody:
      "Kies je taal om met ScreenEstate aan de slag te gaan.",
    chooseLanguage: "Kies je taal",
    domainIdentity: "Domeinidentiteit",
    optional: "Optioneel",
    skipped: "Overgeslagen",
    workflowCount: "Stap {n} van {total}",
    setupHelp1: "Maak een kantooridentiteit aan of gebruik je bestaande Nostr-sleutel.",
    setupHelp2: "Voeg de openbare kantoorgegevens toe die je met anderen wilt delen.",
    setupHelp3: "Bewaar je sleutel, lees de voorwaarden en keur je openbare profiel goed.",
    workflowHelp1: "Laad aanbod van je website of Nostr om te beginnen.",
    workflowHelp2:
      "Koppel desgewenst je Nostr-identiteit aan je domein. Je kunt dit overslaan en doorgaan.",
    workflowHelp3: "Selecteer aanbod en controleer de gegevens voordat je publiceert.",
    workflowHelp4: "Controleer de geselecteerde wijzigingen, keur ze goed en publiceer.",
  },
  fr: {
    welcomeTitle: "Bienvenue !",
    welcomeBody:
      "Choisissez votre langue pour commencer avec ScreenEstate.",
    chooseLanguage: "Choisissez votre langue",
    domainIdentity: "Identité de domaine",
    optional: "Facultatif",
    skipped: "Ignoré",
    workflowCount: "Étape {n} sur {total}",
    setupHelp1: "Créez une identité pour votre agence ou utilisez votre clé Nostr existante.",
    setupHelp2: "Ajoutez les coordonnées publiques de votre agence que vous souhaitez partager.",
    setupHelp3: "Sauvegardez votre clé, lisez les conditions et approuvez votre profil public.",
    workflowHelp1: "Chargez les annonces de votre site ou de Nostr pour commencer.",
    workflowHelp2:
      "Associez votre identité Nostr à votre domaine si vous le souhaitez. Vous pouvez ignorer cette étape et continuer.",
    workflowHelp3: "Sélectionnez les annonces et vérifiez leurs détails avant de publier.",
    workflowHelp4: "Vérifiez les changements sélectionnés, puis approuvez et publiez.",
  },
  de: {
    welcomeTitle: "Willkommen!",
    welcomeBody:
      "Wähle deine Sprache, um mit ScreenEstate zu beginnen.",
    chooseLanguage: "Wähle deine Sprache",
    domainIdentity: "Domain-Identität",
    optional: "Optional",
    skipped: "Übersprungen",
    workflowCount: "Schritt {n} von {total}",
    setupHelp1: "Erstelle eine Makleridentität oder verwende deinen vorhandenen Nostr-Schlüssel.",
    setupHelp2: "Ergänze die öffentlichen Maklerdaten, die du mit anderen teilen möchtest.",
    setupHelp3: "Sichere deinen Schlüssel, lies die Bedingungen und genehmige dein öffentliches Profil.",
    workflowHelp1: "Lade Angebote von deiner Website oder Nostr, um zu beginnen.",
    workflowHelp2:
      "Verknüpfe deine Nostr-Identität auf Wunsch mit deiner Domain. Du kannst diesen Schritt überspringen und fortfahren.",
    workflowHelp3: "Wähle Angebote aus und prüfe ihre Angaben vor der Veröffentlichung.",
    workflowHelp4: "Prüfe die ausgewählten Änderungen, genehmige sie und veröffentliche.",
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
