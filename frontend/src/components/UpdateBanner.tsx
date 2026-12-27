import { Focusable, Navigation, PanelSection, PanelSectionRow } from '@decky/ui';
import { FC } from 'react';
import { useTranslation } from 'react-i18next';
import { FaChevronRight, FaDownload } from 'react-icons/fa';

import { versionFromTag } from '../sources/sources';
import { useSetting } from '../utils/hooks/useSetting';
import { useDeckyState } from './DeckyState';

// Shown at the top of the plugin list when a newer DeckyReloaded release is known; opens the updater.
const UpdateBanner: FC = () => {
  const { versionInfo } = useDeckyState();
  const [hidden] = useSetting<boolean>('updateBannerHidden', false);
  const { t } = useTranslation();

  const remote = versionInfo?.remote?.tag_name;
  if (hidden || !versionInfo?.updatable || !remote || remote === versionInfo.current || versionInfo.older) return null;

  const open = () => {
    Navigation.Navigate('/decky/settings');
    Navigation.CloseSideMenus();
  };

  return (
    <PanelSection>
      <PanelSectionRow>
        <Focusable
          onActivate={open}
          onClick={open}
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: '12px',
            padding: '10px 12px',
            borderRadius: '4px',
            border: '1px solid #59bf40',
            background: 'rgba(89, 191, 64, 0.15)',
          }}
        >
          <FaDownload color="#59bf40" />
          <div style={{ flex: 1 }}>
            <div style={{ color: '#fff' }}>{t('UpdateBanner.title')}</div>
            <div style={{ fontSize: '0.8rem', opacity: 0.8 }}>
              {t('UpdateBanner.desc', { ver: versionFromTag(remote) })}
            </div>
          </div>
          <FaChevronRight />
        </Focusable>
      </PanelSectionRow>
    </PanelSection>
  );
};

export default UpdateBanner;
