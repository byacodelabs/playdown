// Stand-in for `@tauri-apps/api/event`: a local bus. Events from the computer
// (file changes, ...) are fed in with emitLocal() by the link layer.

export type UnlistenFn = () => void;
export interface Event<T> {
  event: string;
  id: number;
  payload: T;
}

const subs = new Map<string, Set<(e: Event<any>) => void>>();
let nextId = 1;

export function emitLocal(event: string, payload?: unknown) {
  for (const fn of [...(subs.get(event) ?? [])]) fn({ event, id: nextId++, payload });
}

export async function listen<T>(event: string, fn: (e: Event<T>) => void): Promise<UnlistenFn> {
  let set = subs.get(event);
  if (!set) subs.set(event, (set = new Set()));
  set.add(fn);
  return () => set!.delete(fn);
}

export async function once<T>(event: string, fn: (e: Event<T>) => void): Promise<UnlistenFn> {
  const un = await listen<T>(event, (e) => {
    un();
    fn(e);
  });
  return un;
}

export async function emit(event: string, payload?: unknown) {
  emitLocal(event, payload);
}
