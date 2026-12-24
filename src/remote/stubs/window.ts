import { listen } from "../event";

const win = { label: "main", listen, setZoom: async (_f: number) => {}, onDragDropEvent: async (_cb: unknown) => () => {} };
export const getCurrentWindow = () => win;
export const getCurrentWebview = () => win;
export const getCurrentWebviewWindow = () => win;
