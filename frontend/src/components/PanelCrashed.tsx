import { ButtonItem, PanelSection, PanelSectionRow } from '@decky/ui';
import { FC } from 'react';
import { useTranslation } from 'react-i18next';
import { FaExclamationTriangle } from 'react-icons/fa';

import { disablePlugin } from '../plugin';

interface PanelCrashedProps {
  name: string;
  onRetry(): void;
  onDisabled(): void;
}

// In place of a plugin's panel that failed. Steam's crash screen is made for the whole screen and is cut off here.
const PanelCrashed: FC<PanelCrashedProps> = ({ name, onRetry, onDisabled }) => {
  const { t } = useTranslation();
  return (
    <PanelSection>
      <PanelSectionRow>
        <div style={{ display: 'flex', alignItems: 'center', gap: '10px', color: '#fee75c' }}>
          <FaExclamationTriangle style={{ flexShrink: 0 }} />
          {t('PluginListLabel.panel_error')}
        </div>
        <div style={{ fontSize: '0.8rem', marginTop: '8px' }}>{t('PanelCrashed.desc')}</div>
      </PanelSectionRow>
      <PanelSectionRow>
        <ButtonItem layout="below" onClick={onRetry}>
          {t('PanelCrashed.retry')}
        </ButtonItem>
      </PanelSectionRow>
      <PanelSectionRow>
        <ButtonItem
          layout="below"
          onClick={() =>
            disablePlugin(name)
              .then(onDisabled)
              .catch((e) =>
                DeckyPluginLoader.toaster.toast({
                  title: t('PluginLoader.plugin_disable.error', { name }),
                  body: e instanceof Error ? e.message : `${e}`,
                }),
              )
          }
        >
          {t('PanelCrashed.disable')}
        </ButtonItem>
      </PanelSectionRow>
    </PanelSection>
  );
};

export default PanelCrashed;
