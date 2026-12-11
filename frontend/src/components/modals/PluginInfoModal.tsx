import { ConfirmModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { pluginOrigin } from '../../sources/sources';
import { PluginInfo, getOrigins } from '../../store';
import PluginFacts from './PluginFacts';

// "Information" of an installed plugin: what the install window says, without a question.
const PluginInfoModal: FC<{ name: string; closeModal?(): void }> = ({ name, closeModal }) => {
  const [info, setInfo] = useState<PluginInfo | null>();
  const { t } = useTranslation();

  useEffect(() => {
    Promise.all([
      DeckyBackend.call<[string], PluginInfo | null>('drl/plugin_info', name),
      getOrigins().catch(() => null),
    ])
      .then(([info, origins]) => setInfo(info && { ...info, ...pluginOrigin(origins, name) }))
      .catch((e) => {
        console.error(`Could not look into ${name}`, e);
        setInfo(null);
      });
  }, [name]);

  return (
    <ConfirmModal
      bAlertDialog
      closeModal={closeModal}
      onOK={closeModal}
      onCancel={closeModal}
      strTitle={info?.version ? `${name} ${info.version}` : name}
      strOKButtonText={t('PluginFacts.close')}
    >
      {info ? <PluginFacts info={info} /> : info === null ? t('PluginFacts.error.broken') : t('PluginFacts.checking')}
    </ConfirmModal>
  );
};

export default PluginInfoModal;
