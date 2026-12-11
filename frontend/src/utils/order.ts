/** `order` with `name` one place up (-1) or down (1); null at the end of the list. */
export function movedInOrder(order: string[], name: string, by: 1 | -1): string[] | null {
  const from = order.indexOf(name);
  const to = from + by;
  if (from < 0 || to < 0 || to >= order.length) return null;
  const next = [...order];
  [next[from], next[to]] = [next[to], next[from]];
  return next;
}
