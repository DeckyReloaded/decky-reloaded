import { FC, ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  FaBan,
  FaDownload,
  FaExchangeAlt,
  FaExclamationTriangle,
  FaFileArchive,
  FaListUl,
  FaMicrochip,
  FaPlusCircle,
  FaQuestionCircle,
  FaShieldAlt,
  FaSlidersH,
  FaStore,
} from 'react-icons/fa';

import {
  PluginOrigin,
  blockReason,
  placeOfArtifact,
  repoOfUrl,
  sourceLabel,
  updatesElsewhere,
  wantsMore,
} from '../../sources/sources';
import { BlockReason, CheckedPlugin, PluginInfo } from '../../store';

export const WARNING = '#fee75c';

// A text that starts with a value, such as a resource's name in lower case, starts a sentence all the same
const sentence = (text: string) => text.charAt(0).toLocaleUpperCase() + text.slice(1);

export const FactLine: FC<{ icon: ReactNode; color?: string; children: ReactNode }> = ({ icon, color, children }) => (
  <div style={{ display: 'flex', gap: '10px', marginTop: '8px', color: color ?? '#dcdedf', fontSize: '0.8rem' }}>
    <span style={{ flexShrink: 0, marginTop: '2px' }}>{icon}</span>
    <div style={{ overflowWrap: 'anywhere' }}>{children}</div>
  </div>
);

// On the list of harmful plugins. The reason is in the user's language or in English.
export const BlockedLine: FC<{ reason: BlockReason }> = ({ reason }) => {
  const { t, i18n } = useTranslation();
  return (
    <FactLine icon={<FaBan />} color="#ff6b6b">
      {t('PluginFacts.blocked')} {blockReason(reason, i18n.language)}
    </FactLine>
  );
};

// "DeckyHub", "github.com/owner/name" or undefined for a file
export const originPlace = (origin: PluginOrigin) =>
  origin.source ? sourceLabel(origin.source) : placeOfArtifact(origin.artifact);

interface PluginFactsProps {
  info: PluginInfo & Partial<CheckedPlugin>;
  outside?: boolean; // the user's own file or address
}

