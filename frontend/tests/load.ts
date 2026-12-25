// Runs a file of the panel outside Steam: Node cannot load its JSX, enums and imports without an extension. Imports not
// in `mocks` are the panel's own files with `real`, else a stand-in that accepts everything.
import { existsSync, readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const src = resolve(dirname(fileURLToPath(import.meta.url)), '../src');

const anything: any = new Proxy(function () {}, {
  get: (_, key) => (key === Symbol.toPrimitive ? () => '' : key === '__esModule' ? true : anything),
  apply: () => anything,
  construct: () => ({}),
});

export function load(file: string, mocks: Record<string, any> = {}, real: string[] = []): any {
  const path = resolve(src, file);
  const { outputText } = ts.transpileModule(readFileSync(path, 'utf8'), {
    fileName: path,
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX },
  });
  const module = { exports: {} as any };
  const require = (id: string) => {
    if (id in mocks) return mocks[id];
    if (id === 'react/jsx-runtime') return { jsx: element, jsxs: element, Fragment: 'fragment' };
    const own = real.includes(id) && ['.ts', '.tsx'].map((ext) => resolve(dirname(path), id + ext)).find(existsSync);
    return own ? load(own, mocks, real) : anything;
  };
  new Function('require', 'module', 'exports', outputText)(require, module, module.exports);
  return module.exports;
}

const element = (type: unknown, props: any) => ({ type, props });

/** The elements in what a component returned whose props pass `test`. */
export function elements(node: any, test: (props: any) => boolean): any[] {
  if (Array.isArray(node)) return node.flatMap((n) => elements(n, test));
  if (!node?.props) return [];
  return [...(test(node.props) ? [node] : []), ...elements(node.props.children, test)];
}

/** React's hooks for one component: `render` calls it as often as its state changes, then runs its effects. */
export function fakeReact() {
  const slots: any[] = [];
  let next = 0;
  let changed = false;
  let effects: (() => void)[] = [];
  const same = (a?: any[], b?: any[]) => !!a && !!b && a.every((x, i) => Object.is(x, b[i]));
  const hooks = {
    useState(initial: any) {
      const slot = (slots[next++] ??= { value: typeof initial == 'function' ? initial() : initial });
      const set = (value: any) => {
        const now = typeof value == 'function' ? value(slot.value) : value;
        changed ||= !Object.is(now, slot.value);
        slot.value = now;
      };
      return [slot.value, set];
    },
    useMemo(make: () => any, deps?: any[]) {
      const slot = (slots[next++] ??= {});
      if (!same(slot.deps, deps)) Object.assign(slot, { deps, value: make() });
      return slot.value;
    },
    useCallback: (f: any, deps?: any[]) => hooks.useMemo(() => f, deps),
    useEffect(run: () => any, deps?: any[]) {
      const slot = (slots[next++] ??= {});
      if (same(slot.deps, deps)) return;
      slot.deps = deps;
      effects.push(() => {
        slot.end?.();
        slot.end = run();
      });
    },
  };
  function render<T>(component: () => T): T {
    for (;;) {
      [next, changed] = [0, false];
      const result = component();
      for (const effect of effects.splice(0)) effect();
      if (!changed) return result;
    }
  }
  return { hooks, render };
}
