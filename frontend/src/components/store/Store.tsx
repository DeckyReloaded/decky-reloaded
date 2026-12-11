import {
  DialogButton,
  Dropdown,
  DropdownOption,
  Focusable,
  PanelSectionRow,
  SteamSpinner,
  Tabs,
  TextField,
  findModule,
} from '@decky/ui';
import { tabsClasses } from '@decky/ui-esm';
import { Dispatch, FC, SetStateAction, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';

import logo from '../../../assets/plugin_store.png';
import Logger from '../../logger';
import { sortPlugins, sourceLabel, storeEntries } from '../../sources/sources';
import { findInSteam } from '../../steam-ui';
import { SortDirections, SortOptions, SourceLoadResult, getOrigins, loadSources } from '../../store';
import { useDeckyState } from '../DeckyState';
import ExternalLink from '../ExternalLink';
import PluginCard from './PluginCard';

const logger = new Logger('Store');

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

  // const filterOptions = useMemo((): DropdownOption[] => [{ data: 1, label: 'All' }], []);
  const [selectedSort, setSort] = useState<[SortOptions, SortDirections]>(dropdownSortOptions[0].data);
  // const [selectedFilter, setFilter] = useState<number>(filterOptions[0].data);
  const [searchFieldValue, setSearchValue] = useState<string>('');
  const [lists, setLists] = useState<SourceLoadResult['lists'] | null>(null);
  // null until they are read: the store would show other entries for installed plugins first
  const [origins, setOrigins] = useState<{ value: unknown } | null>(null);
  const [loadErrors, setLoadErrors] = useState<SourceLoadResult['errors']>([]);
  const [retryCount, setRetryCount] = useState(0);
  const { installedPlugins, updates } = useDeckyState();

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
      <style>{`
              .deckyStoreCardInstallContainer > .Panel {
                padding: 0;
              }
            `}</style>
      {/* This should be used once filtering is added

      <PanelSectionRow>
        <Focusable style={{ display: 'flex', maxWidth: '100%' }}>
          <div
            style={{
              display: 'flex',
              flexDirection: 'column',
              width: '47.5%',
            }}
          >
            <span className="DialogLabel">{t("Store.store_sort.label")}</span>
            <Dropdown
              menuLabel={t("Store.store_sort.label") as string}
              rgOptions={dropdownSortOptions}
              strDefaultLabel={t("Store.store_sort.label_def") as string}
              selectedOption={selectedSort}
              onChange={(e) => setSort(e.data)}
            />
          </div>
          <div
            style={{
              display: 'flex',
              flexDirection: 'column',
              width: '47.5%',
              marginLeft: 'auto',
            }}
          >
            <span className="DialogLabel">{t("Store.store_filter.label")}</span>
            <Dropdown
              menuLabel={t("Store.store_filter.label")}
              rgOptions={filterOptions}
              strDefaultLabel={t("Store.store_filter.label_def")}
              selectedOption={selectedFilter}
              onChange={(e) => setFilter(e.data)}
            />
          </div>
        </Focusable>
      </PanelSectionRow>
      <div style={{ justifyContent: 'center', display: 'flex' }}>
        <Focusable style={{ display: 'flex', alignItems: 'center', width: '96%' }}>
          <div style={{ width: '100%' }}>
            <TextField label={t("Store.store_search.label")} value={searchFieldValue} onChange={(e) => setSearchValue(e.target.value)} />
          </div>
        </Focusable>
      </div>
      */}
      <PanelSectionRow>
        <Focusable style={{ display: 'flex', maxWidth: '100%' }}>
          <div
            style={{
              display: 'flex',
              flexDirection: 'column',
              minWidth: '100%',
              maxWidth: '100%',
            }}
          >
            <span className="DialogLabel">{t('Store.store_sort.label')}</span>
            <Dropdown
              menuLabel={t('Store.store_sort.label') as string}
              rgOptions={dropdownSortOptions}
              strDefaultLabel={t('Store.store_sort.label_def') as string}
              selectedOption={selectedSort}
              onChange={(e) => setSort(e.data)}
            />
          </div>
        </Focusable>
      </PanelSectionRow>
      <div style={{ justifyContent: 'center', display: 'flex' }}>
        <Focusable style={{ display: 'flex', alignItems: 'center', width: '100%' }}>
          <div style={{ width: '100%' }}>
            <TextField
              label={t('Store.store_search.label')}
              value={searchFieldValue}
              onChange={(e) => setSearchValue(e.target.value)}
            />
          </div>
        </Focusable>
      </div>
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
          pluginList
            .filter(({ plugin }) => {
              return (
                plugin.name.toLowerCase().includes(searchFieldValue.toLowerCase()) ||
                plugin.description.toLowerCase().includes(searchFieldValue.toLowerCase()) ||
                plugin.author.toLowerCase().includes(searchFieldValue.toLowerCase()) ||
                plugin.tags.some((tag: string) => tag.toLowerCase().includes(searchFieldValue.toLowerCase()))
              );
            })
            .map(({ plugin, repo, installed, otherAuthor }) => (
              <PluginCard
                key={`${plugin.source}_${plugin.id}_${plugin.name}`}
                storePlugin={plugin}
                lists={lists ?? []}
                repo={repo}
                installedPlugin={installedPlugins.find((p) => p.name === installed)}
                otherAuthor={otherAuthor}
              />
            ))
        )}
      </div>
    </>
  );
};

const AboutTab: FC<{}> = () => {
  const { t } = useTranslation();

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
      }}
    >
      <style>{`
              .deckyStoreAboutHeader {
                font-size: 24px;
                font-weight: 600;
                margin-top: 20px;
              }
            `}</style>
      <img
        src={logo}
        style={{
          width: '256px',
          height: 'auto',
          alignSelf: 'center',
        }}
      />
      <span className="deckyStoreAboutHeader">Testing</span>
      <span>
        {t('Store.store_testing_cta')}{' '}
        <ExternalLink
          href="https://decky.xyz/testing"
          target="_blank"
          style={{
            textDecoration: 'none',
          }}
        >
          decky.xyz/testing
        </ExternalLink>
      </span>
      <span className="deckyStoreAboutHeader">{t('Store.store_contrib.label')}</span>
      <span>{t('Store.store_contrib.desc')}</span>
      <span className="deckyStoreAboutHeader">{t('Store.store_source.label')}</span>
      <span>{t('Store.store_source.desc')}</span>
    </div>
  );
};

export default StorePage;
