import { Outlet, createFileRoute } from "@tanstack/react-router";
import { AddNzbProvider } from "~/components/layout/AddNzbProvider";
import { Header } from "~/components/layout/Header";

function AppLayout() {
  return (
    <AddNzbProvider>
      <a href="#main" className="sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:rounded focus:bg-fg focus:px-3 focus:py-2 focus:text-ground">
        Skip to content
      </a>
      <Header />
      <main id="main" tabIndex={-1} className="mx-auto flex max-w-[1376px] flex-col gap-6 px-4 pt-7 pb-16 sm:px-8">
        <Outlet />
      </main>
    </AddNzbProvider>
  );
}

export const Route = createFileRoute("/_app")({ component: AppLayout });
