import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import { tanstackStart } from "@tanstack/react-start/plugin/vite";
import viteReact from "@vitejs/plugin-react";
import type { ProxyOptions } from "vite";
import { defineConfig, loadEnv } from "vite";

const API_KEY = /^api_key\s*=\s*"?(?<key>[^"\s]+)"?/mu;

function readKey(path: string): string | undefined {
  try {
    return API_KEY.exec(readFileSync(path, "utf8"))?.groups?.["key"];
  } catch {
    return undefined;
  }
}

/**
 * Reads `api_key` from the dev instance's settings: `fenzbd.toml` (`[web] api_key = "…"`), or
 * the file given when it is a sabnzbd.ini that wasn't imported yet. Re-read per request so a
 * regenerated key keeps working.
 */
function iniApiKey(path: string): string | undefined {
  const toml = path.endsWith(".toml") ? path : path.replace(/[^/\\]*$/u, "fenzbd.toml");
  return readKey(toml) ?? readKey(path);
}

function fenzbdProxy(target: string, devIni: string | undefined): ProxyOptions {
  return {
    target,
    changeOrigin: true,
    configure: (proxy) => {
      proxy.on("proxyReq", (req) => {
        const key = devIni === undefined ? undefined : iniApiKey(devIni);
        if (key !== undefined && req.getHeader("x-api-key") === undefined) {
          req.setHeader("X-Api-Key", key);
        }
      });
    },
  };
}

/*
 * `pnpm dev` runs against MSW mocks. With VITE_FENZBD_URL set (e.g. http://127.0.0.1:8090)
 * it proxies /api (the native /api/v1 and the SABnzbd shim) to that fenzbd instead. The key comes from VITE_FENZBD_APIKEY,
 * or the proxy adds it from the ini at FENZBD_DEV_INI (what `tilt up` sets).
 */
export default defineConfig(({ command, mode }) => {
  const env = loadEnv(mode, process.cwd(), "VITE_");
  const target = env["VITE_FENZBD_URL"];
  const proxy = target === undefined ? undefined : fenzbdProxy(target, process.env["FENZBD_DEV_INI"]);
  return {
    // The MSW service worker lives in dev-public/ so it never ships in a build.
    publicDir: command === "serve" ? "dev-public" : false,
    resolve: { alias: { "~": fileURLToPath(new URL("src", import.meta.url)) } },
    server: proxy ? { proxy: { "/api": proxy } } : {},
    // SPA prerendering fetches the shell from a temporary preview server. Bind it to IPv4
    // explicitly: in slim containers `localhost` resolves to ::1 while the crawler dials 127.0.0.1.
    preview: { host: "127.0.0.1" },
    plugins: [tailwindcss(), tanstackStart({ spa: { enabled: true } }), viteReact()],
  };
});
