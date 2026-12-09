import { HeadContent, Outlet, Scripts } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { Toaster } from "~/components/ui/Toaster";

/** The SPA shell: prerendered once at build time, with the server's placeholders in `<head>`. */
export function RootDocument({ children }: { children: ReactNode }) {
  return (
    <html lang="en">
      <head>
        <HeadContent />
      </head>
      <body>
        {children}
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
