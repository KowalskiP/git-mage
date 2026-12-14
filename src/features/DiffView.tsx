import { useEffect, useRef, useState } from "react";
import { MergeView, unifiedMergeView } from "@codemirror/merge";
import { EditorView, keymap, lineNumbers } from "@codemirror/view";
import { EditorState } from "@codemirror/state";
import { selectAll } from "@codemirror/commands";
import { search, searchKeymap } from "@codemirror/search";
import { oneDark } from "@codemirror/theme-one-dark";
import { diffSides } from "../ipc/commands";
import { useRepos } from "../store/repos";
import { useT } from "../i18n/useT";
import { WIP_SHA, type DiffSides } from "../types/git";

interface Props {
  repoPath: string;
  sha: string;
  file: string;
  oldPath?: string;
  onClose: () => void;
}

type State = "loading" | "ready" | "binary" | "error";
type Mode = "split" | "inline";

const readOnly = [
  EditorView.editable.of(false),
  EditorState.readOnly.of(true),
  EditorView.contentAttributes.of({ tabindex: "0" }),
  search({ top: true }),
  keymap.of([{ key: "Mod-a", run: selectAll }, ...searchKeymap]),
  lineNumbers(),
  EditorView.lineWrapping,
  oneDark,
  EditorView.theme({ "&": { fontSize: "12px" } }),
];

const collapse = { margin: 3, minSize: 4 };

export function DiffView({ repoPath, sha, file, oldPath, onClose }: Props) {
  const t = useT();
  const setBlameView = useRepos((s) => s.setBlameView);
  const setHistoryView = useRepos((s) => s.setHistoryView);
  const workingStatus = useRepos((s) => sha === WIP_SHA ? s.status : null);
  // Blame/history at this commit; "" (working tree) for the WIP node.
  const rev = sha === WIP_SHA ? "" : sha;
  const hostRef = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<State>("loading");
  const [data, setData] = useState<DiffSides | null>(null);
  const [mode, setMode] = useState<Mode>("split");
  const [err, setErr] = useState("");

  // Reload mutable diffs after the repository watcher refreshes status.
  useEffect(() => {
    let alive = true;
    setState("loading");
    setData(null);
    diffSides(repoPath, sha, file, oldPath)
      .then((d) => {
        if (!alive) return;
        if (d.binary) setState("binary");
        else {
          setData(d);
          setState("ready");
        }
      })
      .catch((e) => {
        if (alive) {
          setErr(String(e));
          setState("error");
        }
      });
    return () => {
      alive = false;
    };
  }, [repoPath, sha, file, oldPath, workingStatus]);

  // (Re)build the CodeMirror view when the data or the mode changes.
  useEffect(() => {
    if (state !== "ready" || !data || !hostRef.current) return;
    const host = hostRef.current;
    host.innerHTML = "";
    let cm: { destroy(): void };
    if (mode === "split") {
      const merge = new MergeView({
        a: { doc: data.oldText, extensions: readOnly },
        b: { doc: data.newText, extensions: readOnly },
        parent: host,
        gutter: true,
        highlightChanges: true,
        collapseUnchanged: collapse,
      });
      cm = merge;
      merge.b.focus();
    } else {
      const editor = new EditorView({
        doc: data.newText,
        parent: host,
        extensions: [
          ...readOnly,
          unifiedMergeView({
            original: data.oldText,
            mergeControls: false,
            gutter: true,
            collapseUnchanged: collapse,
          }),
        ],
      });
      cm = editor;
      editor.focus();
    }
    return () => cm.destroy();
  }, [state, data, mode]);

  return (
    <div className="diff-overlay">
      <div className="diff-header">
        <span className="diff-title">{file}</span>
        <button
          className="link-btn"
          onClick={() => setHistoryView({ file, rev })}
          title={t("diff.history")}
        >
          {t("diff.history")}
        </button>
        <button className="link-btn" onClick={() => setBlameView({ file, rev })} title="Blame">
          Blame
        </button>
        <div className="seg seg--diff">
          <button
            className={"seg__btn" + (mode === "split" ? " seg__btn--on" : "")}
            onClick={() => setMode("split")}
          >
            {t("diff.split")}
          </button>
          <button
            className={"seg__btn" + (mode === "inline" ? " seg__btn--on" : "")}
            onClick={() => setMode("inline")}
          >
            {t("diff.inline")}
          </button>
        </div>
        <button className="diff-close" onClick={onClose} title="Close diff">
          ✕
        </button>
      </div>
      <div className="diff-body">
        {state === "loading" && <div className="graph-msg">{t("diff.loadingDiff")}</div>}
        {state === "binary" && <div className="graph-msg">{t("diff.binary")}</div>}
        {state === "error" && <div className="graph-msg error">{err}</div>}
        <div ref={hostRef} className="cm-merge" style={{ display: state === "ready" ? "block" : "none" }} />
      </div>
    </div>
  );
}
