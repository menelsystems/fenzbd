import { createFileRoute } from "@tanstack/react-router";
import { runtime } from "~/api/runtime";
import { Button } from "~/components/ui/Button";
import { CheckField, TextField } from "~/components/ui/fields";
import { LogoIcon } from "~/components/ui/icons";

/** Plain form POST: the server sets the session cookie and redirects into the app. */
function LoginPage() {
  const { base, message } = runtime();
  return (
    <main className="grid min-h-dvh place-items-center px-4">
      <form method="post" action={`${base}/login`} className="panel flex w-[min(360px,100%)] flex-col gap-4 p-6">
        <h1 className="m-0 flex items-center gap-2.5 text-fg">
          <LogoIcon />
          <span className="mono text-[15px] font-medium">fenzbd</span>
        </h1>
        {message ? (
          <p role="alert" className="m-0 text-[12.5px] text-bad">
            {message}
          </p>
        ) : null}
        <TextField label="Username" name="username" autoComplete="username" required />
        <TextField label="Password" name="password" type="password" autoComplete="current-password" required />
        <CheckField label="Remember me" name="remember_me" value="1" />
        <Button type="submit" variant="primary">
          Log in
        </Button>
      </form>
    </main>
  );
}

export const Route = createFileRoute("/login")({
  component: LoginPage,
  head: () => ({ meta: [{ title: "Log in · fenzbd" }] }),
});
