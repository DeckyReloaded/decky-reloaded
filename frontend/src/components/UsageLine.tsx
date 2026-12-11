import { FC } from 'react';
import { useTranslation } from 'react-i18next';

import { useMemory } from '../utils/hooks/useMemory';
import { useSetting } from '../utils/hooks/useSetting';
import { megabytes } from '../utils/megabytes';
import { useDeckyState } from './DeckyState';

const Line: FC = () => {
  const { t } = useTranslation();
  const { plugins } = useDeckyState();
  const memory = useMemory();
  return (
    <div style={{ padding: '0 16px 12px', fontSize: '0.8rem', color: '#a7abb3' }}>
      {t('Usage.line', { plugins: plugins.length, memory: memory ? megabytes(memory.total) : '—' })}
    </div>
  );
};

// In the Quick Access menu, when the user turned it on. Nothing is read while it is off.
const UsageLine: FC = () => {
  const [shown] = useSetting<boolean>('usageInQuickAccess', false);
  return shown ? <Line /> : null;
};

export default UsageLine;
