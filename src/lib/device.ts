/** Where this UI runs. The tablet/phone app (src/tablet) sets `remote`: the
 *  files and terminals are on a computer, not here, so a few actions change
 *  (no "Open in Browser" on the computer; uploads come from this device). */
export const device = { remote: false, /** The computer let this device look only: editors open read-only. */ readOnly: false };
