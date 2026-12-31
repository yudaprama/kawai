/** Workspace identity types and omp's `lib/format.ts` home-relative, middle-elided
 *  path helper ("~/…/src/coding"), shared by the Coding page and its workspace hook.
 */

export interface WorkspaceInfo {
  path: string;
  label: string;
}

export type WorkspaceRecent = WorkspaceInfo & { lastUsedAt: number };

export function shortenPath(p: string): string {
  if (p.length === 0) return "";
  let out = p.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, "~");
  const segs = out.split("/");
  if (segs.length > 4) out = `${segs[0]}/…/${segs.slice(-2).join("/")}`;
  return out;
}
