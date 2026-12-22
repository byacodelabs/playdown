/** The time now, moving once a second while `on()` holds (for "12m" next to what runs).
 *  Call it while a component is being set up. */
export function ticking(on: () => boolean): { readonly now: number } {
  let now = $state(Date.now());
  $effect(() => {
    if (!on()) return;
    now = Date.now();
    const t = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(t);
  });
  return {
    get now() {
      return now;
    },
  };
}
