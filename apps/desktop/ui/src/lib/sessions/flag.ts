/**
 * Sessions stay out of sight until they launch (owner: parked as "not quite ready", and hidden on the web player the same way:
 * stash-player `src/lib/sessions/flag.ts`). The sidebar's Sessions tile and the Sessions page's directory are on only in a window
 * built with VITE_STASH_SESSIONS=1: `.env.development` has it (vite dev); a release build gets it at launch, together with the
 * share service's SESSIONS switch. Off, /sessions says Sessions are coming soon and asks the service nothing.
 */
export const SESSIONS_ENABLED: boolean = import.meta.env.VITE_STASH_SESSIONS === '1';
