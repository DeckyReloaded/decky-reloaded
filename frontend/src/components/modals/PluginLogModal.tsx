import { ConfirmModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import ScrollText, { plainText } from '../ScrollText';

interface PluginLog {
  file: string;
  text: string;
}

// Copying from the Steam UI: the clipboard API when it is allowed, else the old way through a selection.
export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    return;
  } catch {
    // not allowed here
  }
  const area = document.createElement('textarea');
  area.value = text;
  document.body.appendChild(area);
  area.select();
  const copied = document.execCommand('copy');
  area.remove();
  if (!copied) throw new Error('copy refused');
}

// The end of a plugin's newest log, or without `name` of the loader's (from this start), tokens hidden by the core.
const PluginLogModal: FC<{ name?: string; closeModal?(): void }> = ({ name, closeModal }) => {
  const { t } = useTranslation();
  const [log, setLog] = useState<PluginLog | null | undefined>();
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const read = name
      ? DeckyBackend.call<[string], PluginLog | null>('drl/plugin_log', name)
      : DeckyBackend.call<[], PluginLog>('drl/loader_log');
    read.then(setLog).catch((e) => {
      console.error(`Could not read the log of ${name ?? 'the loader'}`, e);
      setFailed(true);
    });
  }, [name]);

  const title = name ?? t('PluginLog.loader');

  const copy = () =>
    copyText(log!.text).then(
      () => DeckyPluginLoader.toaster.toast({ title, body: t('PluginLog.copied') }),
      () => DeckyPluginLoader.toaster.toast({ title, body: t('PluginLog.copy_failed') }),
    );

  const hasText = !!log?.text;
  const message = failed
    ? t('PluginLog.failed')
    : log === undefined
      ? t('PluginLog.reading')
      : log === null
        ? t('PluginLog.none')
        : !hasText
          ? t('PluginLog.empty')
          : null;

  return (
    <ConfirmModal
      bAlertDialog={!hasText}
      closeModal={closeModal}
      onOK={hasText ? copy : closeModal}
      onCancel={closeModal}
      strTitle={name ? t('PluginLog.title', { name }) : title}
      strOKButtonText={hasText ? t('PluginLog.copy') : t('PluginLog.close')}
      strCancelButtonText={t('PluginLog.close')}
    >
      {message ?? (
        <>
          <div style={{ fontSize: '0.8rem', opacity: 0.7 }}>{t('PluginLog.file', { file: log!.file })}</div>
          <ScrollText bottom>
            <pre dir="ltr" style={{ ...plainText, fontSize: '0.7rem' }}>
              {log!.text}
            </pre>
          </ScrollText>
        </>
      )}
    </ConfirmModal>
  );
};

export default PluginLogModal;
