import { ConfirmModal, DialogButton, Field, ModalRoot, showModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { BackupSummary, backupTime } from '../../../../backup';
import { doRestart } from '../../../../updater';
import { getSetting } from '../../../../utils/settings';
import { now } from '../../../DeckyErrorBoundary';
import { FileSelectionType } from '../../../modals/filepicker';

// A backup in one file in ~/drl-backups: docs/design/backup.md.

const RestoreModal: FC<{ path: string; summary: BackupSummary; closeModal?(): void }> = ({
  path,
  summary,
  closeModal,
}) => {
  const { t } = useTranslation();
  const missing = summary.plugins.filter((plugin) => !plugin.installed);
  const install = missing.filter((plugin) => plugin.can_install).map((plugin) => plugin.name);
  const byHand = missing.filter((plugin) => !plugin.can_install).map((plugin) => plugin.name);
  const [failed, setFailed] = useState<string | null>(null);
  const restore = async () => {
    try {
      await DeckyBackend.call<[string], null>('drl/restore', path);
      doRestart().catch(() => {}); // it ends before it answers
    } catch (e) {
      setFailed(e instanceof Error ? e.message : String(e));
    }
  };
  return (
    <ConfirmModal
      closeModal={closeModal}
      onOK={restore}
      onCancel={closeModal}
      bAlertDialog={false}
      strTitle={t('Backup.confirm_title', { made: backupTime(summary.made) })}
      strOKButtonText={t('Backup.restore_now')}
      strCancelButtonText={t('PluginFacts.cancel')}
    >
      <div>{t('Backup.confirm_desc', { count: summary.plugins.length })}</div>
      {install.length > 0 && <div>{t('Backup.will_install', { names: install.join(', ') })}</div>}
      {byHand.length > 0 && <div>{t('Backup.by_hand', { names: byHand.join(', ') })}</div>}
      {failed && <div style={{ color: '#ff9c8a' }}>{t('Backup.failed', { reason: failed })}</div>}
    </ConfirmModal>
  );
};

async function openBackup(path: string, failed: (reason: string) => void) {
  try {
    const summary = await DeckyBackend.call<[string], BackupSummary>('drl/read_backup', path);
    showModal(<RestoreModal path={path} summary={summary} />);
  } catch (e) {
    failed(e instanceof Error ? e.message : String(e));
  }
}

const BackupListModal: FC<{ closeModal?(): void }> = ({ closeModal }) => {
  const { t } = useTranslation();
  const [names, setNames] = useState<string[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  useEffect(() => {
    DeckyBackend.call<[], string[]>('drl/backups')
      .then(setNames)
      .catch(() => setNames([]));
  }, []);
  const open = (path: string) => {
    closeModal?.();
    openBackup(path, (reason) => DeckyPluginLoader.toaster.toast({ title: t('Backup.restore_label'), body: reason }));
  };
  const other = async () => {
    const home = await getSetting<string>('user_info.user_home', '');
    try {
      const picked = await DeckyPluginLoader.openFilePicker(
        FileSelectionType.FILE,
        home,
        true,
        true,
        undefined,
        ['json'],
        false,
        false,
      );
      open(picked.path);
    } catch (e) {
      setFailed(String(e));
    }
  };
  return (
    <ModalRoot closeModal={closeModal}>
      <h3>{t('Backup.list_title')}</h3>
      {names?.length === 0 && <div>{t('Backup.none')}</div>}
      {names?.map((name) => (
        <DialogButton key={name} style={{ marginBottom: '8px' }} onClick={() => open(name)}>
          {backupTime(name)}
        </DialogButton>
      ))}
      <DialogButton onClick={other}>{t('Backup.other_file')}</DialogButton>
      {failed && <div>{failed}</div>}
    </ModalRoot>
  );
};

const BackupSettings: FC = () => {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [made, setMade] = useState<{ file: string; skipped: string[] } | null>(null);
  const [failed, setFailed] = useState<string | null>(null);

  const make = async () => {
    setBusy(true);
    setFailed(null);
    try {
      setMade(await DeckyBackend.call<[string], { file: string; skipped: string[] }>('drl/backup', now()));
    } catch (e) {
      setFailed(e instanceof Error ? e.message : String(e));
    }
    setBusy(false);
  };

  return (
    <>
      <Field
        label={t('Backup.make_label')}
        description={
          made ? (
            <>
              <div>{t('Backup.made', { path: made.file })}</div>
              {made.skipped.length > 0 && <div>{t('Backup.skipped', { names: made.skipped.join(', ') })}</div>}
            </>
          ) : failed ? (
            t('Backup.failed', { reason: failed })
          ) : (
            t('Backup.make_desc')
          )
        }
      >
        <DialogButton disabled={busy} onClick={make}>
          {t('Backup.make_button')}
        </DialogButton>
      </Field>
      <Field label={t('Backup.restore_label')} description={t('Backup.restore_desc')}>
        <DialogButton onClick={() => showModal(<BackupListModal />)}>{t('Backup.restore_button')}</DialogButton>
      </Field>
    </>
  );
};

export default BackupSettings;
