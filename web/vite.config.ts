import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import { tanstackStart } from "@tanstack/react-start/plugin/vite";
import viteReact from "@vitejs/plugin-react";
import { defineConfig, loadEnv } from "vite";

/*
 * `pnpm dev` runs against MSW mocks. With VITE_FENZBD_URL set (e.g. http://127.0.0.1:8080)
 * it proxies /api and /fenzbd to that fenzbd instead; set VITE_FENZBD_APIKEY too.
 */
export default defineConfig(({ command, mode }) => {
  const env = loadEnv(mode, process.cwd(), "VITE_");
  const target = env["VITE_FENZBD_URL"];
  return {
    // The MSW service worker lives in dev-public/ so it never ships in a build.
    publicDir: command === "serve" ? "dev-public" : false,
    resolve: { alias: { "~": fileURLToPath(new URL("src", import.meta.url)) } },
    server: target
      ? {
          proxy: {
            "/api": { target, changeOrigin: true },
            "/fenzbd/v1": { target, changeOrigin: true },
          },
        }
      : {},
    // SPA prerendering fetches the shell from a temporary preview server. Bind it to IPv4
    // explicitly: in slim containers `localhost` resolves to ::1 while the crawler dials 127.0.0.1.
    preview: { host: "127.0.0.1" },
    plugins: [tailwindcss(), tanstackStart({ spa: { enabled: true } }), viteReact()],
  };
});
