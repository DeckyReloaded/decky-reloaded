import { DialogButton, Field } from '@decky/ui';
import { FC, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaFileArchive, FaLink } from 'react-icons/fa';

import Logger from '../../../../logger';
import { httpsUrl, isHttpUrl } from '../../../../sources/sources';
import { installFromURL } from '../../../../store';
import { getSetting } from '../../../../utils/settings';
import { FileSelectionType } from '../../../modals/filepicker';
import UrlField from './UrlField';

const logger = new Logger('InstallFromFile');

const installFromZip = async () => {
  const path = await getSetting<string>('user_info.user_home', '');
  if (path === '') {
    logger.error('The default path has not been found!');
    return;
  }
  DeckyPluginLoader.openFilePicker(FileSelectionType.FILE, path, true, true, undefined, ['zip'], false, false).then(
    (val) => installFromURL(`file://${val.path}`),
  );
};

// The install window warns about these, so there is no question before it.
const InstallFromFile: FC = () => {
  const [pluginURL, setPluginURL] = useState('');
  const { t } = useTranslation();

  return (
    <>
      <Field
        label={t('SettingsDeveloperIndex.third_party_plugins.label_zip')}
        icon={<FaFileArchive style={{ display: 'block' }} />}
      >
        <DialogButton onClick={installFromZip}>
          {t('SettingsDeveloperIndex.third_party_plugins.button_zip')}
        </DialogButton>
      </Field>
      <UrlField
        label={t('SettingsDeveloperIndex.third_party_plugins.label_url')}
        icon={<FaLink style={{ display: 'block' }} />}
        button={t('SettingsDeveloperIndex.third_party_plugins.button_install')}
        value={pluginURL}
        disabled={!isHttpUrl(httpsUrl(pluginURL))}
        onChange={setPluginURL}
        onSubmit={() => installFromURL(httpsUrl(pluginURL))}
      />
    </>
  );
};

export default InstallFromFile;
