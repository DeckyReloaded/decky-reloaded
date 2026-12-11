import { DialogBody, DialogControlsSection, DialogControlsSectionHeader } from '@decky/ui';
import { useTranslation } from 'react-i18next';

import GithubConnection from './GithubConnection';
import InstallFromFile from './InstallFromFile';
import SourceList from './SourceList';

export default function SourcesPage() {
  const { t } = useTranslation();
  return (
    <DialogBody>
      <DialogControlsSection>
        <DialogControlsSectionHeader>{t('SourcesSettings.header')}</DialogControlsSectionHeader>
        <SourceList />
      </DialogControlsSection>
      <DialogControlsSection>
        <DialogControlsSectionHeader>GitHub</DialogControlsSectionHeader>
        <GithubConnection />
      </DialogControlsSection>
      <DialogControlsSection>
        <DialogControlsSectionHeader>{t('SourcesSettings.install_header')}</DialogControlsSectionHeader>
        <InstallFromFile />
      </DialogControlsSection>
    </DialogBody>
  );
}
