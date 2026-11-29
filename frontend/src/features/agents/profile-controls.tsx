import { useState, useEffect } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { Icon } from "@/components/shared/icon";
import { LogoMark } from "@/components/shared/logo";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { type AssetViewId, ASSET_NAV } from "@/features/assets/components/asset-nav";
import { type Theme, useTheme } from "@/hooks/use-theme";
import { getPalette } from "@/lib/themes";
import { ThemePickerDialog } from "@/features/agents/theme-picker";
import { DeleteAccountDialog } from "@/features/auth/delete-account-dialog";
import { useI18n } from "@/hooks/use-i18n";
import type { Locale } from "@/lib/i18n";
import { TokenBalanceChip } from "@/features/topup/token-balance-chip";
import { isLowTokenBalance, useTokenBalance } from "@/features/topup/use-token-balance";

/** Appearance section — light/dark/system mode plus a way into the color
 *  palette picker (the mode only decides which token set of the active
 *  palette paints, so both live together). */
function ThemeItems({ onOpenPalettes }: { onOpenPalettes: () => void }) {
  const { theme, setTheme, paletteId } = useTheme();
  const { t } = useI18n();
  const options: { value: Theme; label: string; icon: string }[] = [
    { value: "light", label: t("common.light"), icon: "sun" },
    { value: "dark", label: t("common.dark"), icon: "moon" },
    { value: "system", label: t("common.system"), icon: "monitor" },
  ];
  const palette = getPalette(paletteId);

  return (
    <>
      <DropdownMenuLabel className="font-mono text-xs tracking-wider uppercase text-muted-foreground">
        {t("profileDropdown.appearance")}
      </DropdownMenuLabel>
      {options.map((opt) => (
        <DropdownMenuItem key={opt.value} onClick={() => setTheme(opt.value)} className="gap-2 cursor-pointer">
          <Icon name={opt.icon} className="text-muted-foreground size-4" />
          <span className="flex-1">{opt.label}</span>
          {theme === opt.value && <Icon name="check" className="size-4" />}
        </DropdownMenuItem>
      ))}
      <DropdownMenuItem onSelect={onOpenPalettes} className="gap-2 cursor-pointer">
        <Icon name="palette" className="text-muted-foreground size-4" />
        <span className="flex-1">{t("profileDropdown.colorTheme")}</span>
        <span className="text-muted-foreground truncate text-xs">{palette.label}</span>
      </DropdownMenuItem>
    </>
  );
}

/** Language switcher — same item pattern as the theme switcher (icon +
 *  label + check on the active locale). */
function LanguageItems() {
  const { locale, setLocale, t } = useI18n();
  const options: { value: Locale; label: string }[] = [
    { value: "en", label: t("common.english") },
    { value: "id", label: t("common.indonesian") },
  ];

  return (
    <>
      <DropdownMenuLabel className="font-mono text-xs tracking-wider uppercase text-muted-foreground">
        {t("common.language")}
      </DropdownMenuLabel>
      {options.map((opt) => (
        <DropdownMenuItem key={opt.value} onClick={() => setLocale(opt.value)} className="gap-2 cursor-pointer">
          <Icon name="globe" className="text-muted-foreground size-4" />
          <span className="flex-1">{opt.label}</span>
          {locale === opt.value && <Icon name="check" className="size-4" />}
        </DropdownMenuItem>
      ))}
    </>
  );
}

/**
 * The app's account cluster — Saldo chip plus the avatar dropdown that
 * carries every asset destination (Wiki, Wallet, Top Up, Code, Skills,
 * Memory, Databases), the theme switcher, and sign-out. Rendered into the
 * Workbench's top bars; selecting an asset swaps the center pane via
 * App-owned `assetView` state (Esc/onBack returns).
 */
