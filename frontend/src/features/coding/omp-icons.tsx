import { type ReactNode, useId } from "react";

/** The omp π mark, verbatim from collab-web `OmpMark.tsx` — the brand glyph
 *  filled with the `--sh-mark-a/b/c` gradient (omp-skin.ts). */
export function OmpMark({ size = 22 }: { size?: number }): ReactNode {
  const gradient = `omp-mark-${useId().replace(/:/g, "")}`;
  return (
    <svg aria-hidden="true" className="sh-mark" height={size} viewBox="0 0 64 64" width={size}>
      <defs>
        <linearGradient id={gradient} x1="0" x2="1" y1="0" y2="1">
          <stop offset="0" style={{ stopColor: "var(--sh-mark-a)" }} />
          <stop offset=".5" style={{ stopColor: "var(--sh-mark-b)" }} />
          <stop offset="1" style={{ stopColor: "var(--sh-mark-c)" }} />
        </linearGradient>
      </defs>
      <path d="M10 14h44v9H43v33h-9V23h-9v22h-9V23H10z" fill={`url(#${gradient})`} />
    </svg>
  );
}

/** lucide-react stand-ins for the four glyphs omp's shell uses — exact
 *  lucide path data, kawai carries no lucide runtime (see the repo's Icon
 *  seam). Rendered at omp's sizes: Send 12, Square 11, PanelRight/LogOut 14. */
function lucide(size: number, children: ReactNode): ReactNode {
  return (
    <svg
      aria-hidden={true}
      fill="none"
      height={size}
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth={2}
      viewBox="0 0 24 24"
      width={size}
    >
      {children}
    </svg>
  );
}

export function SendHorizontal({ size = 12 }: { size?: number }): ReactNode {
  return lucide(
    size,
    <>
      <path d="M3.714 3.048a.498.498 0 0 0-.683.627l2.843 7.627a2 2 0 0 1 0 1.396l-2.842 7.627a.498.498 0 0 0 .682.627l18-8.5a.5.5 0 0 0 0-.904z" />
      <path d="M6 12h16" />
    </>,
  );
}

export function Square({ size = 11 }: { size?: number }): ReactNode {
  return lucide(size, <rect height="18" rx="2" width="18" x="3" y="3" />);
}

export function PanelRight({ size = 14 }: { size?: number }): ReactNode {
  return lucide(
    size,
    <>
      <rect height="18" rx="2" width="18" x="3" y="3" />
      <path d="M15 3v18" />
    </>,
  );
}

export function LogOut({ size = 14 }: { size?: number }): ReactNode {
  return lucide(
    size,
    <>
      <path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4" />
      <polyline points="16 17 21 12 16 7" />
      <line x1="21" x2="9" y1="12" y2="12" />
    </>,
  );
}
