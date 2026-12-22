// Syntax checks only, matching ProfileSetup's HTTPS restrictions. Native code
// remains responsible for DNS resolution and destination-address checks.
export function validImportUrl(value: string): boolean {
  if (!/^https:\/\//i.test(value) || new TextEncoder().encode(value).length > 2048
    || /[\s\u0000-\u001f\u007f-\u009f\\#]/.test(value)) return false;
  const authority = value.slice(8).split(/[/?]/, 1)[0];
  if (!authority || authority.includes("@")) return false;
  try {
    const url = new URL(value);
    const host = url.hostname;
    return url.protocol === "https:" && (!url.port || url.port === "443")
      && !url.username && !url.password && !url.hash
      && host.length <= 253 && host.includes(".")
      && host.split(".").every((label) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))
      && !/^\d+\.\d+\.\d+\.\d+$/.test(host)
      && !/(?:^|\.)(?:localhost|local|internal|invalid|test|example|onion|home|arpa)$/.test(host);
  } catch {
    return false;
  }
}
