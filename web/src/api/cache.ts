import type { WorkbenchSnapshot } from './types';

const STORAGE_PREFIX = 'skilldeck:workbench:v2:';

export function workbenchCacheKey(scope: 'global' | 'project', projectId: string | null): string {
  return scope === 'project' && projectId
    ? `${STORAGE_PREFIX}project:${projectId}`
    : `${STORAGE_PREFIX}global`;
}

export function loadCachedWorkbench(
  scope: 'global' | 'project',
  projectId: string | null,
): WorkbenchSnapshot | null {
  try {
    const raw = localStorage.getItem(workbenchCacheKey(scope, projectId));
    if (!raw) return null;
    const parsed = JSON.parse(raw) as WorkbenchSnapshot;
    if (
      !parsed ||
      !parsed.matrix ||
      !parsed.health ||
      !parsed.adopt_scan ||
      !parsed.plugins ||
      !Array.isArray(parsed.quarantine) ||
      !Array.isArray(parsed.projects) ||
      !Array.isArray(parsed.profiles) ||
      !Array.isArray(parsed.groups)
    ) {
      return null;
    }
    return { ...parsed, from_cache: true };
  } catch {
    return null;
  }
}

export function saveCachedWorkbench(snapshot: WorkbenchSnapshot): void {
  try {
    localStorage.setItem(
      workbenchCacheKey(snapshot.scope, snapshot.project_id),
      JSON.stringify(snapshot),
    );
  } catch {
    // Ignore storage quota / private mode restrictions
  }
}

/**
 * Formats an elapsed interval from an RFC 3339 timestamp using Intl.DurationFormat
 * (and Temporal.Instant when supported natively), falling back gracefully.
 */
export function formatElapsedSince(isoTimestamp: string | null, nowMs = Date.now()): string {
  if (!isoTimestamp) return 'not cached yet';
  let diffSec = 0;
  try {
    const temporalApi = (globalThis as { Temporal?: { Instant?: { from: (s: string) => { epochMilliseconds: number } } } }).Temporal;
    const thenMs = temporalApi?.Instant
      ? temporalApi.Instant.from(isoTimestamp).epochMilliseconds
      : Date.parse(isoTimestamp);
    if (!Number.isFinite(thenMs)) return 'unknown';
    diffSec = Math.max(0, Math.floor((nowMs - thenMs) / 1000));
  } catch {
    return 'unknown';
  }

  if (diffSec < 5) return 'just now';

  const hours = Math.floor(diffSec / 3600);
  const minutes = Math.floor((diffSec % 3600) / 60);
  const seconds = diffSec % 60;

  const parts: Record<string, number> =
    hours > 0
      ? { hours, minutes }
      : minutes > 0
        ? { minutes }
        : { seconds };

  try {
    const IntlWithDuration = Intl as unknown as {
      DurationFormat?: new (
        locale?: string,
        opts?: { style?: 'long' | 'short' | 'narrow' | 'digital' },
      ) => { format: (d: Record<string, number>) => string };
    };
    if (IntlWithDuration.DurationFormat) {
      const formatted = new IntlWithDuration.DurationFormat(undefined, {
        style: 'narrow',
      }).format(parts);
      return `${formatted} ago`;
    }
  } catch {
    // Fallback below
  }

  if (hours > 0) return minutes > 0 ? `${hours}h ${minutes}m ago` : `${hours}h ago`;
  if (minutes > 0) return `${minutes}m ago`;
  return `${seconds}s ago`;
}
