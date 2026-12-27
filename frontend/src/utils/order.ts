/** `order` with `name` one place up (-1) or down (1); null at the end of the list. */
export function movedInOrder(order: string[], name: string, by: 1 | -1): string[] | null {
  const from = order.indexOf(name);
  const to = from + by;
  if (from < 0 || to < 0 || to >= order.length) return null;
  const next = [...order];
  [next[from], next[to]] = [next[to], next[from]];
  return next;
}

/** `order` with `name` where `onto` is: tapped with a finger, a row takes the plugin held. */
export function droppedOnto(order: string[], name: string, onto: string): string[] {
  const next = order.filter((other) => other !== name);
  next.splice(order.indexOf(onto), 0, name);
  return next;
}

/** Compares two names by their place in `order`; a name not in it goes last, where the core adds a new plugin. */
export function byOrder(order: string[], a: string, b: string): number {
  const place = (name: string) => (order.includes(name) ? order.indexOf(name) : order.length);
  return place(a) - place(b);
}
