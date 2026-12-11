import { Focusable, GamepadButton, GamepadEvent, ScrollPanelGroup } from '@decky/ui';
import { FC, ReactNode, useEffect, useRef } from 'react';

const STEP = 120; // pixels per press of the d-pad

// Long text in a window: it takes the focus, up and down on the d-pad or the left stick scroll it, and at its ends the
// focus moves on. In Steam's scroll panel when this Steam has one, else a plain box. The right stick does not scroll it
// (docs/design/report.md).
const ScrollText: FC<{ children: ReactNode; bottom?: boolean; maxHeight?: string }> = ({
  children,
  bottom,
  maxHeight = '50vh',
}) => {
  const box = useRef<HTMLDivElement>(null);

  // The first element below `box` that can scroll: the panel or the plain box.
  const scroller = () =>
    [box.current, ...(box.current?.querySelectorAll<HTMLElement>('*') ?? [])].find(
      (el) => el && el.scrollHeight > el.clientHeight + 1,
    ) ?? null;

  useEffect(() => {
    const el = scroller();
    if (el && bottom) el.scrollTop = el.scrollHeight;
  }, [children, bottom]);

  const onButtonDown = (e: GamepadEvent) => {
    const el = scroller();
    const { button } = e.detail;
    if (!el || (button !== GamepadButton.DIR_UP && button !== GamepadButton.DIR_DOWN)) return;
    const up = button === GamepadButton.DIR_UP;
    const atEnd = up ? el.scrollTop <= 0 : el.scrollTop + el.clientHeight >= el.scrollHeight - 1;
    if (atEnd) return;
    el.scrollTop += up ? -STEP : STEP;
    e.stopPropagation();
  };

  const style = { maxHeight, overflowY: 'auto' } as const;
  return (
    <div ref={box} style={{ marginTop: '8px' }}>
      {ScrollPanelGroup ? (
        // @ts-expect-error Steam's component takes the props of Focusable; the types list only children
        <ScrollPanelGroup focusable onButtonDown={onButtonDown} style={style}>
          {children}
        </ScrollPanelGroup>
      ) : (
        <Focusable onActivate={() => {}} onButtonDown={onButtonDown} style={style}>
          {children}
        </Focusable>
      )}
    </div>
  );
};

export const plainText = { whiteSpace: 'pre-wrap', overflowWrap: 'anywhere', margin: 0 } as const;

export default ScrollText;
