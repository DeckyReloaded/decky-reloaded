// What failed in an install the user agreed to (`drl/confirm_install`): the core answers with each plugin's problem
// and where it failed, so the panel says it in its own language. Any other answer is shown as it is.
const STEPS = ['expired', 'download', 'checksum', 'unpack', 'blocked', 'remote_binary', 'other'];

type Translate = (key: string, args: { name: string; detail: string }) => string;

export function installProblems(message: string, t: Translate): string {
  let problems: unknown;
  try {
    problems = JSON.parse(message);
  } catch {
    return message;
  }
  if (!Array.isArray(problems)) return message;
  return problems
    .map(({ name, step, detail }) => {
      const known = STEPS.includes(step) ? step : 'other';
      return t(`PluginLoader.install_problem.${known}`, { name: String(name), detail: String(detail) });
    })
    .join('\n');
}

// shortcut: a path with ": " in it is cut there (the core does not quote paths), quote them in installer.rs if it matters.
// What an uninstall left behind, from the core's "cannot remove <path>: <error>; ..." (installer.rs): short enough for
// one line of a toast, "data/X" in ~/homebrew, "~/..." elsewhere in home.
export function uninstallLeft(message: string): string[] {
  return [...message.matchAll(/cannot remove (\/.+?): /g)].map(([, path]) =>
    path.replace(/^\/home\/[^/]+\/homebrew\//, '').replace(/^\/home\/[^/]+(?=\/)/, '~'),
  );
}
