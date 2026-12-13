import { useState } from "react";
import { useRegenerateApiKey } from "~/api/mutations";
import { runtime } from "~/api/runtime";
import { Button } from "~/components/ui/Button";
import { ConfirmDialog } from "~/components/ui/ConfirmDialog";
import { toast } from "~/lib/toast-store";

/** SABnzbd api keys are 32 hex characters. */
const MASK_LENGTH = 32;

export function ApiKeyPanel() {
  const regenerate = useRegenerateApiKey();
  const [shown, setShown] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const key = regenerate.data ?? runtime().apikey;
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(key);
      toast("Copied");
    } catch {
      // No clipboard permission: show the key so it can be selected by hand.
      setShown(true);
    }
  };
  return (
    <section aria-label="API key" className="panel flex flex-col gap-3 p-5">
      <h2 className="section-title m-0">API key</h2>
      <code className="mono rounded-md border border-line-strong bg-ground px-3 py-2 text-body break-all">
        {shown ? key || "—" : "•".repeat(MASK_LENGTH)}
      </code>
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          aria-pressed={shown}
          onClick={() => {
            setShown((value) => !value);
          }}
        >
          {shown ? "Hide" : "Show"}
        </Button>
        <Button
          size="sm"
          onClick={() => {
            void copy();
          }}
          disabled={!key}
        >
          Copy
        </Button>
        <Button
          size="sm"
          variant="danger"
          cue="open"
          onClick={() => {
            setConfirming(true);
          }}
        >
          Regenerate
        </Button>
      </div>
      {confirming ? (
        <ConfirmDialog
          title="Regenerate API key"
          detail=""
          action="Regenerate"
          onConfirm={() => {
            regenerate.mutate();
          }}
          onClose={() => {
            setConfirming(false);
          }}
        />
      ) : null}
    </section>
  );
}
