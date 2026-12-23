export async function writeText(t: string) {
  await navigator.clipboard.writeText(t);
}
export async function readText() {
  return navigator.clipboard.readText();
}
