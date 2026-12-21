// Shared helpers of the product catalog.

export function rating(stars: number[]): number {
  return Math.round((stars.reduce((a, b) => a + b, 0) / stars.length) * 10) / 10 || 0;
}

/** A name in a fixed-width column of the price list. */
export function column(name: string, width: number): string {
  return name.padEnd(width, ".").slice(0, width);
}

export function tags(raw: string): string[] {
  return [...new Set(raw.split(",").map((t) => t.trim()).filter(Boolean))].sort();
}

/** Prices typed by shop staff, such as "12,50". */
export function price(raw: string): number | null {
  const n = Number(raw.replace(",", "."));
  return Number.isNaN(n) ? null : n;
}

export function link(path: string, params: [string, string | null][]): string {
  const query = params
    .filter(([, value]) => value)
    .map(([key, value]) => `${encodeURIComponent(key)}=${encodeURIComponent(value!)}`)
    .join("&");
  return query ? `${path}?${query}` : path;
}

export function stockLabel(count: number | null): string {
  return count == null ? "unknown" : count > 99 ? "99+" : String(count);
}

export function versionParts(version: string): number[] {
  return version.split(".").map((p) => parseInt(p, 10) || 0);
}
