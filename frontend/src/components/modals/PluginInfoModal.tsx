import { ConfirmModal, showModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { pluginOrigin } from '../../sources/sources';
import { PluginInfo, getOrigins } from '../../store';
import { PanelError } from '../DeckyState';
import { PanelErrorLine } from '../settings/pages/plugin_list/PluginListLabel';
import PluginFacts from './PluginFacts';
import PluginLogModal from './PluginLogModal';
import WhatsNew from './WhatsNew';

// "Information" of an installed plugin: what the install window says, without a question.
interface PluginInfoModalProps {
  name: string;
  panelError?: PanelError;
  closeModal?(): void;
}

const PluginInfoModal: FC<PluginInfoModalProps> = ({ name, panelError, closeModal }) => {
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
      closeModal={closeModal}
      onOK={() => showModal(<PluginLogModal name={name} />)}
      onCancel={closeModal}
      strTitle={info?.version ? `${name} ${info.version}` : name}
      strOKButtonText={t('PluginLog.button')}
      strCancelButtonText={t('PluginFacts.close')}
    >
      {panelError && (
        <>
          <PanelErrorLine error={panelError} />
          <pre dir="ltr" style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere', fontSize: '0.7rem' }}>
            {panelError.text}
          </pre>
        </>
      )}
      {info ? <PluginFacts info={info} /> : info === null ? t('PluginFacts.error.broken') : t('PluginFacts.checking')}
      {info?.version && <WhatsNew name={name} to={info.version} />}
    </ConfirmModal>
  );
};

export default PluginInfoModal;
