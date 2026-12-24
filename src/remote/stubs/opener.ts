// The tablet / phone app has no window to put a page in: a link goes to the phone's
// browser. (`window.open` would load it in the app's own WebView and leave the app.)
import { invoke } from "@real-tauri/core";

export async function openUrl(url: string) {
  if (!/^(https?:\/\/|mailto:|tel:)/i.test(url)) throw new Error("Only web links can be opened");
  await invoke("plugin:opener|open_url", { url });
}
export async function revealItemInDir() {}
