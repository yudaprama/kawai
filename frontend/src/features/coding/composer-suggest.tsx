/** The composer's autocomplete popup (omp's completion popup, kawai chrome):
 *  a floating listbox above the textarea. Commands render `/name — what it
 *  does`; files render their workspace-relative path. Picking happens on
 *  mouse DOWN (never click) so the textarea keeps focus and the caret.
 */
import { Icon } from "@/components/shared/icon";
import { cn } from "@/lib/utils";
import type { ComposerSuggestion } from "./composer-commands";

export function ComposerSuggest({
  emptyLabel,
  items,
  onPick,
  selected,
}: {
  emptyLabel: string;
  items: ComposerSuggestion[];
  onPick: (index: number) => void;
  selected: number;
}) {
  if (items.length === 0) {
    return (
      <div className="bg-card text-muted-foreground absolute right-0 bottom-full left-0 z-10 mb-1 rounded-md border px-3 py-2 text-xs shadow-md">
        {emptyLabel}
      </div>
    );
  }
  return (
    <div
      className="bg-card absolute right-0 bottom-full left-0 z-10 mb-1 max-h-56 overflow-y-auto rounded-md border py-1 shadow-md"
      role="listbox"
    >
      {items.map((item, i) => (
        <button
          aria-selected={i === selected}
          className={cn(
            "flex w-full items-center gap-2 px-3 py-1.5 text-left text-xs",
            i === selected ? "bg-accent text-accent-foreground" : "text-foreground",
          )}
          key={item.kind === "command" ? `cmd:${item.command.name}` : `file:${item.path}`}
          onMouseDown={(e) => {
            e.preventDefault();
            onPick(i);
          }}
          role="option"
          type="button"
        >
          {item.kind === "command" ? (
            <>
              <span className="text-primary w-16 shrink-0 font-mono">/{item.command.name}</span>
              <span className="text-muted-foreground truncate">{item.command.description}</span>
            </>
          ) : (
            <>
              <Icon className="text-muted-foreground size-3.5 shrink-0" name="file" />
              <span className="truncate font-mono">{item.path}</span>
            </>
          )}
        </button>
      ))}
    </div>
  );
}
