const squeeze = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');

/** Whether a plugin fits the search. Its name also fits without spaces and punctuation: "tab master" finds TabMaster. */
export function fitsSearch(name: string, otherTexts: string[], search: string): boolean {
  const wanted = search.trim().toLowerCase();
  if ([name, ...otherTexts].some((text) => text.toLowerCase().includes(wanted))) return true;
  return !!squeeze(wanted) && squeeze(name).includes(squeeze(wanted));
}
