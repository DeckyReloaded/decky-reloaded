import { DialogBodyText, DialogButton, DialogHeader, Focusable, ModalRoot, showModal } from '@decky/ui';
import { FC } from 'react';
import { useTranslation } from 'react-i18next';
import { FaShieldAlt } from 'react-icons/fa';

import { FactLine } from './PluginFacts';

interface RootModalProps {
  names: string[];
  onAnswer(yes: boolean): void;
  closeModal?(): void;
}

// Not a ConfirmModal: here "Cancel" has the focus, so pressing A twice does not give a plugin root.
const RootModal: FC<RootModalProps> = ({ names, onAnswer, closeModal }) => {
  const { t } = useTranslation();
  const answer = (yes: boolean) => {
    onAnswer(yes);
    closeModal?.();
  };
  return (
    <ModalRoot onCancel={() => answer(false)} closeModal={() => answer(false)}>
      <DialogHeader>{t('PluginFacts.root_title', { count: names.length, name: names[0] })}</DialogHeader>
      <DialogBodyText>
        {names.length > 1 && <div>{names.join(', ')}</div>}
        <FactLine icon={<FaShieldAlt />} color="#fee75c">
          {t('PluginFacts.root_desc', { count: names.length })}
        </FactLine>
      </DialogBodyText>
      <Focusable flow-children="horizontal" style={{ display: 'flex', gap: '10px', marginTop: '20px' }}>
        <DialogButton onClick={() => answer(true)}>{t('PluginInstallModal.install.button_idle')}</DialogButton>
        <DialogButton preferredFocus {...{ autoFocus: true }} onClick={() => answer(false)}>
          {t('PluginFacts.cancel')}
        </DialogButton>
      </Focusable>
    </ModalRoot>
  );
};

export const confirmRoot = (names: string[]) =>
  new Promise<boolean>((resolve) => {
    showModal(<RootModal names={names} onAnswer={resolve} />);
  });
