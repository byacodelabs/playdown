import { writeText } from "@tauri-apps/plugin-clipboard-manager";

/** True once the text is on the clipboard. */
export const copyText = (text: string): Promise<boolean> =>
  writeText(text).then(
    () => true,
    (e) => {
      console.error("clipboard write failed:", e);
      return false;
    },
  );
