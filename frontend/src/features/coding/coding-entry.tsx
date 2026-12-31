/** The Coding mode's mount point — the omp-collab chat surface (`CodingPage`).
 *  Chat is the shipping surface: the glass header, inset panel, gutter-labeled
 *  transcript, omp tool cards and docked composer ported from oh-my-pi's
 *  `packages/collab-web`, styled with kawai's design system. The run engine
 *  still supports `/vibe` directives and the header's Past-runs/Checkpoints
 *  docks; there is no separate tab UI.
 */

import { CodingPage } from "./coding-page";

export function CodingMode({ active }: { active: boolean }) {
  return <CodingPage active={active} />;
}
