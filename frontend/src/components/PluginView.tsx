import { ButtonItem, Focusable, PanelSection, PanelSectionRow, joinClassNames } from '@decky/ui';
import { vrDashboardClasses } from '@decky/ui-esm';
import { FC, PropsWithChildren, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaBan, FaExclamationTriangle, FaEyeSlash } from 'react-icons/fa';

import { useDeckyState } from './DeckyState';
import PanelCrashed from './PanelCrashed';
import PluginBoundary from './PluginBoundary';
import { useQuickAccessVisible } from './QuickAccessVisibleState';
import SafeModeBox from './SafeModeBox';
import TitleView from './TitleView';
import UpdateBanner from './UpdateBanner';
import UsageLine from './UsageLine';

const updateDot = { width: '10px', height: '10px', borderRadius: '50%', background: 'orange', flexShrink: 0 };

// Its effect runs only when the whole panel was drawn.
const Opened: FC<PropsWithChildren<{ onOpened(): void }>> = ({ children, onOpened }) => {
  useEffect(onOpened, []);
  return <>{children}</>;
};

const PluginView: FC<{ vr?: boolean }> = ({ vr }) => {
  const {
    plugins,
    disabledPlugins,
    hiddenPlugins,
    updates,
    panelErrors,
    activePlugin,
    pluginOrder,
    sortPlugins,
    setActivePlugin,
    closeActivePlugin,
    setPanelError,
    clearPanelError,
  } = useDeckyState();
  const visible = useQuickAccessVisible();
  const { t } = useTranslation();
  const [attempt, setAttempt] = useState(0); // another key draws the panel from the start

  const pluginList = useMemo(() => {
    console.log('updating PluginView after changes');

    return [...plugins]
      .sort((a, b) =>
        sortPlugins
          ? a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
          : pluginOrder.indexOf(a.name) - pluginOrder.indexOf(b.name),
      )
      .filter((p) => p.content)
      .filter(({ name }) => !hiddenPlugins.includes(name));
  }, [plugins, pluginOrder, sortPlugins, hiddenPlugins]);

  const numberOfHidden = hiddenPlugins.filter((name) => !!plugins.find((p) => p.name === name)).length;

  if (activePlugin) {
    return (
      <Focusable
        onCancelButton={closeActivePlugin}
        className={
          (vr && joinClassNames(vrDashboardClasses.QuickAccessPopupPanel, vrDashboardClasses.BottomFade)) || ''
        }
        style={{
          display: 'flex',
          flexDirection: 'column',
          paddingBottom: '20px', // override bottomfade, there is prolly a better way
        }}
      >
        <TitleView />
        <div style={{ paddingTop: '16px', overflowY: vr ? 'auto' : undefined }}>
          <PluginBoundary
            key={attempt}
            onCrash={(error) => setPanelError(activePlugin.name, error, true)}
            fallback={
              <PanelCrashed
                name={activePlugin.name}
                onRetry={() => setAttempt(attempt + 1)}
                onDisabled={closeActivePlugin}
              />
            }
          >
            {(visible || activePlugin.alwaysRender) && (
              <Opened onOpened={() => clearPanelError(activePlugin.name, true)}>{activePlugin.content}</Opened>
            )}
          </PluginBoundary>
        </div>
      </Focusable>
    );
  }
  return (
    <div
      className={(vr && joinClassNames(vrDashboardClasses.QuickAccessPopupPanel, vrDashboardClasses.BottomFade)) || ''}
      style={{
        display: 'flex',
        flexDirection: 'column',
        paddingBottom: '20px', // override bottomfade, there is prolly a better way
      }}
    >
      <TitleView />
      <div
        style={{
          paddingTop: vr ? '16px' : '16px',
          overflowY: vr ? 'auto' : undefined,
        }}
      >
        {visible && <UsageLine />}
        <SafeModeBox />
        {visible && <UpdateBanner />}
        <PanelSection>
          {pluginList.map(({ name, icon }) => (
            <PanelSectionRow key={name}>
              <ButtonItem layout="below" onClick={() => setActivePlugin(name)}>
                <div style={{ display: 'flex', alignItems: 'center', gap: '12px' }}>
                  <span style={{ display: 'flex', justifyContent: 'center', width: '24px', flexShrink: 0 }}>
                    {icon}
                  </span>
                  <div
                    style={{
                      flex: 1,
                      minWidth: 0,
                      textAlign: 'left',
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      whiteSpace: 'nowrap',
                    }}
                  >
                    {name}
                  </div>
                  {panelErrors.has(name) && <FaExclamationTriangle style={{ color: '#fee75c', flexShrink: 0 }} />}
                  {updates?.has(name) && <span style={updateDot} />}
                </div>
              </ButtonItem>
            </PanelSectionRow>
          ))}
          <div
            style={{
              display: 'flex',
              flexDirection: 'column',
              position: 'absolute',
              justifyContent: 'center',
              padding: '5px 0px',
            }}
          >
            {numberOfHidden > 0 && (
              <div style={{ display: 'flex', alignItems: 'center', gap: '10px', fontSize: '0.8rem' }}>
                <FaEyeSlash />
                <div>{t('PluginView.hidden', { count: numberOfHidden })}</div>
              </div>
            )}
            {disabledPlugins.length > 0 && (
              <div style={{ display: 'flex', alignItems: 'center', gap: '10px', fontSize: '0.8rem' }}>
                <FaBan />
                <div>{t('PluginView.disabled', { count: disabledPlugins.length })}</div>
              </div>
            )}
          </div>
        </PanelSection>
      </div>
    </div>
  );
};

export default PluginView;
