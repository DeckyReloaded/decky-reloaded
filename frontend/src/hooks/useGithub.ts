import { useEffect, useState } from 'react';

/** The optional connection to GitHub, as the core tells it (docs/design/github.md). The token never comes here. */
export interface Github {
  connected: boolean;
  login: string | null;
  /** Questions in an hour and those left; `reset`: Unix seconds */
  limit: { limit: number; left: number; reset: number } | null;
  code: { code: string; seconds: number } | null;
  failure: 'expired' | 'denied' | 'failed' | null;
}

/** `null` until it is known. */
export function useGithub(): Github | null {
  const [github, setGithub] = useState<Github | null>(null);

  useEffect(() => {
    DeckyBackend.addEventListener('drl/github', setGithub);
    DeckyBackend.call<[], Github>('drl/github')
      .then(setGithub)
      .catch((e) => console.error('Could not read the connection to GitHub', e));
    return () => DeckyBackend.removeEventListener('drl/github', setGithub);
  }, []);

  return github;
}
