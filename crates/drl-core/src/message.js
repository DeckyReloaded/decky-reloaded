// Runs in Steam's SharedJSContext and shows a message in the Game Mode window. It uses none of Steam's components and
// nothing of the panel: either may be what does not work. `message`: null takes it away; `update` only changes one that
// is still open. Returns whether the message is there now.
((message, update) => {
  const ID = 'drl-steam-message';
  const attempt = (find) => {
    try {
      return find();
    } catch {
      return undefined; // not there in this Steam
    }
  };
  const roots = ['GamepadUI_Full_Root', 'root_1_', 'GamepadUI_VR_Full_Root'];
  const win =
    (document.title === 'SP' && window) ||
    attempt(() => {
      const nav = window.GamepadNavTree?.m_context?.m_controller || window.FocusNavController;
      const trees = (nav.m_ActiveContext || nav.m_LastActiveContext).m_rgGamepadNavigationTrees;
      return trees.find((tree) => roots.includes(tree.m_ID)).Root.Element.ownerDocument.defaultView;
    }) ||
    attempt(() => window.SteamUIStore.WindowStore.GamepadUIMainWindowInstance.BrowserWindow);
  const doc = win?.document;
  if (!doc?.body) return false;

  const old = doc.getElementById(ID);
  old?.drlClose();
  if (!message || (update && !old)) return false;

  const add = (parent, tag, text, style) => {
    const element = doc.createElement(tag);
    element.textContent = text;
    element.style.cssText = style;
    parent.append(element);
    return element;
  };
  const box = add(
    doc.body,
    'div',
    '',
    'position:fixed;left:50%;bottom:12vh;transform:translateX(-50%);box-sizing:border-box;width:min(640px,92vw);' +
      'padding:20px 24px;z-index:99999999;background:#23262e;color:#dcdedf;border:1px solid #67707b;' +
      'border-radius:6px;box-shadow:0 8px 32px #000c;font-size:16px;line-height:1.5;pointer-events:auto',
  );
  box.id = ID;
  box.dir = 'auto';
  box.setAttribute('role', 'alertdialog');
  box.setAttribute('aria-label', message.title);
  add(box, 'b', message.title, 'display:block;color:#fff;font-size:18px');
  for (const line of message.lines) add(box, 'div', line, 'margin-top:8px');
  const button = add(
    box,
    'button',
    message.close,
    'display:block;margin-top:16px;padding:10px 32px;border:0;border-radius:2px;background:#fff;color:#0e141b;font-size:16px',
  );

  const shown = Date.now();
  // Steam sends the gamepad's buttons as events to what has the focus; 1 is A, 2 is B. One pressed as the message
  // comes up was not meant for it.
  const pressed = (event) => {
    if (![1, 2].includes(event.detail?.button) || Date.now() - shown < 1000) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    box.drlClose();
  };
  box.drlClose = () => {
    win.removeEventListener('vgp_onbuttondown', pressed, true);
    box.remove();
  };
  button.addEventListener('click', box.drlClose);
  win.addEventListener('vgp_onbuttondown', pressed, true);
  return true;
})
