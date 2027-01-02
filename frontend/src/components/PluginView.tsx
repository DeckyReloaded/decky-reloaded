import { ButtonItem, Focusable, PanelSection, PanelSectionRow, joinClassNames, vrDashboardClasses } from '@decky/ui';
import { FC, PropsWithChildren, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaBan, FaExclamationTriangle, FaEyeSlash } from 'react-icons/fa';

import { byOrder, linesAbove } from '../utils/order';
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

const divider = { height: '2px', margin: '8px 0', background: 'rgba(255, 255, 255, 0.2)' };

const PluginView: FC<{ vr?: boolean }> = ({ vr }) => {
  const {
    plugins,
    disabledPlugins,
    installedPlugins,
    pluginsLoaded,
    hiddenPlugins,
    updates,
    panelErrors,
    activePlugin,
    pluginOrder,
    sortPlugins,
    dividers,
    setActivePlugin,
    closeActivePlugin,
    setPanelError,
    clearPanelError,
  } = useDeckyState();
  const visible = useQuickAccessVisible();
  const { t } = useTranslation();
  const [attempt, setAttempt] = useState(0); // another key draws the panel from the start

  const [pluginList, lines] = useMemo(() => {
    console.log('updating PluginView after changes');

    const sorted = [...plugins]
      .sort((a, b) =>
        sortPlugins
          ? a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
          : byOrder(pluginOrder, a.name, b.name),
      )
      .filter((p) => p.content);
    // the lines are the user's own grouping, which an alphabetical list would tear apart
    const names = sorted.map(({ name }) => name);
    return [
      sorted.filter(({ name }) => !hiddenPlugins.includes(name)),
      sortPlugins ? [] : linesAbove(names, hiddenPlugins, dividers),
    ] as const;
  }, [plugins, pluginOrder, sortPlugins, hiddenPlugins, dividers]);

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
          {pluginsLoaded && installedPlugins.length === 0 && (
            <PanelSectionRow>{t('PluginListIndex.no_plugin')}</PanelSectionRow>
          )}
          {pluginList.map(({ name, icon }) => (
            <PanelSectionRow key={name}>
              {lines.includes(name) && <div style={divider} />}
              <ButtonItem layout="below" onClick={() => setActivePlugin(name)}>
                <div style={{ display: 'flex', alignItems: 'center', gap: '12px' }}>
                  <span style={{ display: 'flex', justifyContent: 'center', width: '24px', flexShrink: 0 }}>
                    {icon}
                  </span>
                  <div style={{ flex: 1, minWidth: 0 }}>
                    {/* as wide as the name, which is cut at its own end also in a right-to-left language */}
                    <div
                      dir="auto"
                      style={{
                        width: 'fit-content',
                        maxWidth: '100%',
                        overflow: 'hidden',
                        textOverflow: 'ellipsis',
                        whiteSpace: 'nowrap',
                      }}
                    >
                      {name}
                    </div>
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
              insetInlineEnd: '16px', // else a long line runs past the list
              insetInlineStart: '16px',
              justifyContent: 'center',
              padding: '5px 0px',
            }}
          >
            {numberOfHidden > 0 && (
              <div style={{ display: 'flex', alignItems: 'center', gap: '10px', fontSize: '0.8rem' }}>
                <FaEyeSlash style={{ flexShrink: 0 }} />
                <div>{t('PluginView.hidden', { count: numberOfHidden })}</div>
              </div>
            )}
            {disabledPlugins.length > 0 && (
              <div style={{ display: 'flex', alignItems: 'center', gap: '10px', fontSize: '0.8rem' }}>
                <FaBan style={{ flexShrink: 0 }} />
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
