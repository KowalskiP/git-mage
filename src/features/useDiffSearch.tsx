import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useT } from "../i18n/useT";

interface Match {
  node: Node;
  start: number;
  length: number;
}

export function useDiffSearch<T extends HTMLElement>(content: unknown) {
  const t = useT();
  const viewport = useRef<T>(null);
  const input = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [matches, setMatches] = useState<Match[]>([]);
  const [index, setIndex] = useState(0);

  useEffect(() => {
    const list: Match[] = [];
    if (open && query && viewport.current) {
      const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
      for (const element of viewport.current.querySelectorAll("[data-diff-text]")) {
        const nodes = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
        for (let node = nodes.nextNode(); node; node = nodes.nextNode()) {
          for (const match of (node.textContent ?? "").matchAll(pattern)) {
            list.push({ node, start: match.index, length: match[0].length });
          }
        }
      }
    }
    setIndex(0);
    setMatches(list);
  }, [open, query, content]);

  useEffect(() => {
    const match = matches[index];
    const container = viewport.current;
    const selection = window.getSelection();
    if (!match || !container?.contains(match.node) || !selection) return;
    const range = document.createRange();
    range.setStart(match.node, match.start);
    range.setEnd(match.node, match.start + match.length);
    selection.removeAllRanges();
    selection.addRange(range);
    const rect = range.getBoundingClientRect?.();
    if (rect) {
      const bounds = container.getBoundingClientRect();
      if (rect.top < bounds.top || rect.bottom > bounds.bottom) {
        container.scrollTop += rect.top - bounds.top - container.clientHeight / 3;
      }
      if (rect.left < bounds.left || rect.right > bounds.right) {
        container.scrollLeft += rect.left - bounds.left - container.clientWidth / 3;
      }
    }
    return () => {
      if (selection.rangeCount && selection.getRangeAt(0) === range) selection.removeAllRanges();
    };
  }, [matches, index]);

  function move(delta: number) {
    if (matches.length) setIndex((previous) => (previous + delta + matches.length) % matches.length);
  }

  function close() {
    setOpen(false);
    viewport.current?.focus();
  }

  function onKeyDown(event: KeyboardEvent) {
    const key = event.key.toLowerCase();
    if (key === "escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      close();
      return;
    }
    const modifier = /Mac|iPhone|iPad/.test(navigator.platform) ? event.metaKey : event.ctrlKey;
    if (event.defaultPrevented || !modifier || event.altKey || event.shiftKey) return;
    if (key === "f" && viewport.current?.querySelector("[data-diff-text]")) {
      event.preventDefault();
      setOpen(true);
      input.current?.focus();
      input.current?.select();
    } else if (key === "a" && viewport.current?.contains(event.target as Node)
      && !(event.target instanceof HTMLElement && event.target.closest("input, textarea, [contenteditable=true]"))) {
      const selection = window.getSelection();
      if (!selection) return;
      event.preventDefault();
      const range = document.createRange();
      range.selectNodeContents(viewport.current);
      selection.removeAllRanges();
      selection.addRange(range);
    }
  }

  const searchBar = open && (
    <form className="diff-search" role="search" onSubmit={(event) => event.preventDefault()}>
      <input ref={input} autoFocus type="search" value={query} aria-label={t("diff.find")}
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            move(event.shiftKey ? -1 : 1);
          }
        }} />
      <span role="status">{query && (matches.length ? `${index + 1} / ${matches.length}` : t("diff.noMatches"))}</span>
      <button type="button" className="tbtn" disabled={!matches.length}
        aria-label={t("diff.previousMatch")} onClick={() => move(-1)}>↑</button>
      <button type="button" className="tbtn" disabled={!matches.length}
        aria-label={t("diff.nextMatch")} onClick={() => move(1)}>↓</button>
      <button type="button" className="tbtn" onClick={close}>{t("common.cancel")}</button>
    </form>
  );

  return { viewport, onKeyDown, searchBar };
}
