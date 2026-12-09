import { FC } from 'react';
import { useTranslation } from 'react-i18next';
import { FaBan, FaExclamationTriangle, FaEyeSlash, FaLock, FaRedo, FaStore } from 'react-icons/fa';

import { PluginState, useSecondsUntil } from './usePluginStates';

interface PluginListLabelProps {
  frozen: boolean;
  hidden: boolean;
  disabled: boolean;
  name: string;
  version?: string;
  source?: string;
  state?: PluginState;
}

const PluginListLabel: FC<PluginListLabelProps> = ({ name, frozen, hidden, version, disabled, source, state }) => {
  const { t } = useTranslation();
  const seconds = useSecondsUntil(state?.state === 'restarting' ? state.at : undefined);
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '6px' }}>
      <div>
        {name}
        {version && (
          <>
            {' - '}
            <span style={{ color: frozen ? '#67707b' : 'inherit' }}>
              {frozen && (
                <>
                  <FaLock />{' '}
                </>
              )}
              {version}
            </span>
          </>
        )}
      </div>
      {hidden && (
        <div
          style={{
            fontSize: '0.8rem',
            color: '#dcdedf',
            display: 'flex',
            alignItems: 'center',
            gap: '10px',
          }}
        >
          <FaEyeSlash />
          {t('PluginListLabel.hidden')}
        </div>
      )}
      {state && !disabled && (
        <div
          style={{
            fontSize: '0.8rem',
            color: state.state === 'stopped' ? '#ff8c69' : '#dcdedf',
            display: 'flex',
            alignItems: 'center',
            gap: '10px',
          }}
        >
          {state.state === 'stopped' ? <FaExclamationTriangle /> : <FaRedo />}
          {state.state === 'stopped'
            ? t('PluginListLabel.stopped', { count: state.crashes })
            : seconds > 0
              ? t('PluginListLabel.restarting_in', { seconds })
              : t('PluginListLabel.restarting')}
        </div>
      )}
      {disabled && (
        <div
          style={{
            fontSize: '0.8rem',
            color: '#dcdedf',
            display: 'flex',
            alignItems: 'center',
            gap: '10px',
          }}
        >
          <FaBan />
          {t('PluginListLabel.disabled')}
        </div>
      )}
      {source && (
        <div
          style={{
            fontSize: '0.8rem',
            color: '#dcdedf',
            display: 'flex',
            alignItems: 'center',
            gap: '10px',
          }}
        >
          <FaStore />
          {t('PluginCard.plugin_source', { source })}
        </div>
      )}
    </div>
  );
};

export default PluginListLabel;
