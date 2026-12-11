import {
  DialogBody,
  DialogButton,
  Dropdown,
  DropdownOption,
  Field,
  Focusable,
  SteamSpinner,
  Tabs,
  TextField,
  findModule,
} from '@decky/ui';
import { tabsClasses } from '@decky/ui-esm';
import { Dispatch, FC, ReactNode, SetStateAction, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useGithub } from '../../hooks/useGithub';
import Logger from '../../logger';
import { StoreEntry, sortPlugins, sourceLabel, storeEntries } from '../../sources/sources';
import { findInSteam } from '../../steam-ui';
import { SortDirections, SortOptions, SourceLoadResult, getOrigins, loadSources } from '../../store';
import { useDeckyState } from '../DeckyState';
import { connectGithub } from '../modals/GithubConnectModal';
import PluginRow from './PluginRow';

const logger = new Logger('Store');

// Not names of categories: those come from a list and are never empty
const ALL = 0;
const OTHER = 1;

const StorePage: FC<{}> = () => {
  const [currentTabRoute, setCurrentTabRoute] = useState<string>('browse');
  const [pluginCount, setPluginCount] = useState<number | null>(null);
  const tabCountClass = useMemo(
    () =>
      findInSteam<string>('store-tab-count', [
        () => tabsClasses.TabCount,
        () => findModule((m) => m?.TabCount && m?.TabTitle)?.TabCount,
      ]),
    [],
  );

  const { t } = useTranslation();

  return (
    <>
      <div
        style={{
          marginTop: '40px',
          height: 'calc( 100% - 40px )',
          background: '#0005',
        }}
      >
        <Tabs
          activeTab={currentTabRoute}
          onShowTab={(tabId: string) => {
            setCurrentTabRoute(tabId);
          }}
          tabs={[
            {
              title: t('Store.store_tabs.title'),
              content: <BrowseTab setPluginCount={setPluginCount} />,
              id: 'browse',
              renderTabAddon: () => <span className={tabCountClass}>{pluginCount}</span>,
            },
            {
              title: t('Store.store_tabs.about'),
              content: <AboutTab />,
              id: 'about',
            },
          ]}
        />
      </div>
    </>
  );
};

