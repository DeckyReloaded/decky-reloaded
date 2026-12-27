import { DialogButton, Field } from '@decky/ui';
import { FC, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { now } from '../../../DeckyErrorBoundary';
import { useDeckyState } from '../../../DeckyState';

/** Versions, plugins and logs into one file in ~/homebrew/logs; nothing is sent (docs/design/report.md). */
const ReportField: FC = () => {
  const { t } = useTranslation();
  const { versionInfo } = useDeckyState();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [path, setPath] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);

  // the button goes away with the saved file, so a pad would be left on nothing: the field takes its place
  useEffect(() => {
    if (path) box.current?.querySelector<HTMLElement>('[tabindex]')?.focus();
  }, [path]);

  const save = async () => {
    setBusy(true);
    setFailed(false);
    try {
      // not the host name: the file is meant to be passed on
      const info = await SteamClient.System.GetSystemInfo();
      const text = [
        `DeckyReloaded ${versionInfo?.current ?? '?'} (${versionInfo?.repo ?? '?'}#${versionInfo?.gitBranch ?? '?'})`,
        `Steam ${info.nSteamVersion} (${info.sSteamBuildDate})`,
        `Kernel ${info.sKernelVersion}, BIOS ${info.sBIOSVersion}`,
        `${info.sCPUName}, ${info.sVideoCardName} ${info.sVideoDriverVersion}`,
      ].join('\n');
      setPath(await DeckyBackend.call<[string, string], string>('drl/save_full_report', now(), text));
    } catch (e) {
      console.error('Could not save the report', e);
      setFailed(true);
    }
    setBusy(false);
  };

  return (
    // Steam gives a field its gap only when another one is right before it
    <div ref={box} style={{ marginTop: '6px' }}>
      <Field
        label={t('SettingsGeneralIndex.report.label')}
        description={
          path
            ? t('SettingsGeneralIndex.report.saved', { path })
            : t(failed ? 'SettingsGeneralIndex.report.failed' : 'SettingsGeneralIndex.report.desc')
        }
        focusable={!!path}
      >
        {!path && (
          <DialogButton disabled={busy} onClick={save}>
            {t('SettingsGeneralIndex.report.save')}
          </DialogButton>
        )}
      </Field>
    </div>
  );
};

export default ReportField;
