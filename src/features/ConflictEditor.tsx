import { AiModelPicker } from "./AiModelPicker";
import { useEffect, useState } from "react";
import { useRepos } from "../store/repos";
import { aiConflictDraft, conflictContent } from "../ipc/commands";
import { useT } from "../i18n/useT";
import { useDiffSearch } from "./useDiffSearch";

type Choice = "ours" | "theirs" | "both" | "suggestion";

interface TextSeg {
  kind: "text";
  lines: string[];
}
interface ConflictSeg {
  kind: "conflict";
  ours: string[];
  theirs: string[];
  base: string[] | null;
  replacement?: string[];
  choice: Choice | null;
}
type Seg = TextSeg | ConflictSeg;

// Split a conflicted file into plain-text runs and conflict blocks. Handles the
// default markers and keeps the optional diff3 base for resolution proposals.
function parse(content: string): Seg[] {
  const lines = content.split("\n");
  const segs: Seg[] = [];
  let text: string[] = [];
  const flush = () => {
    if (text.length) segs.push({ kind: "text", lines: text });
    text = [];
  };
  let i = 0;
  while (i < lines.length) {
    if (lines[i].startsWith("<<<<<<<")) {
      flush();
      i++;
      const ours: string[] = [];
      while (i < lines.length && !lines[i].startsWith("=======") && !lines[i].startsWith("|||||||")) {
        ours.push(lines[i++]);
      }
      let base: string[] | null = null;
      if (i < lines.length && lines[i].startsWith("|||||||")) {
        base = [];
        i++;
        while (i < lines.length && !lines[i].startsWith("=======")) base.push(lines[i++]);
      }
      i++; // skip =======
      const theirs: string[] = [];
      while (i < lines.length && !lines[i].startsWith(">>>>>>>")) {
        theirs.push(lines[i++]);
      }
      i++; // skip >>>>>>>
      segs.push({ kind: "conflict", ours, theirs, base, choice: null });
    } else {
      text.push(lines[i++]);
    }
  }
  flush();
  return segs;
}

