import { InstallType } from './plugin';
import { requestMultiplePluginInstalls } from './store';
import { getSetting, setSetting } from './utils/settings';

// A backup in one file: docs/design/backup.md.

export interface BackupSummary {
  made: string;
  plugins: { name: string; version: string | null; installed: boolean; can_install: boolean }[];
}

interface Missing {
  name: string;
  version: string | null;
  artifact: string | null;
  sha256: string | null;
  source: unknown;
}

/** "drl-backup-2026-12-12 01.02.03.json" or the time in one → "2026-12-12 01:02:03". */
export const backupTime = (name: string) =>
  name
    .replace(/^.*drl-backup-/, '')
    .replace(/\.json$/, '')
    .replace(/(\d\d)\.(\d\d)\.(\d\d)$/, '$1:$2:$3');

/** After the start that restored a backup: says so, and offers the plugins it had that are not here in one install window.
 * `byHand`: those with nowhere to install them from. */
export async function installRestored(restored: (byHand: string[]) => void) {
  const missing = await getSetting<Missing[] | null>('drl_restore_missing', null);
  if (!Array.isArray(missing)) return; // empty: restored, and nothing is missing
  await setSetting('drl_restore_missing', null); // once
  const known = missing.filter((plugin) => typeof plugin.artifact === 'string');
  const unknown = missing.filter((plugin) => typeof plugin.artifact !== 'string').map((plugin) => plugin.name);
  restored(unknown);
  if (known.length === 0) return;
  await requestMultiplePluginInstalls(
    known.map((plugin) => ({
      plugin: plugin.name,
      installType: InstallType.INSTALL,
      selectedVer: {
        name: plugin.version ?? 'dev',
        hash: plugin.sha256 ?? '',
        artifact: plugin.artifact,
        source: typeof plugin.source === 'string' ? plugin.source : undefined,
      },
    })),
  );
}
