import { Spinner } from '@decky/ui';
import { FC } from 'react';
import { useTranslation } from 'react-i18next';

/** While the core downloads the file and looks into it. */
const Checking: FC = () => {
  const { t } = useTranslation();
  return (
    <div role="status" style={{ display: 'flex', alignItems: 'center', gap: '12px' }}>
      <Spinner width="24px" height="24px" />
      {t('PluginFacts.checking')}
    </div>
  );
};

export default Checking;
