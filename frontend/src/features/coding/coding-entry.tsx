/** The Coding mode's mount point — picks the redesigned page (default) or
 *  the classic omp-skin page from the persisted UI flag. Both pages implement
 *  the same `active` contract (re-sync on re-entry, cancel the stream on
 *  teardown); the flag flip remounts, so both pages disable their toggle
 *  while a run is in flight.
 */

import { CodingPage } from "./coding-page";
import { CodingPageV2 } from "./coding-page-v2";
import { useCodingUi } from "./coding-ui-flag";

export function CodingMode({ active }: { active: boolean }) {
  const ui = useCodingUi();
  return ui === "classic" ? <CodingPage active={active} /> : <CodingPageV2 active={active} />;
}
