import { DialogBodyText, DialogButton, DialogHeader, Focusable, ModalRoot, showModal } from '@decky/ui';
import { FC } from 'react';
import { useTranslation } from 'react-i18next';
import { FaExchangeAlt, FaShieldAlt } from 'react-icons/fa';

import { More, sourceLabel } from '../../sources/sources';
import { FactLine } from './PluginFacts';

const WARNING = '#fee75c';

export interface PluginWantsMore {
  name: string;
  more: More;
}

export type MoreAnswer = 'yes' | 'skip' | 'cancel';

interface MoreModalProps {
  plugins: PluginWantsMore[];
  others: boolean; // plugins in the same window that do not want more
  onAnswer(answer: MoreAnswer): void;
  closeModal?(): void;
}

const MoreLines: FC<{ more: More }> = ({ more }) => {
  const { t } = useTranslation();
  return (
    <>
      {more.root && (
        <FactLine icon={<FaShieldAlt />} color={WARNING}>
          {t('PluginFacts.root')}
        </FactLine>
      )}
      {more.updates && (
        <FactLine icon={<FaExchangeAlt />} color={WARNING}>
          {t('PluginFacts.updates_from', { place: sourceLabel(more.updates) })}
        </FactLine>
      )}
    </>
  );
};

// Not a ConfirmModal: here the safe button has the focus, so pressing A twice does not give a plugin root.
const MoreModal: FC<MoreModalProps> = ({ plugins, others, onAnswer, closeModal }) => {
  const { t } = useTranslation();
  const answer = (value: MoreAnswer) => {
    onAnswer(value);
    closeModal?.();
  };
  const [{ name, more }] = plugins;
  const count = plugins.length;
  const onlyRoot = ({ more }: PluginWantsMore) => more.root && !more.updates;
  const root = count === 1 ? more.root : plugins.every(onlyRoot);
  const title = t(root ? 'PluginFacts.root_title' : 'PluginFacts.more_title', { count, name });
  return (
    <ModalRoot onCancel={() => answer('cancel')} closeModal={() => answer('cancel')}>
      <DialogHeader>{title}</DialogHeader>
      <DialogBodyText>
        {/* the title of some languages has only the number */}
        {count === 1 && !title.includes(name) && <div style={{ marginBottom: '8px' }}>{name}</div>}
        {root && (
          <FactLine icon={<FaShieldAlt />} color={WARNING}>
            {t('PluginFacts.root_desc', { count })}
          </FactLine>
        )}
        {count === 1 ? (
          <MoreLines more={{ ...more, root: false }} />
        ) : root ? (
          <div style={{ marginTop: '8px' }}>{plugins.map((p) => p.name).join(', ')}</div>
        ) : (
          plugins.map((p) => (
            <div key={p.name} style={{ marginTop: '14px' }}>
              {p.name}
              <MoreLines more={p.more} />
            </div>
          ))
        )}
      </DialogBodyText>
      <Focusable flow-children="row" style={{ display: 'flex', gap: '10px', marginTop: '20px' }}>
        <DialogButton onClick={() => answer('yes')}>{t('PluginInstallModal.install.button_idle')}</DialogButton>
        <DialogButton preferredFocus {...{ autoFocus: true }} onClick={() => answer(others ? 'skip' : 'cancel')}>
          {others ? t('PluginFacts.skip', { count }) : t('PluginFacts.cancel')}
        </DialogButton>
      </Focusable>
    </ModalRoot>
  );
};

export const askAboutMore = (plugins: PluginWantsMore[], others: boolean) =>
  new Promise<MoreAnswer>((resolve) => {
    showModal(<MoreModal plugins={plugins} others={others} onAnswer={resolve} />);
  });
