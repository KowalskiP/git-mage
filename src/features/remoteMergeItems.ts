import { translate } from "../i18n/dict";
import { remoteMergeRelation } from "../ipc/commands";
import { useRepos } from "../store/repos";
import type { MenuItem } from "./ContextMenu";

export async function remoteMergeItems(path: string, remote: string, current: string): Promise<MenuItem[]> {
  const relation = await remoteMergeRelation(path, remote);
  if (relation === "contained") return [];
  const merge = (fastForward?: boolean) => {
    const state = useRepos.getState();
    if (state.selected?.path === path && state.status?.branch === current) {
      void state.merge(`refs/remotes/${remote}`, fastForward);
    }
  };
  const items = [{ label: `Merge into ${current}`, onClick: () => merge() }];
  if (relation === "fastForward") {
    items.unshift({ label: `Fast-forward ${current}`, onClick: () => merge(true) });
  }
  if (relation === "diverged") {
    items.unshift({
      label: translate(useRepos.getState().lang, "merge.preview"),
      onClick: () => {
        const state = useRepos.getState();
        if (state.selected?.path === path && state.status?.branch === current) {
          state.setRemoteMergePreview({ path, remote, into: current });
        }
      },
    });
  }
  return items;
}
