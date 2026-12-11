import { ConfirmModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaExclamationTriangle } from 'react-icons/fa';

import { FactLine, WARNING } from './PluginFacts';

interface WarnThirdPartyProps {
  name: string;
  seconds: number;
  onOK(): void;
  closeModal?(): void;
}

/** Before a source of the user's own is added. */
const WarnThirdParty: FC<WarnThirdPartyProps> = ({ name, seconds, onOK, closeModal }) => {
  const { t } = useTranslation();
  const [wait, setWait] = useState(seconds);

  useEffect(() => {
    if (wait <= 0) return;
    const timer = setTimeout(() => setWait(wait - 1), 1000);
    return () => clearTimeout(timer);
  }, [wait]);

  return (
    <ConfirmModal
      bOKDisabled={wait > 0}
      closeModal={closeModal}
      onOK={onOK}
      strTitle={t('WarnThirdParty.title_repo', { name })}
      strOKButtonText={
        wait > 0 ? t('WarnThirdParty.button_processing', { timer: wait }) : t('WarnThirdParty.button_idle')
      }
      strCancelButtonText={t('PluginFacts.cancel')}
    >
      <FactLine icon={<FaExclamationTriangle />} color={WARNING}>
        {t('WarnThirdParty.desc_repo')}
      </FactLine>
    </ConfirmModal>
  );
};

export default WarnThirdParty;
