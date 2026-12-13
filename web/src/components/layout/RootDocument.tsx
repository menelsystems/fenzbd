import { TooltipProvider } from "~/components/ui/Tooltip";
import { HeadContent, Outlet, Scripts } from "@tanstack/react-router";
import { bind, setTheme } from "cuelume";
import { useEffect } from "react";
import type { ReactNode } from "react";
import { Toaster } from "~/components/ui/Toaster";
import { restoreSound } from "~/lib/sound";

/** The SPA shell: prerendered once at build time, with the server's placeholders in `<head>`. */
export function RootDocument({ children }: { children: ReactNode }) {
  // Plays the `data-cuelume-*` cues the UI wrappers put on their controls.
  useEffect(() => {
    restoreSound();
    // Dry mechanical clicks rather than the default glass and air.
    setTheme("mech");
    return bind();
  }, []);
  return (
    <html lang="en">
      <head>
        <HeadContent />
      </head>
      <body>
        {/* Its own stacking context, so portalled popups always sit above the page. */}
        <TooltipProvider>
          <div className="isolate">{children}</div>
        </TooltipProvider>
        <Toaster />
        <Scripts />
      </body>
    </html>
  );
}

export function RootOutlet() {
  return <Outlet />;
}

export function NotFound() {
  return <p className="px-8 py-16 text-center text-muted">Not found</p>;
}