export function ProfileControls({
  assetView,
  userId,
  walletAvailable = true,
  codegraphAvailable = false,
  onSelectAsset,
  onLogout,
}: {
  assetView: AssetViewId | null;
  userId: string | null;
  /** Backend has Monad compiled in (opt-in `monad` feature) — hide the wallet entry when off. */
  walletAvailable?: boolean;
  /** Backend has CodeGraph compiled in (opt-in `codegraph` feature) — hide the code entry when off. */
  codegraphAvailable?: boolean;
  onSelectAsset: (id: AssetViewId) => void;
  onLogout: () => void;
}) {
  const [palettesOpen, setPalettesOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [appVersion, setAppVersion] = useState<string | null>(null);
  useEffect(() => {
    getVersion()
      .then(setAppVersion)
      .catch(() => setAppVersion(null));
  }, []);
  // Same shared store the inline chip reads — one subscription warms the
  // balance for the goal-submit gate too.
  const { tokens, pending } = useTokenBalance();
  const low = isLowTokenBalance(tokens);
  const balance = tokens === null ? (pending ? "…" : "—") : tokens.toLocaleString("id-ID");
  const assets = ASSET_NAV.filter(
    (asset) => (asset.id !== "code" || codegraphAvailable) && (asset.id !== "wallet" || walletAvailable),
  );
  const { t } = useI18n();

  return (
    <div className="flex shrink-0 items-center gap-1">
      {/* Inline chip at lg+ only — on phones it crowded the mode bar into
          horizontal pill scroll; below lg the avatar menu carries the balance
          (and the workbench drawer keeps its own mid-run chip). */}
      <div className="hidden lg:block">
        <TokenBalanceChip onSelectAsset={onSelectAsset} />
      </div>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            aria-label={t("profileDropdown.assetsAndAccount")}
            className="ml-0.5 shrink-0 cursor-pointer"
            size="icon"
            title={`Signed in as ${userId ?? "demo"}`}
            variant="ghost"
          >
            <span className="bg-primary text-primary-foreground relative flex size-8 items-center justify-center rounded-full">
              <LogoMark className="size-[26px]" />
              {assetView != null && (
                <span className="bg-primary -top-0.5 -right-0.5 absolute size-2 rounded-full ring-2 ring-background" />
              )}
            </span>
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-60">
          <DropdownMenuLabel className="font-mono text-xs break-all">{userId ?? "demo"}</DropdownMenuLabel>
          {/* Balance row, <lg only: the inline balance chip leaves the mode
              bar on phones, so this row is the balance's home there — it
              routes to the same Top Up page the chip opened. lg+ reads the
              inline chip. */}
          <DropdownMenuItem className="gap-2 cursor-pointer lg:hidden" onClick={() => onSelectAsset("topup")}>
            <Icon name="qr-code" className="text-muted-foreground size-4" />
            <span className="flex flex-1 flex-col leading-tight">
              <span className="text-muted-foreground font-mono text-[0.625rem] tracking-wider uppercase">
                {t("topup.chip.label")}
              </span>
              <span className={`text-sm font-semibold tabular-nums${low ? " text-warning" : ""}`}>{balance}</span>
            </span>
          </DropdownMenuItem>
          <DropdownMenuSeparator className="lg:hidden" />
          <DropdownMenuLabel className="font-mono text-xs tracking-wider uppercase text-muted-foreground">
            {t("profileDropdown.assets")}
          </DropdownMenuLabel>
          {assets.map((asset) => (
            <DropdownMenuItem
              key={asset.id}
              className={`gap-2 cursor-pointer${asset.id === "topup" ? " max-lg:hidden" : ""}`}
              onClick={() => onSelectAsset(asset.id)}
              title={`${t(asset.labelKey)} · ${asset.subtitle}`}
            >
              <Icon name={asset.icon} className="text-muted-foreground size-4" />
              <span className="flex flex-1 flex-col leading-tight">
                <span className="text-sm font-medium">{t(asset.labelKey)}</span>
                <span className="text-muted-foreground text-xs">{asset.subtitle}</span>
              </span>
              {assetView === asset.id && <Icon name="check" className="size-4" />}
            </DropdownMenuItem>
          ))}
          <DropdownMenuSeparator />
          <ThemeItems onOpenPalettes={() => setPalettesOpen(true)} />
          <DropdownMenuSeparator />
          <LanguageItems />
          <DropdownMenuSeparator />
          {appVersion && <div className="text-muted-foreground px-2 py-1.5 font-mono text-xs">kawai v{appVersion}</div>}
          {/* Account deletion — destructive on purpose, parked far from the
              sign-out item it resembles. The dialog re-confirms with the
              password before anything is removed. Only shown signed-in:
              `userId` is null while the auth gate owns the screen. */}
          {userId && (
            <DropdownMenuItem
              className="gap-2 cursor-pointer text-destructive focus:text-destructive"
              onClick={() => setDeleteOpen(true)}
            >
              <Icon name="trash-2" className="size-4" />
              {t("profileDropdown.deleteAccount")}
            </DropdownMenuItem>
          )}
          <DropdownMenuItem className="gap-2 cursor-pointer" onClick={onLogout}>
            <Icon name="log-out" className="text-muted-foreground size-4" />
            {t("profileDropdown.signOut")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <ThemePickerDialog open={palettesOpen} onOpenChange={setPalettesOpen} />
      <DeleteAccountDialog open={deleteOpen} onOpenChange={setDeleteOpen} userId={userId} onDeleted={onLogout} />
    </div>
  );
}