const BrowseTab: FC<{ setPluginCount: Dispatch<SetStateAction<number | null>> }> = ({ setPluginCount }) => {
  const { t } = useTranslation();

  const dropdownSortOptions = useMemo(
    (): DropdownOption[] => [
      // ascending and descending order are the wrong way around for the alphabetical sort
      // this is because it was initially done incorrectly for i18n and 'fixing' it would
      // make all the translations incorrect
      { data: [SortOptions.name, SortDirections.ascending], label: t('Store.store_tabs.alph_desc') },
      { data: [SortOptions.name, SortDirections.descending], label: t('Store.store_tabs.alph_asce') },
      { data: [SortOptions.date, SortDirections.ascending], label: t('Store.store_tabs.date_asce') },
      { data: [SortOptions.date, SortDirections.descending], label: t('Store.store_tabs.date_desc') },
      { data: [SortOptions.downloads, SortDirections.descending], label: t('Store.store_tabs.downloads_desc') },
      { data: [SortOptions.downloads, SortDirections.ascending], label: t('Store.store_tabs.downloads_asce') },
    ],
    [],
  );

  const [selectedSort, setSort] = useState<[SortOptions, SortDirections]>(dropdownSortOptions[0].data);
  const [category, setCategory] = useState<string | number>(ALL);
  const [searchFieldValue, setSearchValue] = useState<string>('');
  const [lists, setLists] = useState<SourceLoadResult['lists'] | null>(null);
  // null until they are read: the store would show other entries for installed plugins first
  const [origins, setOrigins] = useState<{ value: unknown } | null>(null);
  const [loadErrors, setLoadErrors] = useState<SourceLoadResult['errors']>([]);
  const [retryCount, setRetryCount] = useState(0);
  const { installedPlugins, updates } = useDeckyState();
  const github = useGithub();

  useEffect(() => {
    getOrigins()
      .catch(() => null)
      .then((value) => setOrigins({ value }));
  }, [installedPlugins]);

  const pluginList = useMemo(() => {
    if (!lists || !origins) return null;
    const entries = storeEntries(
      lists,
      installedPlugins.map((p) => p.name),
      origins.value,
      updates,
    );
    const byPlugin = new Map(entries.map((entry) => [entry.plugin, entry]));
    return sortPlugins([...byPlugin.keys()], selectedSort[0], selectedSort[1]).map((plugin) => byPlugin.get(plugin)!);
  }, [lists, origins, installedPlugins, updates, selectedSort]);

  const categoryOptions = useMemo((): DropdownOption[] => {
    const names = [...new Set((pluginList ?? []).map((entry) => entry.category))];
    const options = names
      .filter((name): name is string => !!name)
      .map((name) => ({ data: name, label: t(`Store.category.names.${name}`, { defaultValue: name }) as string }))
      .sort((a, b) => a.label.localeCompare(b.label));
    return [
      { data: ALL, label: t('Store.category.all') },
      ...options,
      ...(options.length > 0 && names.includes(undefined) ? [{ data: OTHER, label: t('Store.category.other') }] : []),
    ];
  }, [pluginList]);

  const shown = useMemo(() => {
    const search = searchFieldValue.trim().toLowerCase();
    return (pluginList ?? []).filter(
      (entry) =>
        (category === ALL || (entry.category ?? OTHER) === category) &&
        [entry.plugin.name, entry.plugin.description, entry.plugin.author, ...entry.plugin.tags].some((text) =>
          text.toLowerCase().includes(search),
        ),
    );
  }, [pluginList, searchFieldValue, category]);

  useEffect(() => setPluginCount(pluginList?.length ?? null), [pluginList, setPluginCount]);

  useEffect(() => {
    const controller = new AbortController();
    setLists(null);
    setLoadErrors([]);
    (async () => {
      try {
        const res = await loadSources(selectedSort[0], selectedSort[1], retryCount > 0);
        if (controller.signal.aborted) return;
        logger.debug('got data!', res);
        res.errors.forEach(({ source, error }) => logger.error(`Failed to load plugin source ${source.url}`, error));
        setLoadErrors(res.errors);
        setLists(res.lists);
      } catch (error) {
        if (controller.signal.aborted) return;
        logger.error('Failed to load the plugin sources', error);
        setLoadErrors([
          { source: { url: '', enabled: true }, error: error instanceof Error ? error : new Error(String(error)) },
        ]);
        setLists([]);
      }
    })();
    return () => controller.abort();
  }, [selectedSort, retryCount]);

  return (
    <>
      <Focusable
        flow-children="row"
        style={{ display: 'flex', alignItems: 'flex-start', gap: '10px', marginBottom: '12px' }}
      >
        <div style={{ flex: 2 }}>
          <TextField
            label={t('Store.store_search.label')}
            value={searchFieldValue}
            onChange={(e) => setSearchValue(e.target.value)}
          />
        </div>
        <div style={{ flex: 1, minWidth: 0 }}>
          <div className="DialogLabel">{t('Store.store_sort.label')}</div>
          <Dropdown
            menuLabel={t('Store.store_sort.label')}
            rgOptions={dropdownSortOptions}
            strDefaultLabel={t('Store.store_sort.label_def')}
            selectedOption={selectedSort}
            onChange={(e) => setSort(e.data)}
          />
        </div>
        <div style={{ flex: 1, minWidth: 0 }}>
          <div className="DialogLabel">{t('Store.category.label')}</div>
          <Dropdown
            menuLabel={t('Store.category.label')}
            rgOptions={categoryOptions}
            selectedOption={category}
            onChange={(e) => setCategory(e.data)}
          />
        </div>
        {github && !github.connected && (
          <div>
            <div className="DialogLabel">GitHub</div>
            <DialogButton onClick={connectGithub} style={{ minWidth: 0, width: 'auto' }}>
              {t('Github.connect')}
            </DialogButton>
          </div>
        )}
      </Focusable>
      <div>
        {loadErrors.length > 0 && (
          <div role="alert" style={{ padding: '20px', textAlign: 'center' }}>
            {loadErrors.map(({ source }) => (
              <p key={source.url} style={{ margin: '0 0 10px' }}>
                {source.url
                  ? t('Store.errors.source_failed', { source: sourceLabel(source.url) })
                  : t('Store.errors.load_failed')}
              </p>
            ))}
            <DialogButton onClick={() => setRetryCount((count) => count + 1)}>{t('Store.retry')}</DialogButton>
          </div>
        )}
        {!pluginList ? (
          <div style={{ height: '100%' }}>
            <SteamSpinner background="transparent" />
          </div>
        ) : (
          <Rows key={JSON.stringify([searchFieldValue, category, selectedSort])} entries={shown}>
            {({ plugin, repo, installed, otherAuthor }) => (
              <PluginRow
                key={`${plugin.source}_${plugin.id}_${plugin.name}`}
                storePlugin={plugin}
                lists={lists ?? []}
                repo={repo}
                installedPlugin={installedPlugins.find((p) => p.name === installed)}
                otherAuthor={otherAuthor}
                update={installed && !otherAuthor ? updates?.get(installed) : undefined}
              />
            )}
          </Rows>
        )}
      </div>
    </>
  );
};

// A list of a thousand plugins, drawn a part at a time: more is added before the end comes into sight.
const PART = 40;
const Rows: FC<{ entries: StoreEntry[]; children(entry: StoreEntry): ReactNode }> = ({ entries, children }) => {
  const { t } = useTranslation();
  const [count, setCount] = useState(PART);
  const end = useRef<HTMLDivElement>(null);
  const more = count < entries.length;

  useEffect(() => {
    const Observer = end.current?.ownerDocument.defaultView?.IntersectionObserver;
    if (!end.current || !Observer) return;
    const observer = new Observer(([{ isIntersecting }]) => isIntersecting && setCount((count) => count + PART));
    observer.observe(end.current);
    return () => observer.disconnect();
  }, [count, more]);

  if (entries.length === 0)
    return <div style={{ padding: '20px', textAlign: 'center' }}>{t('Store.nothing_found')}</div>;
  return (
    <>
      {entries.slice(0, count).map(children)}
      {more && (
        <div style={{ position: 'relative' }}>
          <div
            ref={end}
            style={{ position: 'absolute', bottom: 0, height: '1500px', width: '1px', pointerEvents: 'none' }}
          />
        </div>
      )}
    </>
  );
};

const AboutTab: FC<{}> = () => {
  const { t } = useTranslation();
  return (
    <DialogBody style={{ maxWidth: '800px', margin: '0 auto' }}>
      {(['sources', 'safety', 'adding'] as const).map((part) => (
        <Field
          key={part}
          focusable
          label={t(`Store.about.${part}.label`)}
          description={t(`Store.about.${part}.desc`)}
        />
      ))}
    </DialogBody>
  );
};

export default StorePage;
