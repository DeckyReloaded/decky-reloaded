import { getSetting, setSetting } from './settings';

/** Name and version of what can be updated. */
type Updates = Record<string, string>;

/** Announces each update once, also over restarts of Steam and the device. */
export class UpdateNotices {
  private newest: Record<string, object> = {};

  /** `free`: until nobody is disturbed. */
  constructor(private free: () => Promise<void>) {}

  /** `setting`: where the announced ones are kept. `updates` is asked when it is time to show them, not before. */
  async announce(setting: string, updates: () => Updates, show: (updates: Updates) => void) {
    // a later check takes the place of one that still waits
    const mine = (this.newest[setting] = {});
    await this.free();
    const announced = await getSetting<Updates>(setting, {}).catch((): Updates => ({}));
    const now = updates();
    if (this.newest[setting] !== mine || Object.entries(now).every(([name, version]) => announced[name] === version))
      return;
    show(now);
    await setSetting(setting, { ...announced, ...now });
  }
}
