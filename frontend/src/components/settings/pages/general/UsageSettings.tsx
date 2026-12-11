import { Field, ToggleField } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useMemory } from '../../../../utils/hooks/useMemory';
import { useSetting } from '../../../../utils/hooks/useSetting';
import { megabytes } from '../../../../utils/megabytes';

const UsageSettings: FC = () => {
  const { t } = useTranslation();
  const memory = useMemory();
  const [disk, setDisk] = useState<number | null>(null);
  const [shown, setShown] = useSetting<boolean>('usageInQuickAccess', false);

  useEffect(() => {
    DeckyBackend.call<[], number>('drl/disk')
      .then(setDisk)
      .catch((error) => console.error('Failed to read the disk usage', error));
  }, []);

  return (
    <>
      <Field label={t('Usage.memory.label')} description={t('Usage.memory.desc')} focusable={true}>
        {memory ? megabytes(memory.total) : '—'}
      </Field>
      <Field label={t('Usage.disk.label')} description={t('Usage.disk.desc')} focusable={true}>
        {disk === null ? '—' : megabytes(disk)}
      </Field>
      <ToggleField
        label={t('Usage.quick_access.label')}
        description={t('Usage.quick_access.desc')}
        checked={shown}
        onChange={setShown}
      />
    </>
  );
};

export default UsageSettings;
