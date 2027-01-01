import { DialogButton, Field, showModal } from '@decky/ui';
import { useTranslation } from 'react-i18next';

import PluginLogModal from '../../../modals/PluginLogModal';

export default function LoaderLogField() {
  const { t } = useTranslation();

  return (
    <Field label={t('PluginLog.loader')}>
      <DialogButton onClick={() => showModal(<PluginLogModal />)}>{t('PluginLog.button')}</DialogButton>
    </Field>
  );
}
