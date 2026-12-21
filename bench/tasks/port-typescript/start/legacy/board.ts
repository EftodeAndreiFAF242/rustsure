// Leaderboard helpers, used by the web client and the server.

/** Points gained or lost, shown as a whole number. */
export function trend(delta: number): number {
  return Math.round(delta);
}

/** Order of the ids in the exported file. */
export function exportOrder(ids: number[]): number[] {
  return [...ids].sort();
}

export function preview(text: string, max: number): string {
  return text.length <= max ? text : text.slice(0, max - 1) + "…";
}

/** Colour slot of a player. Stored in old exports, so it must never change. */
export function slot(name: string, slots: number): number {
  let h = 0;
  for (let i = 0; i < name.length; i++) {
    h = (h * 31 + name.charCodeAt(i)) | 0;
  }
  return Math.abs(h) % slots;
}

export function totals(events: [string, number][]): [string, number][] {
  const sum: Record<string, number> = {};
  for (const [team, points] of events) {
    sum[team] = (sum[team] ?? 0) + points;
  }
  return Object.entries(sum);
}

export function page(raw: string | undefined): number {
  return parseInt(raw ?? "", 10) || 1;
}

export function displayName(nick: string | null | undefined, name: string): string {
  return nick || name;
}
