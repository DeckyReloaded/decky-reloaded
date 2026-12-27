import { ConfirmModal, Spinner, showModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { Github, useGithub } from '../../hooks/useGithub';
import { useSecondsUntil } from '../settings/pages/plugin_list/usePluginStates';

// https://github.com/login/device, always the same
const QR_SIZE = 29;
const QR =
  'M0 0h7v1h-7zM8 0h1v1h-1zM10 0h1v1h-1zM15 0h6v1h-6zM22 0h7v1h-7zM0 1h1v1h-1zM6 1h1v1h-1zM8 1h2v1h-2zM11 1h2v1h-2zM14 1h2v1h-2zM17 1h1v1h-1zM22 1h1v1h-1zM28 1h1v1h-1zM0 2h1v1h-1zM2 2h3v1h-3zM6 2h1v1h-1zM9 2h2v1h-2zM12 2h4v1h-4zM18 2h1v1h-1zM20 2h1v1h-1zM22 2h1v1h-1zM24 2h3v1h-3zM28 2h1v1h-1zM0 3h1v1h-1zM2 3h3v1h-3zM6 3h1v1h-1zM8 3h1v1h-1zM12 3h1v1h-1zM16 3h2v1h-2zM22 3h1v1h-1zM24 3h3v1h-3zM28 3h1v1h-1zM0 4h1v1h-1zM2 4h3v1h-3zM6 4h1v1h-1zM10 4h4v1h-4zM19 4h1v1h-1zM22 4h1v1h-1zM24 4h3v1h-3zM28 4h1v1h-1zM0 5h1v1h-1zM6 5h1v1h-1zM11 5h1v1h-1zM14 5h1v1h-1zM17 5h4v1h-4zM22 5h1v1h-1zM28 5h1v1h-1zM0 6h7v1h-7zM8 6h1v1h-1zM10 6h1v1h-1zM12 6h1v1h-1zM14 6h1v1h-1zM16 6h1v1h-1zM18 6h1v1h-1zM20 6h1v1h-1zM22 6h7v1h-7zM8 7h1v1h-1zM13 7h2v1h-2zM17 7h1v1h-1zM19 7h1v1h-1zM0 8h1v1h-1zM2 8h2v1h-2zM5 8h3v1h-3zM9 8h2v1h-2zM12 8h3v1h-3zM16 8h2v1h-2zM22 8h1v1h-1zM25 8h1v1h-1zM27 8h2v1h-2zM2 9h3v1h-3zM7 9h6v1h-6zM15 9h6v1h-6zM22 9h3v1h-3zM28 9h1v1h-1zM2 10h1v1h-1zM5 10h2v1h-2zM11 10h1v1h-1zM14 10h2v1h-2zM18 10h1v1h-1zM20 10h2v1h-2zM23 10h1v1h-1zM26 10h2v1h-2zM2 11h1v1h-1zM4 11h1v1h-1zM7 11h1v1h-1zM9 11h1v1h-1zM11 11h1v1h-1zM13 11h3v1h-3zM18 11h5v1h-5zM24 11h1v1h-1zM28 11h1v1h-1zM1 12h2v1h-2zM5 12h3v1h-3zM9 12h1v1h-1zM11 12h1v1h-1zM16 12h2v1h-2zM19 12h1v1h-1zM25 12h2v1h-2zM0 13h1v1h-1zM2 13h4v1h-4zM8 13h3v1h-3zM13 13h1v1h-1zM17 13h1v1h-1zM19 13h1v1h-1zM22 13h1v1h-1zM26 13h3v1h-3zM0 14h3v1h-3zM4 14h1v1h-1zM6 14h2v1h-2zM14 14h1v1h-1zM18 14h3v1h-3zM22 14h1v1h-1zM26 14h3v1h-3zM0 15h2v1h-2zM3 15h1v1h-1zM5 15h1v1h-1zM8 15h2v1h-2zM11 15h1v1h-1zM13 15h1v1h-1zM15 15h1v1h-1zM18 15h7v1h-7zM27 15h1v1h-1zM3 16h1v1h-1zM6 16h1v1h-1zM9 16h1v1h-1zM12 16h1v1h-1zM18 16h3v1h-3zM24 16h2v1h-2zM27 16h1v1h-1zM2 17h1v1h-1zM8 17h1v1h-1zM12 17h2v1h-2zM23 17h1v1h-1zM25 17h3v1h-3zM0 18h1v1h-1zM2 18h3v1h-3zM6 18h1v1h-1zM10 18h3v1h-3zM20 18h1v1h-1zM22 18h3v1h-3zM26 18h1v1h-1zM2 19h1v1h-1zM5 19h1v1h-1zM7 19h1v1h-1zM9 19h1v1h-1zM15 19h4v1h-4zM22 19h3v1h-3zM26 19h1v1h-1zM1 20h1v1h-1zM6 20h4v1h-4zM12 20h2v1h-2zM15 20h4v1h-4zM20 20h7v1h-7zM8 21h1v1h-1zM10 21h1v1h-1zM12 21h4v1h-4zM20 21h1v1h-1zM24 21h5v1h-5zM0 22h7v1h-7zM8 22h2v1h-2zM11 22h3v1h-3zM16 22h1v1h-1zM18 22h3v1h-3zM22 22h1v1h-1zM24 22h2v1h-2zM27 22h1v1h-1zM0 23h1v1h-1zM6 23h1v1h-1zM8 23h2v1h-2zM12 23h1v1h-1zM20 23h1v1h-1zM24 23h2v1h-2zM27 23h1v1h-1zM0 24h1v1h-1zM2 24h3v1h-3zM6 24h1v1h-1zM9 24h2v1h-2zM14 24h2v1h-2zM17 24h1v1h-1zM20 24h5v1h-5zM26 24h1v1h-1zM28 24h1v1h-1zM0 25h1v1h-1zM2 25h3v1h-3zM6 25h1v1h-1zM8 25h1v1h-1zM10 25h7v1h-7zM19 25h1v1h-1zM21 25h1v1h-1zM23 25h3v1h-3zM27 25h1v1h-1zM0 26h1v1h-1zM2 26h3v1h-3zM6 26h1v1h-1zM8 26h2v1h-2zM13 26h1v1h-1zM20 26h1v1h-1zM23 26h1v1h-1zM26 26h1v1h-1zM28 26h1v1h-1zM0 27h1v1h-1zM6 27h1v1h-1zM10 27h2v1h-2zM13 27h2v1h-2zM20 27h2v1h-2zM23 27h1v1h-1zM25 27h1v1h-1zM27 27h1v1h-1zM0 28h7v1h-7zM8 28h1v1h-1zM10 28h1v1h-1zM12 28h3v1h-3zM18 28h5v1h-5zM27 28h1v1h-1z';

const GithubConnectModal: FC<{ closeModal?(): void }> = ({ closeModal }) => {
  const { t } = useTranslation();
  const github = useGithub();
  const [until, setUntil] = useState<number>();
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const seconds = useSecondsUntil(until);

  useEffect(() => {
    setError(null);
    DeckyBackend.call<[], Github>('drl/github_connect').catch((e) => {
      console.error('Could not connect to GitHub', e);
      setError(t('Github.failed'));
    });
  }, [attempt]);

  // however the window is closed, nobody waits for the code any more
  useEffect(() => () => void DeckyBackend.call('drl/github_cancel').catch(() => {}), []);

  const code = github?.code?.code;
  useEffect(() => setUntil(code ? Date.now() + github!.code!.seconds * 1000 : undefined), [code]);

  useEffect(() => {
    if (github?.connected) closeModal?.();
  }, [github?.connected]);

  const failure = error ?? (github?.failure ? t(`Github.${github.failure}`) : null);

  return (
    <ConfirmModal
      closeModal={closeModal}
      onCancel={closeModal}
      {...{ bCloseAfterOK: false }} // Steam's, not in the types: a new code keeps the window open
      onOK={() => (failure ? setAttempt((n) => n + 1) : closeModal?.())}
      bAlertDialog={!failure}
      strTitle={t('Github.connect_title')}
      strOKButtonText={failure ? t('Github.again') : t('Github.cancel')}
      strCancelButtonText={t('Github.cancel')}
    >
      {failure ? (
        <div role="alert">{failure}</div>
      ) : !code ? (
        <Spinner width="32px" height="32px" />
      ) : (
        <div style={{ display: 'flex', alignItems: 'center', gap: '28px' }}>
          <svg
            role="img"
            aria-label="github.com/login/device"
            viewBox={`-4 -4 ${QR_SIZE + 8} ${QR_SIZE + 8}`}
            style={{ width: '170px', height: '170px', flexShrink: 0, background: '#fff', borderRadius: '8px' }}
          >
            <path d={QR} fill="#000" shapeRendering="crispEdges" />
          </svg>
          <div>
            <div>{t('Github.step_open', { address: 'github.com/login/device' })}</div>
            <div>{t('Github.step_code')}</div>
            <div
              style={{
                fontFamily: 'monospace',
                fontSize: '34px',
                lineHeight: 1.6,
                letterSpacing: '3px',
                color: '#fff',
              }}
            >
              {code}
            </div>
            <div style={{ fontSize: '13px', color: '#a7abb3' }}>
              {t('Github.waiting', { minutes: Math.ceil(seconds / 60) })}
            </div>
          </div>
        </div>
      )}
    </ConfirmModal>
  );
};

export const connectGithub = () => showModal(<GithubConnectModal />);
