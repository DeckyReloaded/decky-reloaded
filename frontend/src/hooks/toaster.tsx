import type { ToastData, ToastNotification } from '@decky/api';
import { ESteamNotificationAction, Patch, callOriginal, findVar, injectFCTrampoline, replacePatch } from '@decky/ui';

import PluginBoundary from '../components/PluginBoundary';
import Toast from '../components/Toast';
import Logger from '../logger';
import { findInSteam } from '../steam-ui';
import { nextNotificationId } from '../utils/steam-guards';

declare global {
  interface Window {
    __TOASTER_INSTANCE: any;
  }
}

class Toaster extends Logger {
  private toastPatch?: Patch;

  constructor() {
    super('Toaster');

    window.__TOASTER_INSTANCE?.deinit?.();
    window.__TOASTER_INSTANCE = this;

    const ValveToastRenderer = findInSteam('toast-renderer', [
      () => findVar((e) => typeof e == 'function' && e?.toString?.()?.includes('controller:`notification`,method:')),
    ]);
    if (!ValveToastRenderer) return;
    // a throw here would stop the whole loader; without the patch only toasts are not drawn
    try {
      // TODO find a way to undo this if possible?
      const patchedRenderer = injectFCTrampoline(ValveToastRenderer);
      this.toastPatch = replacePatch(patchedRenderer, 'component', (args: any[]) => {
        if (args?.[0]?.group?.decky || args?.[0]?.group?.notifications?.[0]?.decky) {
          return args[0].group.notifications.map((notification: any) => (
            <PluginBoundary quiet>
              <Toast
                toast={notification.data}
                newIndicator={notification.bNewIndicator}
                location={args?.[0]?.location}
              />
            </PluginBoundary>
          ));
        }
        return callOriginal;
      });
    } catch (e) {
      this.error('Toasts are unavailable on this Steam build', e);
      return;
    }

    this.log('Initialized');
  }

  toast(toast: ToastData): ToastNotification {
    if (toast.sound === undefined) toast.sound = 6;
    if (toast.playSound === undefined) toast.playSound = true;
    if (toast.showToast === undefined) toast.showToast = true;
    if (toast.timestamp === undefined) toast.timestamp = new Date();
    if (toast.showNewIndicator === undefined) toast.showNewIndicator = true;
    /* eType 13 
      13: {
        proto: m.mu,
        fnTray: null,
        showToast: !0,
        sound: f.PN.ToastMisc,
        eFeature: l.uX
      }
    */
    let toastData = {
      nNotificationID: nextNotificationId(window.NotificationStore),
      bNewIndicator: toast.showNewIndicator,
      rtCreated: Date.now(),
      eType: toast.eType || 31,
      eSource: 1, // Client
      nToastDurationMS: toast.duration || (toast.duration = 5e3),
      data: toast,
      decky: true,
    };
    let group: any;
    function fnTray(toast: any, tray: any) {
      group = {
        eType: toast.eType,
        notifications: [toast],
      };
      tray.unshift(group);
    }
    const info = {
      showToast: toast.showToast,
      sound: toast.sound,
      playSound: toast.playSound,
      eFeature: 0,
      toastDurationMS: toastData.nToastDurationMS,
      bCritical: toast.critical,
      fnTray,
    };
    const self = this;
    let expirationTimeout: number;
    const toastResult: ToastNotification = {
      data: toast,
      dismiss() {
        // it checks against the id of notifications[0]
        try {
          expirationTimeout && clearTimeout(expirationTimeout);
          group && window.NotificationStore.RemoveGroupFromTray(group);
        } catch (e) {
          self.error('Error while dismissing toast:', e);
        }
        // the one on screen or waiting for its turn; Steam keeps those the function is true for
        try {
          const { nNotificationID } = toastData;
          window.NotificationStore.RemoveFromToastsWhere?.(
            (other: any) => !other.decky || other.nNotificationID !== nNotificationID,
          );
        } catch (e) {
          self.error('Error while dismissing a waiting toast:', e);
        }
      },
    };
    if (toast.expiration) {
      expirationTimeout = setTimeout(() => {
        try {
          group && window.NotificationStore.RemoveGroupFromTray(group);
        } catch (e) {
          this.error('Error while dismissing expired toast:', e);
        }
      }, toast.expiration);
    }
    try {
      window.NotificationStore.ProcessNotification(info, toastData, ESteamNotificationAction.New);
    } catch (e) {
      this.error('Error while sending toast:', e);
    }
    return toastResult;
  }

  deinit() {
    this.toastPatch?.unpatch();
  }
}

export default Toaster;
