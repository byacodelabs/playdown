// Stand-in for `@tauri-apps/plugin-store`: settings live in localStorage.
export class LazyStore {
  #key: string;
  constructor(name: string) {
    this.#key = `pd-store:${name}`;
  }
  #read(): Record<string, unknown> {
    try {
      return JSON.parse(localStorage.getItem(this.#key) ?? "{}");
    } catch {
      return {};
    }
  }
  #write(o: Record<string, unknown>) {
    localStorage.setItem(this.#key, JSON.stringify(o));
  }
  async get<T>(k: string): Promise<T | undefined> {
    return this.#read()[k] as T | undefined;
  }
  async set(k: string, v: unknown) {
    const o = this.#read();
    o[k] = v;
    this.#write(o);
  }
  async has(k: string) {
    return k in this.#read();
  }
  async delete(k: string) {
    const o = this.#read();
    const had = k in o;
    delete o[k];
    this.#write(o);
    return had;
  }
  async keys() {
    return Object.keys(this.#read());
  }
  async save() {}
  async reload() {}
  async clear() {
    this.#write({});
  }
}
