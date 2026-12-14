import { save } from "@tauri-apps/plugin-dialog";
import { translate } from "../../i18n/dict";
import { rangePatch, writePatchFile } from "../../ipc/commands";
import { useRepos } from "../../store/repos";

export async function savePatch(bytes: number[]) {
  const file = await save({
    defaultPath: "changes.patch",
    filters: [{ name: "Git patch", extensions: ["patch", "diff"] }],
  });
  if (file) await writePatchFile(file, bytes);
}

export async function exportRepoPatch(path: string, commits: string[], workingTree: boolean) {
  const { selected, lang } = useRepos.getState();
  if (selected?.path !== path) return;
  try {
    const bytes = await rangePatch(path, commits, workingTree);
    if (useRepos.getState().selected !== selected) return;
    if (bytes.length) await savePatch(bytes);
    else useRepos.setState({ info: translate(lang, "graph.emptyRange") });
  } catch (failure) {
    if (useRepos.getState().selected === selected) useRepos.setState({ error: String(failure) });
  }
}
