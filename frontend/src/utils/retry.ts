// A network change (Wi-Fi coming up, a VPN) makes the browser fail requests that are under way, also those to this device.

/** The browser got no answer; the text is Chromium's. `url`: only a module that did not load, not one it imports. */
export const noAnswer = (e: unknown, url = '') =>
  e instanceof TypeError && e.message.startsWith('Failed to fetch') && e.message.includes(url);

/** Tries again up to twice, only when `again` says that the failure may pass. */
export async function retry<T>(
  attempt: () => Promise<T>,
  again: (e: unknown) => boolean,
  sleep = (ms: number): Promise<unknown> => new Promise((r) => setTimeout(r, ms)),
): Promise<T> {
  for (let tries = 1; ; tries++) {
    try {
      return await attempt();
    } catch (e) {
      if (tries == 3 || !again(e)) throw e;
      await sleep(tries * 1000);
    }
  }
}