export function ConflictEditor({
  repoPath,
  file,
  onClose,
}: {
  repoPath: string;
  file: string;
  onClose: () => void;
}) {
  const t = useT();
  const saveResolution = useRepos((s) => s.saveResolution);
  const openMergetool = useRepos((s) => s.openMergetool);
  const [original, setOriginal] = useState("");
  const [aiOpen, setAiOpen] = useState(false);
  const [model, setModel] = useState("");
  const [aiError, setAiError] = useState("");
  const [generating, setGenerating] = useState<number>();
  const [draft, setDraft] = useState<{ index: number; text: string }>();
  const [segs, setSegs] = useState<Seg[] | null>(null);
  const search = useDiffSearch<HTMLDivElement>(segs);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let active = true;
    conflictContent(repoPath, file).then(
      (content) => {
        if (!active) return;
        setOriginal(content);
        setSegs(parse(content));
      },
      (failure: unknown) => { if (active) setErr(String(failure)); },
    );
    return () => { active = false; };
  }, [repoPath, file]);

  const choose = (idx: number, choice: Choice, replacement?: string[]) =>
    setSegs((s) => s && s.map((seg, i) =>
      i === idx && seg.kind === "conflict" ? { ...seg, choice, replacement } : seg));

  async function suggest(index: number, segment: ConflictSeg) {
    setGenerating(index);
    setDraft(undefined);
    setAiError("");
    const normalize = (lines: string[]) => lines.map((line) => line.replace(/\r$/, ""));
    try {
      const lines = await aiConflictDraft({
        ours: normalize(segment.ours),
        theirs: normalize(segment.theirs),
        base: segment.base ? normalize(segment.base) : null,
      }, model);
      setDraft({ index, text: lines.join("\n") });
    } catch (failure) {
      setAiError(String(failure));
    } finally {
      setGenerating(undefined);
    }
  }

  function useSuggestion(index: number, text: string) {
    const lines = text === "" ? [] : text.split("\n");
    if (lines.some((line) => /^(<<<<<<<|\|\|\|\|\|\|\||=======|>>>>>>>)/.test(line))) {
      setAiError(t("conflict.unresolvedDraft"));
      return;
    }
    const replacement = original.includes("\r\n") ? lines.map((line) => line + "\r") : lines;
    choose(index, "suggestion", replacement);
    setDraft(undefined);
    setAiError("");
  }

  const conflicts = (segs?.filter((s) => s.kind === "conflict") as ConflictSeg[] | undefined) ?? [];
  const allResolved = conflicts.length > 0 && conflicts.every((s) => s.choice !== null);

  async function save() {
    if (!segs || useRepos.getState().selected?.path !== repoPath) return;
    const out: string[] = [];
    for (const seg of segs) {
      if (seg.kind === "text") out.push(...seg.lines);
      else if (seg.choice === "ours") out.push(...seg.ours);
      else if (seg.choice === "theirs") out.push(...seg.theirs);
      else if (seg.choice === "both") out.push(...seg.ours, ...seg.theirs);
      else if (seg.replacement) out.push(...seg.replacement);
    }
    setBusy(true);
    const saved = await saveResolution(file, out.join("\n"), original);
    setBusy(false);
    if (saved) onClose();
  }

  const dim = (seg: ConflictSeg, side: "ours" | "theirs") =>
    seg.choice && seg.choice !== "both" && seg.choice !== side ? " cflt-dim" : "";

  return (
    <div className="diff-overlay" onKeyDown={search.onKeyDown}>
      <div className="diff-header">
        <span className="diff-title">{file}</span>
        <span className="hunk-mode">{t("conflict.help")}</span>
        <button className="tbtn" onClick={() => openMergetool(file)} title="Open in external merge tool">
          {t("conflict.externalTool")}
        </button>
        <button className="diff-close" onClick={onClose} title="Close">
          ✕
        </button>
      </div>
      {search.searchBar}
      <div className="diff-body hunk-body" ref={search.viewport} tabIndex={0} autoFocus>
        {err && <div className="graph-msg error">{err}</div>}
        {!err && !segs && <div className="graph-msg">{t("common.loading")}</div>}
        {conflicts.length > 0 && (
          <div className="cflt-actions">
            {aiOpen ? (
              <AiModelPicker disabled={generating !== undefined || busy} onModel={(selection) => {
                setModel(selection);
                setDraft(undefined);
                setAiError("");
              }} />
            ) : (
              <button className="tbtn" disabled={busy} onClick={() => setAiOpen(true)}>
                {t("ai.draft")}
              </button>
            )}
            {aiError && <span role="alert">{aiError}</span>}
          </div>
        )}
        {segs &&
          segs.map((seg, i) =>
            seg.kind === "text" ? (
              seg.lines.join("").trim() === "" ? null : (
                <pre key={i} className="cflt-context" data-diff-text>
                  {seg.lines.join("\n")}
                </pre>
              )
            ) : (
              <div key={i} className="cflt">
                <div className="cflt-actions">
                  <button
                    className={"tbtn" + (seg.choice === "ours" ? " tbtn--primary" : "")}
                    onClick={() => choose(i, "ours")}
                  >
                    Ours
                  </button>
                  <button
                    className={"tbtn" + (seg.choice === "theirs" ? " tbtn--primary" : "")}
                    onClick={() => choose(i, "theirs")}
                  >
                    Theirs
                  </button>
                  <button
                    className={"tbtn" + (seg.choice === "both" ? " tbtn--primary" : "")}
                    onClick={() => choose(i, "both")}
                  >
                    Both
                  </button>
                  {model && (
                    <button className="tbtn" disabled={generating !== undefined || busy}
                      onClick={() => void suggest(i, seg)}>
                      {t(generating === i ? "common.loading" : "conflict.suggest")}
                    </button>
                  )}
                </div>
                <pre data-diff-text className={"cflt-ours" + dim(seg, "ours")}>{seg.ours.join("\n") || " "}</pre>
                <pre data-diff-text className={"cflt-theirs" + dim(seg, "theirs")}>{seg.theirs.join("\n") || " "}</pre>
                {draft?.index === i && (
                  <div className="cflt-suggestion">
                    <textarea className="commit-msg" rows={6} aria-label={t("conflict.suggestion")}
                      value={draft.text} onChange={(event) => setDraft({ index: i, text: event.target.value })} />
                    <button className="tbtn" onClick={() => useSuggestion(i, draft.text)}>{t("pr.applyDraft")}</button>
                    <button className="link-btn" onClick={() => setDraft(undefined)}>{t("common.cancel")}</button>
                  </div>
                )}
                {seg.choice === "suggestion" && (
                  <pre data-diff-text className="cflt-context cflt-suggestion" aria-label={t("conflict.suggestion")}>
                    {seg.replacement?.join("\n")}
                  </pre>
                )}
              </div>
            ),
          )}
      </div>
      <div className="cflt-footer">
        <span className="detail-sub">
          {t("conflict.blocksResolved", {
            n: conflicts.filter((s) => s.choice !== null).length,
            m: conflicts.length,
          })}
        </span>
        <button className="tbtn tbtn--primary" disabled={!allResolved || busy} onClick={save}>
          {busy ? t("common.loading") : t("conflict.save")}
        </button>
      </div>
    </div>
  );
}
