import { ButtonItem, PanelSection, PanelSectionRow } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaExclamationCircle, FaExclamationTriangle } from 'react-icons/fa';

interface SafeMode {
  reason: 'steam' | 'loader' | 'user';
  plugin: string | null;
}

// `user`: turned on on the rescue page (docs/design/rescue.md); anything unknown reads as `loader`
const REASONS = { steam: 'SafeMode.steam', loader: 'SafeMode.loader', user: 'SafeMode.user' } as const;

// Shown at the top of the plugin list while the core holds the plugins back (docs/design/plugin-host.md, "Safe mode").
const SafeModeBox: FC = () => {
  const [mode, setMode] = useState<SafeMode | null>(null);
  const [leaving, setLeaving] = useState(false);
  const { t } = useTranslation();

  useEffect(() => {
    DeckyBackend.addEventListener('drl/safe_mode', setMode);
    DeckyBackend.call<[], SafeMode | null>('drl/safe_mode')
      .then(setMode)
      .catch(() => {});
    return () => DeckyBackend.removeEventListener('drl/safe_mode', setMode);
  }, []);

  if (!mode) return null;

  const leave = async (except: string | null) => {
    setLeaving(true);
    try {
      await DeckyBackend.call<[string | null], void>('drl/leave_safe_mode', except);
    } catch (e) {
      console.error('[SafeMode] Could not turn the plugins on', e);
      DeckyPluginLoader.toaster.toast({
        title: t('PluginLoader.plugin_disable.error', { name: except }),
        body: e instanceof Error ? e.message : `${e}`,
        icon: <FaExclamationCircle />,
      });
    }
    setLeaving(false);
  };
  const name = mode.plugin;

  return (
    <PanelSection>
      <PanelSectionRow>
        <div
          style={{
            display: 'flex',
            gap: '12px',
            padding: '10px 12px',
            borderRadius: '4px',
            border: '1px solid #ffc82c',
            background: 'rgba(255, 200, 44, 0.15)',
          }}
        >
          <FaExclamationTriangle color="#ffc82c" style={{ flexShrink: 0, marginTop: '3px' }} />
          <div>
            <div style={{ color: '#fff' }}>{t('SafeMode.title')}</div>
            <div style={{ fontSize: '0.8rem', opacity: 0.8 }}>
              {t(REASONS[mode.reason] ?? REASONS.loader)}{' '}
              {name ? t('SafeMode.plugin', { name }) : mode.reason !== 'user' && t('SafeMode.no_plugin')}
            </div>
          </div>
        </div>
      </PanelSectionRow>
      {name && (
        <PanelSectionRow>
          <ButtonItem layout="below" disabled={leaving} onClick={() => leave(name)}>
            {t('SafeMode.all_but', { name })}
          </ButtonItem>
        </PanelSectionRow>
      )}
      <PanelSectionRow>
        <ButtonItem layout="below" disabled={leaving} onClick={() => leave(null)}>
          {t('SafeMode.all')}
        </ButtonItem>
      </PanelSectionRow>
    </PanelSection>
  );
};

export default SafeModeBox;
