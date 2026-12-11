import { useEffect, useState } from 'react';

import { InstallCheck, checkInstall } from '../../store';
import { useSetting } from '../../utils/hooks/useSetting';
import { confirmRoot } from './RootModal';

// The files of a waiting install request, looked into by the core, and what the user still has to agree to.
// `versions`: what was asked for; "dev" is the user's own file or address.
export function useInstallCheck(requestId: string, versions: string[], closeModal?: () => void) {
  const [checks, setChecks] = useState<InstallCheck[] | null>(null);
  const [accepted, setAccepted] = useSetting<boolean>('developer.warn.third_party', false);
  const [seconds, setSeconds] = useState(5);

  useEffect(() => {
    let open = true;
    checkInstall(requestId)
      .then((found) => {
        if (!open) return;
        if (found) setChecks(found);
        else closeModal?.(); // answered elsewhere: some plugins confirm their own update
      })
      .catch((e) => {
        console.error('Could not look into the files', e);
        const error = { code: 'broken', text: String(e), reason: null };
        if (open) setChecks(versions.map((version) => ({ name: '', version, error })));
      });
    return () => {
      open = false;
    };
  }, [requestId]);

  const outside = (i: number) => {
    const check = checks?.[i];
    return !!check && !check.error && !check.source && (versions[i] === 'dev' || !check.installed);
  };
  const anyOutside = !!checks?.some((_, i) => outside(i));

  // The first time, the warning about a file from nowhere stays a moment
  const wait = anyOutside && !accepted ? seconds : 0;
  useEffect(() => {
    if (wait <= 0) return;
    const timer = setTimeout(() => setSeconds(wait - 1), 1000);
    return () => clearTimeout(timer);
  }, [wait]);

  // Root has its own question, but not for an update of a plugin that has it already
  const agree = async () => {
    const root = (checks ?? []).flatMap((c) => (!c.error && c.root && !c.installed?.root ? [c.name] : []));
    if (root.length > 0 && !(await confirmRoot(root))) return false;
    if (anyOutside) setAccepted(true);
    return true;
  };

  const refused = !!checks && checks.every((c) => c.error);
  return { checks, outside, wait, agree, refused };
}
