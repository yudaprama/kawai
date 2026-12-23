/** React binding for the Coding page's persisted preferences
 *  (`coding-settings.ts`) — recap on/off and the idle window. */

import { useCallback, useState } from "react";
import { clampIdleSeconds, readCodingSettings, writeCodingSettings, type CodingSettings } from "./coding-settings";

export function useCodingSettings() {
  const [settings, setSettings] = useState<CodingSettings>(() => readCodingSettings());

  const update = useCallback((patch: Partial<CodingSettings>) => {
    setSettings((prev) => {
      const next: CodingSettings = {
        recap: patch.recap ?? prev.recap,
        recapIdleSeconds:
          patch.recapIdleSeconds != null ? clampIdleSeconds(patch.recapIdleSeconds) : prev.recapIdleSeconds,
      };
      writeCodingSettings(next);
      return next;
    });
  }, []);

  return { settings, update };
}
