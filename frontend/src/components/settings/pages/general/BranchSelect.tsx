import { Dropdown, Field } from '@decky/ui';
import { FunctionComponent } from 'react';
import { useTranslation } from 'react-i18next';

import Logger from '../../../../logger';
import { checkForUpdates } from '../../../../updater';
import { useSetting } from '../../../../utils/hooks/useSetting';

const logger = new Logger('BranchSelect');

// The setting `branch`; Decky's 2 (nightly builds) is not offered here, the core moves it to stable.
enum UpdateBranch {
  Stable,
  Prerelease,
}

const BranchSelect: FunctionComponent<{}> = () => {
  const { t } = useTranslation();
  const tBranches = [t('BranchSelect.update_channel.stable'), t('BranchSelect.update_channel.prerelease')];
  const [selectedBranch, setSelectedBranch] = useSetting<UpdateBranch>('branch', UpdateBranch.Stable);

  return (
    <Field label={t('BranchSelect.update_channel.label')} childrenContainerWidth={'fixed'}>
      <Dropdown
        rgOptions={Object.values(UpdateBranch)
          .filter((branch) => typeof branch == 'number')
          .map((branch) => ({
            label: tBranches[branch as number],
            data: branch,
          }))}
        selectedOption={selectedBranch}
        onChange={async (newVal) => {
          await setSelectedBranch(newVal.data);
          checkForUpdates().catch((e) => DeckyPluginLoader.updateCheckFailed(e));
          logger.log('switching branches!');
        }}
      />
    </Field>
  );
};

export default BranchSelect;
