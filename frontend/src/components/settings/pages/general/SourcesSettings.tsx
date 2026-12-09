import { DialogButton, Field, Focusable, TextField, Toggle, showModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaArrowDown, FaArrowUp, FaTrash } from 'react-icons/fa';

import { isHttpUrl, sourceLabel } from '../../../../sources/sources';
import { SourceEntry, getSources, saveSources } from '../../../../store';
import { WarnThirdPartyType } from '../../../../utils/globalTypes';
import { useSetting } from '../../../../utils/hooks/useSetting';
import { setSetting } from '../../../../utils/settings';
import WarnThirdParty from '../../../modals/WarnThirdParty';

const iconButton = { minWidth: '40px', width: '40px', height: '40px', padding: '10px 12px' };

const SourcesSettings: FC = () => {
  const { t } = useTranslation();
  const [sources, setSources] = useState<SourceEntry[]>([]);
  const [newUrl, setNewUrl] = useState('');
  const [acceptedWarning, setAcceptedWarning] = useSetting<boolean>('store_select.warn.third_party', false);
  const movable = sources.filter((s) => !s.legacy).length;

  useEffect(() => {
    getSources().then(setSources);
  }, []);

  const save = async (list: SourceEntry[]) => {
    setSources(list);
    await saveSources(list);
  };

  const move = (index: number, by: number) => {
    const list = [...sources];
    [list[index], list[index + by]] = [list[index + by], list[index]];
    save(list);
  };

  const remove = async (source: SourceEntry) => {
    if (source.legacy) {
      // The legacy entry comes from the old custom store setting: switch that setting back to default.
      await setSetting('store', 0);
      setSources(await getSources());
    } else {
      save(sources.filter((s) => s !== source));
    }
  };

  const add = () => {
    const url = newUrl.trim();
    if (!isHttpUrl(url) || sources.some((s) => s.url === url)) return;
    showModal(
      <WarnThirdParty
        type={WarnThirdPartyType.REPO}
        seconds={acceptedWarning ? 0 : 5}
        onOK={() => {
          setAcceptedWarning(true);
          setNewUrl('');
          // New sources go before the legacy entry, which always stays last.
          const at = sources.filter((s) => !s.legacy).length;
          save([...sources.slice(0, at), { url, enabled: true }, ...sources.slice(at)]);
        }}
        onCancel={() => {}}
      />,
    );
  };

  return (
    <>
      {sources.map((source, index) => (
        <Field
          key={source.url}
          label={sourceLabel(source.url)}
          description={source.legacy ? `${source.url} (${t('SourcesSettings.legacy')})` : source.url}
          childrenContainerWidth="max"
        >
          <Focusable style={{ display: 'flex', alignItems: 'center', gap: '8px', marginLeft: 'auto' }}>
            {!source.legacy && (
              <>
                <DialogButton style={iconButton} disabled={index === 0} onClick={() => move(index, -1)}>
                  <FaArrowUp />
                </DialogButton>
                <DialogButton style={iconButton} disabled={index >= movable - 1} onClick={() => move(index, 1)}>
                  <FaArrowDown />
                </DialogButton>
              </>
            )}
            {!source.builtin && (
              <DialogButton style={iconButton} onClick={() => remove(source)}>
                <FaTrash />
              </DialogButton>
            )}
            {!source.legacy && (
              <Toggle
                value={source.enabled}
                onChange={(enabled) => save(sources.map((s) => (s === source ? { ...s, enabled } : s)))}
              />
            )}
          </Focusable>
        </Field>
      ))}
      <Field
        label={t('SourcesSettings.add_label')}
        description={
          <TextField
            label={t('SourcesSettings.url_label')}
            value={newUrl}
            onChange={(e) => setNewUrl(e?.target.value ?? '')}
          />
        }
      >
        <DialogButton disabled={!isHttpUrl(newUrl.trim())} onClick={add}>
          {t('SourcesSettings.add_button')}
        </DialogButton>
      </Field>
    </>
  );
};

export default SourcesSettings;