// What is known about a plugin: before it is installed and, with fewer lines, in "Information" of an installed one.
const PluginFacts: FC<PluginFactsProps> = ({ info, outside }) => {
  const { t } = useTranslation();
  const { artifact, source, replaces, installed, installedFrom, downloads, permissions } = info;
  const zip = t('PluginSource.zip');
  const place = artifact && placeOfArtifact(artifact);
  // A source that is the plugin's own repo is named once, not "github.com/X · github.com/X"
  const from = artifact && ([...new Set([source && sourceLabel(source), place])].filter(Boolean).join(' · ') || zip);
  const permissionName = (permission: string) =>
    // t('PluginFacts.permission.hardware')
    // t('PluginFacts.permission.network')
    // t('PluginFacts.permission.games')
    // An unknown one is shown as it is written, so an old loader does not hide a new permission
    t(`PluginFacts.permission.${permission}`, { defaultValue: permission });
  const uses = permissions?.map(permissionName);
  const resourceName = (resource: string) =>
    // t('PluginFacts.resource.tdp')
    // t('PluginFacts.resource.fan')
    // t('PluginFacts.resource.brightness')
    // t('PluginFacts.resource.rgb')
    // t('PluginFacts.resource.launch_options')
    t(`PluginFacts.resource.${resource}`, { defaultValue: resource });
  // Only of an update: in "Information" there is nothing to compare with
  const more = installed && artifact ? wantsMore({ ...info, artifact, source: source ?? null, installed }) : null;
  // Information only while permissions are not enforced: no question, no warning colour (decided 2026-12-12)
  const undeclared = !!installed?.permissions && !permissions;
  const updates = updatesElsewhere(info.updates, artifact, source);
  const oldPlace = installedFrom && (originPlace(installedFrom) ?? zip);
  return (
    <div>
      {info.blocked !== undefined && info.blocked !== null && <BlockedLine reason={info.blocked} />}
      {outside && (
        <FactLine icon={<FaExclamationTriangle />} color={WARNING}>
          {t('PluginFacts.outside')}
        </FactLine>
      )}
      {from && (
        <FactLine icon={source || place ? <FaStore /> : <FaFileArchive />}>
          {t('PluginCard.plugin_source', { source: from })}
          {info.checksum === 'missing' && ` · ${t('PluginCard.plugin_no_checksum')}`}
        </FactLine>
      )}
      {uses?.length !== 0 && (
        <FactLine icon={uses ? <FaListUl /> : <FaQuestionCircle />}>
          {uses
            ? t('PluginFacts.uses', { list: uses.join(', ') })
            : undeclared
              ? t('PluginFacts.undeclared')
              : t('PluginFacts.uses_unknown')}
        </FactLine>
      )}
      {!!info.resources?.length && (
        <FactLine icon={<FaSlidersH />}>
          {t('PluginFacts.changes', { list: info.resources.map(resourceName).join(', ') })}
        </FactLine>
      )}
      {Object.entries(info.shared ?? {}).map(([resource, names]) => (
        <FactLine key={resource} icon={<FaExclamationTriangle />} color={WARNING}>
          {sentence(t('PluginFacts.shared', { resource: resourceName(resource), names: names.join(', ') }))}
        </FactLine>
      ))}
      {info.needs && (
        <FactLine icon={<FaExclamationTriangle />} color={WARNING}>
          {t('PluginFacts.needs', info.needs)}
        </FactLine>
      )}
      {!!more?.permissions.length && (
        <FactLine icon={<FaPlusCircle />} color={WARNING}>
          {t('PluginFacts.new_permissions', { list: more.permissions.map(permissionName).join(', ') })}
        </FactLine>
      )}
      {info.root && (
        <FactLine icon={<FaShieldAlt />} color={WARNING}>
          {t('PluginFacts.root')}
        </FactLine>
      )}
      {updates &&
        (more?.updates && installed?.updates ? (
          <FactLine icon={<FaExchangeAlt />} color={WARNING}>
            {t('PluginFacts.updates_change', {
              place: sourceLabel(updates),
              before: sourceLabel(installed.updates),
            })}
          </FactLine>
        ) : (
          <FactLine icon={<FaStore />} color={more?.updates ? WARNING : undefined}>
            {t('PluginFacts.updates_also', { place: sourceLabel(updates) })}
          </FactLine>
        ))}
      {!info.fits && (
        <FactLine icon={<FaMicrochip />} color={WARNING}>
          {t('PluginFacts.arch', { arch: info.arch.join(', '), device: info.device })}
        </FactLine>
      )}
      {!!downloads?.count && (
        <FactLine icon={<FaDownload />}>
          {t('PluginFacts.downloads', { count: downloads.count, hosts: downloads.hosts.join(', ') })}
        </FactLine>
      )}
      {info.same_folder && (
        <FactLine icon={<FaExchangeAlt />} color={WARNING}>
          <div role="alert">
            {info.same_folder.name === null
              ? t('PluginFacts.same_folder_unknown')
              : info.same_folder.version
                ? t('PluginFacts.same_folder', info.same_folder)
                : t('PluginFacts.same_folder_no_version', { name: info.same_folder.name })}
          </div>
        </FactLine>
      )}
      {replaces ? (
        <FactLine icon={<FaExchangeAlt />} color={WARNING}>
          <div role="alert">
            <div style={{ fontWeight: 'bold' }}>
              {'repo' in replaces ? t('PluginSource.author_changes') : t('PluginSource.source_changes')}
            </div>
            <div>
              {t('PluginSource.installed_from', {
                place: 'repo' in replaces ? replaces.repo : placeOfArtifact(replaces.artifact) ?? zip,
              })}
            </div>
            <div>
              {t('PluginSource.new_from', {
                place: 'repo' in replaces ? repoOfUrl(artifact) : source && sourceLabel(source),
              })}
            </div>
          </div>
        </FactLine>
      ) : (
        outside &&
        installed && (
          <FactLine icon={<FaExchangeAlt />} color={WARNING}>
            {t(oldPlace ? 'PluginFacts.replaces_from' : 'PluginFacts.replaces', {
              name: info.name,
              version: installed.version ?? '',
              place: oldPlace,
            })}
          </FactLine>
        )
      )}
    </div>
  );
};

export default PluginFacts;
