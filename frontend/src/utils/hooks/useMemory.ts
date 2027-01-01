import { useEffect, useState } from 'react';

import { cpuPercent } from '../cpu';

export interface Memory {
  total: number;
  plugins: Record<string, number>;
  cpu?: Record<string, number>; // CPU time so far, not there from an older core
  cpuPercent?: Record<string, number>; // since the read before
}

/** What the loader and every plugin take and how busy each plugin is, read every 5 s for as long as the component is there. */
export function useMemory(): Memory | null {
  const [memory, setMemory] = useState<Memory | null>(null);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let over = false;
    let last: { cpu: Record<string, number>; at: number } | undefined;
    const read = async () => {
      try {
        const memory = await DeckyBackend.call<[], Memory>('drl/memory');
        const at = performance.now();
        const percent = last && memory.cpu && cpuPercent(last.cpu, memory.cpu, (at - last.at) / 1000);
        last = memory.cpu && { cpu: memory.cpu, at };
        if (!over) setMemory({ ...memory, cpuPercent: percent });
      } catch (error) {
        console.error('Failed to read the memory usage', error);
      }
      if (!over) timer = setTimeout(read, 5000);
    };
    read();
    return () => {
      over = true;
      clearTimeout(timer);
    };
  }, []);
  return memory;
}
