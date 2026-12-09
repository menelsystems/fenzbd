import { createFileRoute, redirect } from "@tanstack/react-router";

export const Route = createFileRoute("/_app/config/")({
  beforeLoad: () => {
    // oxlint-disable-next-line typescript/only-throw-error -- TanStack Router redirects are thrown
    throw redirect({ to: "/config/$section", params: { section: "general" }, replace: true });
  },
});
