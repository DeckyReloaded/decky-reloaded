import { FC } from 'react';
import { useTranslation } from 'react-i18next';
import { FaBan, FaExclamationTriangle, FaEyeSlash, FaLock, FaRedo } from 'react-icons/fa';

import { megabytes } from '../../../../utils/megabytes';
import { PanelError } from '../../../DeckyState';
import { PluginState, useSecondsUntil } from './usePluginStates';

export interface PluginSourceInfo {
  place: string;
  unavailable?: string; // the source that did not answer
  other?: string; // an update from somewhere else
}

const line = { fontSize: '0.8rem', color: '#dcdedf', display: 'flex', alignItems: 'center', gap: '10px' };

interface PluginListLabelProps {
  frozen: boolean;
  hidden: boolean;
  disabled: boolean;
  name: string;
  version?: string;
  source: PluginSourceInfo | null;
  memory?: number;
  cpu?: number; // percent of one core
  state?: PluginState;
  panelError?: PanelError;
}

// Also in "Information"
export const PanelErrorLine: FC<{ error: PanelError }> = ({ error }) => {
  const { t } = useTranslation();
  return (
    <div style={{ ...line, color: '#fee75c' }}>
      <FaExclamationTriangle />
      {error.opened ? t('PluginListLabel.panel_error') : t('PluginListLabel.panel_broken')}
    </div>
  );
};

const PluginListLabel: FC<PluginListLabelProps> = ({
  name,
  frozen,
  hidden,
  version,
  disabled,
  source,
  memory,
  cpu,
  state,
  panelError,
}) => {
  const { t } = useTranslation();
  const seconds = useSecondsUntil(state?.state === 'restarting' ? state.at : undefined);
  const load = cpu !== undefined && `CPU ${cpu.toLocaleString(undefined, { maximumFractionDigits: 1 })} %`;
  const facts = [source?.place, memory && megabytes(memory), load].filter(Boolean).join(' · ');
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '6px' }}>
      <div>
        {name}
        {version && (
          <>
            {'  '}
            <span style={{ color: frozen ? '#67707b' : '#a7abb3', fontSize: '0.8rem', marginLeft: '6px' }}>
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
      {facts && <div style={{ fontSize: '0.8rem', color: '#a7abb3' }}>{facts}</div>}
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
      {panelError && <PanelErrorLine error={panelError} />}
      {source?.unavailable && (
        <div style={line}>
          <FaExclamationTriangle />
          {source.unavailable}
        </div>
      )}
      {source?.other && (
        <div style={{ ...line, color: '#fee75c' }}>
          <FaExclamationTriangle />
          {source.other}
        </div>
      )}
    </div>
  );
};

export default PluginListLabel;
