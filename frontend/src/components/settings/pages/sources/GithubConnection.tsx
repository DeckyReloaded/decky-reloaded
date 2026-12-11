import { DialogButton, Field } from '@decky/ui';
import { FC, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaGithub } from 'react-icons/fa';

import { useGithub } from '../../../../hooks/useGithub';
import { connectGithub } from '../../../modals/GithubConnectModal';

const GithubConnection: FC = () => {
  const { t, i18n } = useTranslation();
  const github = useGithub();
  const [busy, setBusy] = useState(false);
  const [left, setLeft] = useState(false); // forgotten here, but GitHub did not cancel it

  const disconnect = async () => {
    setBusy(true);
    try {
      setLeft(!(await DeckyBackend.call<[], boolean>('drl/github_disconnect')));
    } catch (e) {
      console.error('Could not disconnect from GitHub', e);
    }
    setBusy(false);
  };

  if (!github) return null;
  const { connected, login, limit } = github;
  const counted = limit && limit.reset * 1000 > Date.now();
  return (
    <Field
      icon={<FaGithub style={{ display: 'block' }} />}
      label={
        !connected ? t('Github.not_connected') : login ? t('Github.connected_as', { login }) : t('Github.connected')
      }
      description={
        !connected
          ? t(left ? 'Github.not_cancelled' : 'Github.desc')
          : counted
            ? t('Github.questions_left', {
                left: limit.left,
                limit: limit.limit,
                time: new Date(limit.reset * 1000).toLocaleTimeString(i18n.language, {
                  hour: '2-digit',
                  minute: '2-digit',
                }),
              })
            : t('Github.connected_desc')
      }
    >
      <DialogButton disabled={busy} onClick={connected ? disconnect : connectGithub}>
        {connected ? t('Github.disconnect') : t('Github.connect')}
      </DialogButton>
    </Field>
  );
};

export default GithubConnection;
