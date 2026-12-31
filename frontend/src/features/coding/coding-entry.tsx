/** The Coding mode's mount point — the omp-collab chat surface (`CodingPage`).
 *  Chat is the shipping surface: the glass header, inset panel, gutter-labeled
 *  transcript, omp tool cards and docked composer ported from oh-my-pi's
 *  `packages/collab-web`. The tabbed Vibe/History workbench stays on disk for
 *  later; mounting it is a separate step, not the default chat experience.
 */

import { CodingPage } from "./coding-page";

export function CodingMode({ active }: { active: boolean }) {
  return <CodingPage active={active} />;
}
