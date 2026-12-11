import { ConfirmModal, showModal } from '@decky/ui';
import { FC } from 'react';
import { useTranslation } from 'react-i18next';

// Going back to the version a plugin had before its last update: docs/design/go-back.md.

export const getPreviousVersions = () => DeckyBackend.call<[], Record<string, string>>('drl/previous_versions');

const GoBackModal: FC<{ name: string; version: string; current?: string; closeModal?(): void }> = ({
  name,
  version,
  current,
  closeModal,
}) => {
  const { t } = useTranslation();
  const goBack = async () => {
    try {
      await DeckyBackend.call<[string], string>('drl/go_back', name);
      DeckyPluginLoader.toaster.toast({ title: name, body: t('GoBack.done', { version }) });
    } catch (e) {
      DeckyPluginLoader.toaster.toast({
        title: name,
        body: t('GoBack.failed', { reason: e instanceof Error ? e.message : String(e) }),
      });
    }
  };
  return (
    <ConfirmModal
      closeModal={closeModal}
      onOK={goBack}
      onCancel={closeModal}
      strTitle={t('GoBack.title', { name, version })}
      strOKButtonText={t('GoBack.button')}
      strCancelButtonText={t('PluginFacts.cancel')}
    >
      {t('GoBack.desc', { version, current: current ?? '?' })}
    </ConfirmModal>
  );
};

export const confirmGoBack = (name: string, version: string, current?: string) =>
  showModal(<GoBackModal name={name} version={version} current={current} />);
