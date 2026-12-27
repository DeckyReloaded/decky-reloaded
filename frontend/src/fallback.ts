// THIS FILE MUST BE ENTIRELY SELF-CONTAINED! DO NOT USE PACKAGES!
interface Window {
  FocusNavController: any;
  GamepadNavTree: any;
  deckyFallbackLoaded?: boolean;
}

(async () => {
  try {
    if (window.deckyFallbackLoaded) return;
    window.deckyFallbackLoaded = true;

    // #region utils
    function sleep(ms: number) {
      return new Promise((res) => setTimeout(res, ms));
    }
    // #endregion

    // #region DeckyIcon
    const fallbackIcon = `
      <svg class="fallbackDeckyIcon" xmlns="http://www.w3.org/2000/svg" height="100%" width="100%" viewBox="28 29 200 200">
        <path
          style="fill: currentColor;"
          d="M54 44A14 14 0 0 1 68 58V198A14 14 0 0 1 40 198V58A14 14 0 0 1 54 44ZM106 44H139A77 77 0 0 1 139 198V205Q139 216 129 211L94 190Q85 184 94 178L129 157Q139 152 139 163V170A49 49 0 0 0 139 72H106A14 14 0 0 1 106 44Z"
        />
      </svg>
    `;
    // #endregion

    // #region findSP
    // from @decky/ui
    function getFocusNavController(): any {
      return window.GamepadNavTree?.m_context?.m_controller || window.FocusNavController;
    }

    function getGamepadNavigationTrees(): any {
      const focusNav = getFocusNavController();
      const context = focusNav?.m_ActiveContext || focusNav?.m_LastActiveContext;
      return context?.m_rgGamepadNavigationTrees;
    }

    function findSP(): Window | undefined {
      // old (SP as host)
      if (document.title == 'SP') return window;
      // new (SP as popup)
      const navTrees = getGamepadNavigationTrees();
      const ids = ['GamepadUI_Full_Root', 'root_1_', 'GamepadUI_VR_Full_Root'];
      return navTrees?.find((x: any) => ids.includes(x.m_ID))?.Root?.Element?.ownerDocument?.defaultView;
    }
    // #endregion

    const fallbackCSS = `
      .fallbackContainer {
        width: 100vw;
        height: 100vh;
        display: flex;
        align-items: center;
        justify-content: center;
        text-align: center;
        flex-direction: column;
        z-index: 99999999;
        pointer-events: none;
        position: absolute;
        top: 0;
        left: 0;
        background: #0e141b;
        color: #dcdedf;
        font-size: 16px;
        line-height: 1.5;
      }
      .fallbackDeckyIcon {
        width: 96px;
        height: 96px;
        padding-bottom: 1rem;
      }
    `;

    // No translations can be loaded here: the texts are in this file, English when Steam's language has none
    const texts: Record<string, [string, string]> = {
      en: [
        'Steam crashed several times in a row',
        'DeckyReloaded stays off until you restart the device. Steam restarts in 10 seconds.',
      ],
      pl: [
        'Steam kilka razy z rzędu przestał działać',
        'DeckyReloaded pozostanie wyłączony, dopóki nie uruchomisz urządzenia ponownie. Steam uruchomi się ponownie za 10 sekund.',
      ],
    };
    const [title, text] = texts[navigator.language.split('-')[0]] ?? texts.en;

    const fallbackHTML = `
      <style>${fallbackCSS}</style>
      ${fallbackIcon}
      <span class="fallbackText">
        <b style="font-size: 24px; color: #fff">${title}</b>
        <br>
        ${text}
      </span>
    `;

    await sleep(4000);

    try {
      const win = findSP() || window;
      const container = Object.assign(win.document.createElement('div'), {
        innerHTML: fallbackHTML,
      });
      container.classList.add('fallbackContainer');
      win.document.body.appendChild(container);
    } catch (e) {
      console.error('Error showing fallback!', e); // Steam restarts all the same
    }

    await sleep(10000);

    SteamClient.User.StartShutdown(false);
  } catch (e) {
    console.error('Error in fallback!', e);
  }
})();
