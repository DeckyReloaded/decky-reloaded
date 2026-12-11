import { FC } from 'react';
import { useTranslation } from 'react-i18next';
import { FaTimesCircle } from 'react-icons/fa';

import { FactLine } from './PluginFacts';

// Why the core cannot install a file; the details are in its log.
const InstallError: FC<{ code: string }> = ({ code }) => {
  const { t } = useTranslation();
  return (
    <FactLine icon={<FaTimesCircle />} color="#ff6b6b">
      {
        // t('PluginFacts.error.broken')
        // t('PluginFacts.error.checksum')
        // t('PluginFacts.error.disk')
        // t('PluginFacts.error.download')
        // t('PluginFacts.error.not_plugin')
        // t('PluginFacts.error.not_zip')
        // t('PluginFacts.error.other_plugin')
        // t('PluginFacts.error.packed_wrong')
        // t('PluginFacts.error.several_plugins')
        // t('PluginFacts.error.source_code')
        t([`PluginFacts.error.${code}`, 'PluginFacts.error.broken'])
      }
    </FactLine>
  );
};

export default InstallError;
