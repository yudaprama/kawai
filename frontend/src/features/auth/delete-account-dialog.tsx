import { useState } from "react";
import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";

/**
 * Confirm-and-delete flow for the signed-in account. The backend proves
 * ownership with the password (the credential is derived client-side — the
 * password never travels) and, on success, purges the account at the auth
 * worker and drops the local session. `onDeleted` then hands control back
 * so the shell returns to the sign-in gate. The worker's web twin for this
 * policy surface (Play's "account deletion URL") lives at /account/delete.
 */
export function DeleteAccountDialog({
  open,
  onOpenChange,
  userId,
  onDeleted,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** The signed-in identity — null while the gate is showing. */
  userId: string | null;
  /** Called after a successful deletion, once the user acknowledges. */
  onDeleted: () => void;
}) {
  const { t } = useI18n();
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);

  const closed = (next: boolean) => {
    onOpenChange(next);
    if (!next) {
      // Leave no password text or stale error behind for the next open.
      setPassword("");
      setError(null);
      setDone(false);
      setBusy(false);
    }
  };

  async function submit() {
    if (!userId || busy || password.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      await call("auth_delete_account", { email: userId, password });
      setDone(true);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={closed}>
      <DialogContent className="sm:max-w-md">
        {done ? (
          <>
            <DialogHeader>
              <DialogTitle className="flex items-center gap-2">
                <Icon name="check" className="size-5 text-success" />
                {t("profileDropdown.deleteAccountDoneTitle")}
              </DialogTitle>
              <DialogDescription>{t("profileDropdown.deleteAccountDoneBody")}</DialogDescription>
            </DialogHeader>
            <DialogFooter>
              <Button
                onClick={() => {
                  closed(false);
                  onDeleted();
                }}
              >
                {t("profileDropdown.deleteAccountClose")}
              </Button>
            </DialogFooter>
          </>
        ) : (
          <>
            <DialogHeader>
              <DialogTitle>{t("profileDropdown.deleteAccountTitle")}</DialogTitle>
              <DialogDescription>
                {t("profileDropdown.deleteAccountDescription", { email: userId ?? "" })}
              </DialogDescription>
            </DialogHeader>
            <div className="grid gap-2">
              <Label htmlFor="delete-account-password">{t("profileDropdown.deleteAccountPassword")}</Label>
              <Input
                id="delete-account-password"
                type="password"
                autoComplete="current-password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void submit();
                }}
                disabled={busy}
              />
              {error && (
                <p className="text-error text-sm" role="alert">
                  {error}
                </p>
              )}
            </div>
            <DialogFooter>
              <Button variant="ghost" onClick={() => closed(false)} disabled={busy}>
                {t("common.cancel")}
              </Button>
              <Button variant="destructive" onClick={() => void submit()} disabled={busy || password.length === 0}>
                {busy && <Spinner className="size-4" />}
                {t("profileDropdown.deleteAccountConfirm")}
              </Button>
            </DialogFooter>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
