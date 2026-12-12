import { Button } from "./Button";
import { errorMessage } from "~/lib/toast-store";

type QueryStateProps = { error: unknown; onRetry: () => unknown };

/** Loading or failed placeholder for a page-level query. */
export function QueryState({ error, onRetry }: QueryStateProps) {
  if (!error) {
    return <output className="block py-16 text-center text-body text-muted">Loading</output>;
  }
  return (
    <div role="alert" className="flex flex-col items-center gap-3 py-16 text-center">
      <p className="m-0 text-body text-bad">{errorMessage(error)}</p>
      <Button
        size="sm"
        onClick={() => {
          void onRetry();
        }}
      >
        Retry
      </Button>
    </div>
  );
}
