import { ConfirmModal, Spinner } from '@decky/ui';
import { FC, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaExclamationCircle } from 'react-icons/fa';

import { disablePlugin } from '../../plugin';

interface PluginDisableModalProps {
  /** One after the other; one that fails does not stop the others. */
  names: string[];
  title: string;
  buttonText: string;
  description: string;
  closeModal?(): void;
}

const PluginDisableModal: FC<PluginDisableModalProps> = ({ names, title, buttonText, description, closeModal }) => {
  const [disabling, setDisabling] = useState<boolean>(false);
  const { t } = useTranslation();
  return (
    <ConfirmModal
      closeModal={closeModal}
      onOK={async () => {
        setDisabling(true);
        for (const name of names) {
          try {
            await disablePlugin(name);
          } catch (e) {
            DeckyPluginLoader.toaster.toast({
              title: t('PluginLoader.plugin_disable.error', { name }),
              body: e instanceof Error ? e.message : `${e}`,
              icon: <FaExclamationCircle />,
            });
          }
        }
        closeModal?.();
      }}
      bOKDisabled={disabling}
      bCancelDisabled={disabling}
      strTitle={
        <div style={{ display: 'flex', flexDirection: 'row', alignItems: 'center', width: '100%' }}>
          {title}
          {disabling && <Spinner width="24px" height="24px" style={{ marginLeft: 'auto' }} />}
        </div>
      }
      strOKButtonText={buttonText}
    >
      {description}
    </ConfirmModal>
  );
};

export default PluginDisableModal;
