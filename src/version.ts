/* The app's version, from the one place that decides it.

   src-tauri/tauri.conf.json `version` names the installer, and it is what the
   About row has to agree with. The desktop build asks Tauri for it at runtime
   (getVersion() answers with the running app's own version), so the number on
   screen cannot drift from the bundle that was installed. A browser build has
   no Tauri to ask, so it uses the same value captured at build time by
   vite.config.ts, which fails the build when the config is missing or the other
   manifests disagree with it. */
import { useEffect, useState } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import { runningInTauri } from './bridge';

/** The version this build was made from, straight out of the Tauri config. */
export const BUILD_VERSION: string = __APP_VERSION__;

/** The running app's version once Tauri has answered, and the build's until then. */
export function useAppVersion(): string {
  const [version, setVersion] = useState(BUILD_VERSION);
  useEffect(() => {
    if (!runningInTauri()) return;
    let live = true;
    void getVersion()
      .then((reported) => {
        if (live && reported) setVersion(reported);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, []);
  return version;
}
