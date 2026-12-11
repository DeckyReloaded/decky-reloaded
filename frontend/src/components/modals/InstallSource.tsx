import { FC } from 'react';
import { useTranslation } from 'react-i18next';

import { placeOfArtifact, repoOfUrl, sourceLabel } from '../../sources/sources';
import { InstallDetails } from '../../store';

// Where a plugin about to be installed comes from, and what it takes the place of when that is from somewhere else.
const InstallSource: FC<{ details: InstallDetails }> = ({ details: { artifact, source, replaces } }) => {
  const { t } = useTranslation();
  const place = placeOfArtifact(artifact);
  const label = source ? sourceLabel(source) : place ? null : t('PluginSource.zip');
  return (
    <div style={{ fontSize: '0.8rem', color: '#dcdedf', marginTop: '10px' }}>
      {label && <div>{t('PluginCard.plugin_source', { source: label })}</div>}
      {place && <div>{t('PluginSource.downloaded_from', { place })}</div>}
      {replaces && (
        <div role="alert" style={{ color: '#fee75c', marginTop: '10px' }}>
          <div style={{ fontWeight: 'bold' }}>
            {'repo' in replaces ? t('PluginSource.author_changes') : t('PluginSource.source_changes')}
          </div>
          <div>
            {t('PluginSource.installed_from', {
              place: 'repo' in replaces ? replaces.repo : placeOfArtifact(replaces.artifact) ?? t('PluginSource.zip'),
            })}
          </div>
          <div>{t('PluginSource.new_from', { place: 'repo' in replaces ? repoOfUrl(artifact) : label })}</div>
        </div>
      )}
    </div>
  );
};

export default InstallSource;
