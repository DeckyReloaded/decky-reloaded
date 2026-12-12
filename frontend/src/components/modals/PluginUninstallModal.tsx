import { ConfirmModal, Spinner, ToggleField } from '@decky/ui';
import { filesize } from 'filesize';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaExclamationCircle } from 'react-icons/fa';

import { uninstallPlugin } from '../../plugin';
import { PluginInfo } from '../../store';
import { uninstallLeft } from '../../utils/install-problems';
import { DeckyState } from '../DeckyState';

interface PluginUninstallModalProps {
  deckyState: DeckyState;
  name: string;
  title: string;
  buttonText: string;
  description: string;
  closeModal?(): void;
}

const PluginUninstallModal: FC<PluginUninstallModalProps> = ({
  name,
  title,
  buttonText,
  description,
  deckyState,
  closeModal,
}) => {
  const [uninstalling, setUninstalling] = useState<boolean>(false);
  // Bytes in its settings, data and logs; null: there are none, or it is not known yet
  const [size, setSize] = useState<number | null>(null);
  const [removeData, setRemoveData] = useState<boolean>(false);
  // Its files outside ~/homebrew it wants deleted with its data
  const [cleanup, setCleanup] = useState<string[]>([]);
  // The same plugin waits in Decky Loader, which uses those files too: they stay
  const [inDecky, setInDecky] = useState<boolean>(false);
  const { t } = useTranslation();

  useEffect(() => {
    DeckyBackend.call<[string], number | null>('drl/plugin_data', name)
      .then(setSize)
      .catch((e) => console.error(`Could not look for the data of ${name}`, e));
    DeckyBackend.call<[string], PluginInfo | null>('drl/plugin_info', name)
      .then((info) => {
        setCleanup(info?.cleanup ?? []);
        setInDecky(!!info?.in_decky);
      })
      .catch((e) => console.error(`Could not look into ${name}`, e));
  }, [name]);

  return (
    <ConfirmModal
      closeModal={closeModal}
      onOK={async () => {
        setUninstalling(true);
        try {
          await (removeData ? uninstallPlugin(name, true) : uninstallPlugin(name));
        } catch (e) {
          console.error(`${name} was not uninstalled completely`, e);
          // the core's reason is English and long: the toast names what is left, the log keeps the reason
          const left = uninstallLeft(e instanceof Error ? e.message : `${e}`);
          DeckyPluginLoader.toaster.toast({
            title: t('PluginUninstall.incomplete', { name }),
            body: left.length
              ? t('PluginUninstall.incomplete_left', { list: left.join(', ') })
              : t('PluginUninstall.incomplete_unknown'),
            icon: <FaExclamationCircle />,
          });
        }
        deckyState.setDisabledPlugins(deckyState.publicState().disabledPlugins.filter((d) => d.name !== name));
        // uninstalling a plugin resets the hidden setting for it server-side
        // we invalidate here so if you re-install it, you won't have an out-of-date hidden filter
        await DeckyPluginLoader.frozenPluginsService.invalidate();
        await DeckyPluginLoader.hiddenPluginsService.invalidate();
        closeModal?.();
      }}
      bOKDisabled={uninstalling}
      bCancelDisabled={uninstalling}
      strTitle={
        <div style={{ display: 'flex', flexDirection: 'row', alignItems: 'center', width: '100%' }}>
          {title}
          {uninstalling && <Spinner width="24px" height="24px" style={{ marginLeft: 'auto' }} />}
        </div>
      }
      strOKButtonText={buttonText}
    >
      {description}
      {size !== null && (
        <div style={{ marginTop: '12px' }}>
          <ToggleField
            label={t('PluginUninstall.remove_data', { size: filesize(size, { standard: 'jedec', round: 0 }) })}
            description={
              !removeData
                ? t('PluginUninstall.kept')
                : cleanup.length
                  ? t(inDecky ? 'PluginUninstall.elsewhere_decky' : 'PluginUninstall.elsewhere_named', {
                      list: cleanup.join(', '),
                    })
                  : t('PluginUninstall.elsewhere')
            }
            checked={removeData}
            disabled={uninstalling}
            bottomSeparator="none"
            onChange={setRemoveData}
          />
        </div>
      )}
    </ConfirmModal>
  );
};

export default PluginUninstallModal;
