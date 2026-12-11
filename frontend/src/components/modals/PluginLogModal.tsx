import { ConfirmModal, Focusable, GamepadButton, GamepadEvent, ScrollPanelGroup } from '@decky/ui';
import { FC, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

interface PluginLog {
  file: string;
  text: string;
}

const STEP = 120; // pixels per press of the d-pad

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

// The end of a plugin's newest log (from this start), tokens hidden by the core.
const PluginLogModal: FC<{ name: string; closeModal?(): void }> = ({ name, closeModal }) => {
  const { t } = useTranslation();
  const [log, setLog] = useState<PluginLog | null | undefined>();
  const [failed, setFailed] = useState(false);
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    DeckyBackend.call<[string], PluginLog | null>('drl/plugin_log', name)
      .then(setLog)
      .catch((e) => {
        console.error(`Could not read the log of ${name}`, e);
        setFailed(true);
      });
  }, [name]);

  // Steam's scroll panel when this Steam has it (the right stick scrolls it), else a plain box; either is the first
  // element below `box` that can scroll.
  const scroller = () =>
    [box.current, ...(box.current?.querySelectorAll<HTMLElement>('*') ?? [])].find(
      (el) => el && el.scrollHeight > el.clientHeight + 1,
    ) ?? null;

  useEffect(() => {
    const el = scroller();
    if (el) el.scrollTop = el.scrollHeight; // the newest lines first
  }, [log]);

  // Up and down scroll the log; at its ends the focus moves on as usual.
  const onButtonDown = (e: GamepadEvent) => {
    const el = scroller();
    const { button } = e.detail;
    if (!el || (button !== GamepadButton.DIR_UP && button !== GamepadButton.DIR_DOWN)) return;
    const up = button === GamepadButton.DIR_UP;
    const atEnd = up ? el.scrollTop <= 0 : el.scrollTop + el.clientHeight >= el.scrollHeight - 1;
    if (atEnd) return;
    el.scrollTop += up ? -STEP : STEP;
    e.stopPropagation();
  };

  const copy = () =>
    copyText(log!.text).then(
      () => DeckyPluginLoader.toaster.toast({ title: name, body: t('PluginLog.copied') }),
      () => DeckyPluginLoader.toaster.toast({ title: name, body: t('PluginLog.copy_failed') }),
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
      strTitle={t('PluginLog.title', { name })}
      strOKButtonText={hasText ? t('PluginLog.copy') : t('PluginLog.close')}
      strCancelButtonText={t('PluginLog.close')}
    >
      {message ?? (
        <>
          <div style={{ fontSize: '0.8rem', opacity: 0.7 }}>{t('PluginLog.file', { file: log!.file })}</div>
          <div ref={box} style={{ marginTop: '8px' }}>
            {ScrollPanelGroup ? (
              <ScrollPanelGroup
                // @ts-expect-error Steam's component takes the props of Focusable; the types list only children
                focusable
                onButtonDown={onButtonDown}
                style={{ maxHeight: '50vh', overflowY: 'auto' }}
              >
                <pre style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere', fontSize: '0.7rem', margin: 0 }}>
                  {log!.text}
                </pre>
              </ScrollPanelGroup>
            ) : (
              <Focusable
                onActivate={() => {}}
                onButtonDown={onButtonDown}
                style={{ maxHeight: '50vh', overflowY: 'auto' }}
              >
                <pre style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere', fontSize: '0.7rem', margin: 0 }}>
                  {log!.text}
                </pre>
              </Focusable>
            )}
          </div>
        </>
      )}
    </ConfirmModal>
  );
};

export default PluginLogModal;
