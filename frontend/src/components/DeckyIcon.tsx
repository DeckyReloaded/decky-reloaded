import { FC, SVGAttributes } from 'react';

// DeckyReloaded's mark, small-size cut (heavier strokes): it is drawn at 16-48 px in the UI.
const DeckyIcon: FC<SVGAttributes<SVGElement>> = (props) => (
  <svg xmlns="http://www.w3.org/2000/svg" height="100%" width="100%" viewBox="28 31 200 200" {...props}>
    <path
      style={{ fill: 'currentColor' }}
      d="M48 32A16 16 0 0 1 64 48V208A16 16 0 0 1 32 208V48A16 16 0 0 1 48 32ZM96 32H136A88 88 0 0 1 136 208V218Q136 230 126 224L86 199Q75 192 86 185L126 160Q136 154 136 166V176A56 56 0 0 0 136 64H96A16 16 0 0 1 96 32Z"
    />
  </svg>
);

// In a toast: the logo's box is Steam's, the size of an app's picture, and the mark needs room around it.
export const DeckyToastLogo: FC = () => (
  <div style={{ width: '100%', height: '100%', padding: '15%', boxSizing: 'border-box' }}>
    <DeckyIcon />
  </div>
);

export default DeckyIcon;
