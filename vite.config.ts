import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
// @ts-expect-error type error without @types/node package
import process from "node:process";
// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
const host = process.env.TAURI_DEV_HOST;

/* The app's version is the installer's version, and it is written down once:
   `version` in src-tauri/tauri.conf.json, which names the bundle. The desktop
   build asks Tauri for that number at runtime, so About reports the version of
   the app that is actually running. A browser build has no Tauri to ask, so the
   same value is captured here at build time - and the build stops, loudly,
   rather than ship a number that disagrees with the installer. */
function readJson(path: string): Record<string, unknown> {
  try {
    return JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
  } catch (error) {
    throw new Error(`Cannot read ${path}: ${String(error)}`);
  }
}

function appVersion(): string {
  const conf = readJson("./src-tauri/tauri.conf.json");
  const version = typeof conf.version === "string" ? conf.version.trim() : "";
  if (!/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(
      `src-tauri/tauri.conf.json has no semver "version" (found ${JSON.stringify(conf.version)}). The installer is named from it and the app reports it, so the build stops here.`,
    );
  }
  const pkg = readJson("./package.json");
  if (pkg.version !== version) {
    throw new Error(
      `package.json says ${JSON.stringify(pkg.version)} but src-tauri/tauri.conf.json says ${version}. They must be the same number: the About row reads the Tauri config, and the installer is named from it.`,
    );
  }
  for (const manifest of ["./src-tauri/Cargo.toml", "./core/Cargo.toml"]) {
    let text = "";
    try {
      text = readFileSync(new URL(manifest, import.meta.url), "utf8");
    } catch (error) {
      throw new Error(`Cannot read ${manifest}: ${String(error)}`);
    }
    const found = /^\s*version\s*=\s*"([^"]+)"/m.exec(text);
    if (found && found[1] !== version) {
      throw new Error(
        `${manifest} says ${found[1]} but src-tauri/tauri.conf.json says ${version}. Bump both in the same change.`,
      );
    }
  }
  return version;
}

const version = appVersion();

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [react()],

  /* The one build-time copy of the version, for the browser preview. Inside
     Tauri the number comes from the running app instead (src/version.ts). */
  define: {
    __APP_VERSION__: JSON.stringify(version),
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
