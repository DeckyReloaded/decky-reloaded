import { useEffect, useState } from 'react';

import { wantsMore } from '../../sources/sources';
import { InstallCheck, checkInstall } from '../../store';
import { useSetting } from '../../utils/hooks/useSetting';
import { askAboutMore } from './MoreModal';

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

  // Root, and everything an update wants that the installed version did not, has its own question.
  // Null: the user cancelled; else the places of the plugins to leave out.
  const agree = async (): Promise<number[] | null> => {
    const good = (checks ?? []).flatMap((check, i) => (check.error ? [] : [{ check, i }]));
    const asking = good.flatMap(({ check, i }) => {
      const more = wantsMore(check);
      return more ? [{ name: check.name, isNew: !check.installed, more, i }] : [];
    });
    const answer = asking.length > 0 ? await askAboutMore(asking, asking.length < good.length) : 'yes';
    if (answer === 'cancel') return null;
    if (anyOutside) setAccepted(true);
    return answer === 'skip' ? asking.map(({ i }) => i) : [];
  };

  const refused = !!checks && checks.every((c) => c.error);
  return { checks, outside, wait, agree, refused };
}
