import i18n from 'i18next';
import Backend from 'i18next-http-backend';
import { initReactI18next } from 'react-i18next';

import PluginLoader from './plugin-loader';

declare global {
  export var DeckyPluginLoader: PluginLoader;
  export var deckyHasLoaded: boolean;
  export var deckyHasConnectedRDT: boolean | undefined;
  export var deckyAuthToken: string;
  export var DFL: any | undefined;
}

(async () => {
  i18n
    .use(Backend)
    .use(initReactI18next)
    .init({
      load: 'currentOnly',
      detection: {
        order: ['querystring', 'navigator'],
        lookupQuerystring: 'lng',
      },
      //debug: true,
      lng: navigator.language,
      fallbackLng: 'en-US',
      interpolation: {
        escapeValue: false, // React escapes; twice shows `/` and `&` as codes
      },
      returnEmptyString: false,
      backend: {
        loadPath: 'http://127.0.0.1:1337/locales/{{lng}}.json',
        customHeaders: {
          'X-Decky-Auth': deckyAuthToken,
        },
        requestOptions: {
          credentials: 'include',
        },
      },
    });

  window?.DeckyPluginLoader?.dismountAll();
  window?.DeckyPluginLoader?.deinit();
  window.DeckyPluginLoader = new PluginLoader();
  DeckyPluginLoader.init();
  // once per start of the panel: without it, or without Steam's menu or router, the core looks for a newer version
  // (docs/design/steam.md)
  DeckyBackend.call<[boolean]>('drl/panel_ready', DeckyPluginLoader.inSteam).catch(() => {});
})();

export default i18n;
