// Runs in Steam's SharedJSContext: whether Steam is far enough for the panel to be expected, in Game Mode, and new
// enough.
(async () => {
  const app = window.App;
  // as the panel waits for it (frontend/src/utils/steam-guards.ts)
  const started = app?.BFinishedInitBeforeLogin?.() ?? app?.BFinishedInitStageOne?.() ?? !!window.SteamUIStore;
  let locked = false;
  let game = false;
  try {
    locked = !!window.securitystore?.IsLockScreenActive?.();
    game = !!window.SteamUIStore?.MainRunningApp;
  } catch {
    // not there in this Steam: as if there were none
  }
  return JSON.stringify({
    started: !!started,
    game_mode: (await SteamClient.UI.GetUIMode()) === 4,
    locked,
    game,
    old: !!window.webpackChunksteamui, // as the panel tells it (frontend/src/index.ts)
    language: navigator.language,
  });
})()
