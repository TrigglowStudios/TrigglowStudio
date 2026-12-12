import { isTrustedUrl } from './trust';

/**
 * "Read aloud only for me" (web: TriggerForm → PrivateVoiceToggle). The voice-only overlay (`/overlay/<id>?voice=only`)
 * becomes a browser source in every scene with "Control audio via OBS" on and "Monitor only": the streamer hears it on
 * OBS's monitoring device and it never reaches the stream or the recording.
 */
export const PRIVATE_VOICE_SOURCE = 'Trigglow Private Voice';

/** obs-websocket's monitor type that keeps a source out of every output (only the monitoring device plays it). */
export const MONITOR_ONLY = 'OBS_MONITORING_TYPE_MONITOR_ONLY';

/** The settings that make the source private: its audio goes through OBS (so monitoring applies) and keeps running. */
export const PRIVATE_VOICE_SETTINGS = { reroute_audio: true, shutdown: false, restart_when_active: false } as const;

/** Only our own voice-only overlay, exactly: `<trusted origin>/overlay/<id>?voice=only`, no credentials or hash. */
export function privateVoiceUrl(raw: unknown): string | null {
  if (typeof raw !== 'string' || raw.length > 500 || !isTrustedUrl(raw)) return null;
  let u: URL;
  try {
    u = new URL(raw);
  } catch {
    return null;
  }
  if (u.username || u.password || u.hash) return null;
  if (!/^\/overlay\/[A-Za-z0-9_-]{1,64}$/.test(u.pathname)) return null;
  if (u.search !== '?voice=only') return null;
  return u.href;
}

/** Whether a browser source's settings already keep it private. Pure. */
export function privateVoiceSettingsOk(settings: Record<string, unknown>): boolean {
  return settings.reroute_audio === true && settings.shutdown !== true;
}
