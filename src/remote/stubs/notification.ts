export async function isPermissionGranted() {
  return false;
}
export async function requestPermission() {
  return "denied" as const;
}
export function sendNotification() {}
