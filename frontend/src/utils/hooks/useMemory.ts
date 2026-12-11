import { useEffect, useState } from 'react';

export interface Memory {
  total: number;
  plugins: Record<string, number>;
}

/** What the loader and every plugin take, read every 5 s for as long as the component is there. */
export function useMemory(): Memory | null {
  const [memory, setMemory] = useState<Memory | null>(null);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let over = false;
    const read = async () => {
      try {
        const memory = await DeckyBackend.call<[], Memory>('drl/memory');
        if (!over) setMemory(memory);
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
