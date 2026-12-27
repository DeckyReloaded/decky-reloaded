import { DialogButton, Field, Focusable, Toggle, showModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaArrowDown, FaArrowUp, FaTrash } from 'react-icons/fa';

import { isHttpUrl, sourceLabel, sourceUrl } from '../../../../sources/sources';
import { SourceEntry, getSources, loadSources, saveSources } from '../../../../store';
import { useSetting } from '../../../../utils/hooks/useSetting';
import { setSetting } from '../../../../utils/settings';
import WarnThirdParty from '../../../modals/WarnThirdParty';
import UrlField from './UrlField';

const iconButton = { minWidth: '40px', width: '40px', height: '40px', padding: '10px 12px' };

const SourceList: FC = () => {
  const { t } = useTranslation();
  const [sources, setSources] = useState<SourceEntry[]>([]);
  const [newUrl, setNewUrl] = useState('');
  const [acceptedWarning, setAcceptedWarning] = useSetting<boolean>('store_select.warn.third_party', false);
  const movable = sources.filter((s) => !s.legacy).length;

  useEffect(() => {
    getSources().then(setSources);
  }, []);

  // How many plugins each list has; null: it did not answer
  const [counts, setCounts] = useState<Map<string, number | null>>(new Map());
  const enabled = sources
    .filter((s) => s.enabled)
    .map((s) => s.url)
    .sort()
    .join('\n');
  useEffect(() => {
    if (!enabled) return;
    let current = true;
    loadSources()
      .then(({ lists }) => current && setCounts(new Map(lists.map((l) => [l.url, l.plugins?.length ?? null]))))
      .catch((error) => console.error('Failed to load the plugin sources', error));
    return () => {
      current = false;
    };
  }, [enabled]);

  const describe = (source: SourceEntry) => {
    const count = source.enabled ? counts.get(source.url) : undefined;
    const state = [
      count === null && t('SourcesSettings.no_answer'),
      typeof count === 'number' && t('SourcesSettings.plugins', { count }),
      source.legacy && t('SourcesSettings.legacy'),
    ]
      .filter(Boolean)
      .join(' · ');
    // DeckyReloaded's own choice of lists is known by name; for any other the address matters
    return (
      <>
        {!source.builtin && <div>{source.url}</div>}
        {state || (source.builtin && '\u00a0')}
      </>
    );
  };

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
    const url = sourceUrl(newUrl);
    if (!isHttpUrl(url)) return;
    const known = sources.find((s) => s.url === url);
    if (known) {
      setNewUrl('');
      if (!known.enabled) save(sources.map((s) => (s === known ? { ...s, enabled: true } : s)));
      return;
    }
    showModal(
      <WarnThirdParty
        name={sourceLabel(url)}
        seconds={acceptedWarning ? 0 : 5}
        onOK={() => {
          setAcceptedWarning(true);
          setNewUrl('');
          // New sources go before the legacy entry, which always stays last.
          const at = sources.filter((s) => !s.legacy).length;
          save([...sources.slice(0, at), { url, enabled: true }, ...sources.slice(at)]);
        }}
      />,
    );
  };

  return (
    <>
      {sources.map((source, index) => (
        <Field
          key={source.url}
          label={sourceLabel(source.url)}
          description={describe(source)}
          childrenContainerWidth="min"
        >
          <Focusable style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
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
      <UrlField
        label={t('SourcesSettings.add_label')}
        button={t('SourcesSettings.add_button')}
        value={newUrl}
        disabled={!isHttpUrl(sourceUrl(newUrl))}
        onChange={setNewUrl}
        onSubmit={add}
      />
    </>
  );
};

export default SourceList;
