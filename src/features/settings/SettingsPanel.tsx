import { AiSettings } from "./AiSettings";
import { GitKrakenSettings } from "./GitKrakenSettings";
import { getSetting, setSetting } from "../../ipc/commands";
import { useEffect, useRef, useState } from "react";
import { AgentStatusTools } from "../agents/AgentStatusTools";
import { useRepos } from "../../store/repos";
import { useT } from "../../i18n/useT";
import { LANGS, type Lang } from "../../i18n/dict";
import { THEME_VARS, THEME_VAR_LABELS, basePalette, type ThemeMode } from "../../theme";

const inputProps = {
  autoComplete: "off",
  autoCorrect: "off",
  autoCapitalize: "off",
  spellCheck: false,
} as const;

/**
 * Unified settings (SPEC §M7 / UX consolidation): language, commit signing and
 * a launcher for the keyboard-shortcuts editor. Centralises what used to be
 * scattered across the toolbar and sidebar.
 */
export function SettingsPanel() {
  const t = useT();
  const open = useRepos((s) => s.settingsOpen);
  const setSettings = useRepos((s) => s.setSettings);
  const section = useRepos((s) => s.settingsSection);
  const availableAgents = useRepos((s) => s.agents).filter((agent) => agent.available);
  const defaultAgent = useRepos((s) => s.defaultAgent);
  const setDefaultAgent = useRepos((s) => s.setDefaultAgent);
  const [savingAgent, setSavingAgent] = useState(false);

  async function saveAgent(id: string) {
    setSavingAgent(true);
    try {
      await setDefaultAgent(id);
    } finally {
      setSavingAgent(false);
    }
  }
  const externalTools = useRef<HTMLElement>(null);
  useEffect(() => {
    if (open && section === "externalTools") {
      externalTools.current?.scrollIntoView?.({ block: "start" });
      externalTools.current?.focus({ preventScroll: true });
    }
  }, [open, section]);
  const lang = useRepos((s) => s.lang);
  const setLang = useRepos((s) => s.setLang);
  const signing = useRepos((s) => s.signing);
  const saveSigning = useRepos((s) => s.saveSigning);
  const setShortcuts = useRepos((s) => s.setShortcuts);
  const setProfilesOpen = useRepos((s) => s.setProfilesOpen);
  const appearance = useRepos((s) => s.appearance);
  const setThemeMode = useRepos((s) => s.setThemeMode);
  const setUiScale = useRepos((s) => s.setUiScale);
  const setWorktreeTabs = useRepos((s) => s.setWorktreeTabs);
  const setIconTheme = useRepos((s) => s.setIconTheme);
  const setThemeVar = useRepos((s) => s.setThemeVar);
  const resetTheme = useRepos((s) => s.resetTheme);
  const busy = useRepos((s) => s.busy);

  const themeBase = basePalette(appearance.mode);
  const themeModes: { code: ThemeMode; key: string }[] = [
    { code: "system", key: "theme.system" },
    { code: "dark", key: "theme.dark" },
    { code: "light", key: "theme.light" },
  ];

  const [gitPath, setGitPath] = useState("");
  const [savedGitPath, setSavedGitPath] = useState("");
  const [gitError, setGitError] = useState("");
  const [savingGit, setSavingGit] = useState(false);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    setGitError("");
    void getSetting("git.executable").then(
      (value) => {
        if (cancelled) return;
        setGitPath(value ?? "");
        setSavedGitPath(value ?? "");
      },
      (error: unknown) => { if (!cancelled) setGitError(String(error)); },
    );
    return () => { cancelled = true; };
  }, [open]);

  async function saveGitExecutable() {
    const value = gitPath.trim();
    setSavingGit(true);
    setGitError("");
    try {
      await setSetting("git.executable", value);
      setGitPath(value);
      setSavedGitPath(value);
      const state = useRepos.getState();
      if (state.selected) {
        await Promise.all([state.refreshStatus(), state.loadBranches(), state.loadGraph()]);
      }
    } catch (error) {
      setGitError(String(error));
    } finally {
      setSavingGit(false);
    }
  }

  const [signEnabled, setSignEnabled] = useState(false);
  const [signFormat, setSignFormat] = useState("openpgp");
  const [signKey, setSignKey] = useState("");

  // Seed the signing form from config whenever the panel opens.
  useEffect(() => {
    if (open && signing) {
      setSignEnabled(signing.sign);
      setSignFormat(signing.format || "openpgp");
      setSignKey(signing.key);
    }
  }, [open, signing]);

  if (!open) return null;

  return (
    <div className="palette-backdrop" onClick={() => setSettings(false)}>
      <div
        className="settings"
        role="dialog"
        aria-modal="true"
        aria-label={t("settings.title")}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="settings__head">
          <span className="settings__title">{t("settings.title")}</span>
          <button className="diff-close" onClick={() => setSettings(false)} title={t("settings.title")}>
            ✕
          </button>
        </div>
        <div className="settings__body">
          <section className="settings__group" ref={externalTools} tabIndex={-1}
            aria-label={t("settings.externalTools")}>
            <h4>{t("settings.externalTools")}</h4>
            <label className="settings__row">
              <span>{t("agents.codingAgent")}</span>
              <select className="rebase-action" value={defaultAgent} disabled={savingAgent}
                onChange={(event) => void saveAgent(event.target.value)}>
                <option value="">{t("agents.automatic")}</option>
                <option value="shell">{t("agents.shellOnly")}</option>
                {defaultAgent && defaultAgent !== "shell" && !availableAgents.some(({ id }) => id === defaultAgent) && (
                  <option value={defaultAgent} disabled>{t("agents.unavailable", { agent: defaultAgent })}</option>
                )}
                {availableAgents.map(({ id, name }) => <option key={id} value={id}>{name}</option>)}
              </select>
            </label>
            <AgentStatusTools />
          </section>
          <section className="settings__group">
            <h4>{t("settings.gitExecutable")}</h4>
            <div className="settings__row">
              <input className="modal-input" value={gitPath}
                aria-label={t("settings.gitExecutable")}
                placeholder={t("settings.defaultGit")} {...inputProps}
                disabled={savingGit}
                onChange={(event) => setGitPath(event.target.value)} />
              <button className="btn" disabled={!!busy || savingGit || gitPath.trim() === savedGitPath}
                onClick={() => void saveGitExecutable()}>{t("settings.saveGit")}</button>
            </div>
            {gitError && <p role="alert">{gitError}</p>}
          </section>
          <section className="settings__group">
            <h4>{t("settings.appearance")}</h4>
            <label className="settings__row">
              <input type="checkbox" checked={appearance.worktreeTabs}
                onChange={(event) => setWorktreeTabs(event.target.checked)} />
              {t("worktrees.tabs")}
            </label>
            <div className="settings__row">
              <span className="sign-label">{t("settings.theme")}</span>
              <div className="seg">
                {themeModes.map((m) => (
                  <button
                    key={m.code}
                    className={"seg__btn" + (appearance.mode === m.code ? " seg__btn--on" : "")}
                    onClick={() => setThemeMode(m.code)}
                  >
                    {t(m.key)}
                  </button>
                ))}
              </div>
            </div>
            <div className="settings__row">
              <span className="sign-label">{t("settings.iconStyle")}</span>
              <div className="seg">
                <button
                  className={"seg__btn" + (appearance.iconTheme === "lucide" ? " seg__btn--on" : "")}
                  onClick={() => setIconTheme("lucide")}
                >
                  {t("icon.lucide")}
                </button>
                <button
                  className={"seg__btn" + (appearance.iconTheme === "fantasy" ? " seg__btn--on" : "")}
                  onClick={() => setIconTheme("fantasy")}
                >
                  {t("icon.fantasy")}
                </button>
              </div>
            </div>
            <div className="settings__row">
              <span className="sign-label">{t("settings.scale")}</span>
              <input
                type="range"
                min={0.8}
                max={1.3}
                step={0.05}
                value={appearance.scale}
                onChange={(e) => setUiScale(Number(e.target.value))}
                style={{ flex: 1 }}
              />
              <span className="settings__scale-val">{Math.round(appearance.scale * 100)}%</span>
            </div>
            <details className="settings__customize">
              <summary>{t("settings.customize")}</summary>
              <div className="theme-grid">
                {THEME_VARS.map((v) => (
                  <label key={v} className="theme-swatch" title={v}>
                    <input
                      type="color"
                      value={appearance.custom[v] || themeBase[v]}
                      onChange={(e) => setThemeVar(v, e.target.value)}
                    />
                    <span>{THEME_VAR_LABELS[v]}</span>
                  </label>
                ))}
              </div>
              <button className="tbtn" onClick={() => resetTheme()}>
                {t("settings.resetTheme")}
              </button>
            </details>
          </section>

          <section className="settings__group">
            <h4>{t("settings.language")}</h4>
            <select
              className="sign-select settings__input"
              value={lang}
              onChange={(e) => setLang(e.target.value as Lang)}
            >
              {LANGS.map((l) => (
                <option key={l.code} value={l.code}>
                  {l.label}
                </option>
              ))}
            </select>
          </section>

          <section className="settings__group">
            <h4>{t("settings.signing")}</h4>
            <label className="sign-check">
              <input
                type="checkbox"
                checked={signEnabled}
                onChange={(e) => setSignEnabled(e.target.checked)}
              />
              {t("settings.sign.enable")}
            </label>
            <div className="settings__row">
              <span className="sign-label">{t("settings.sign.format")}</span>
              <select
                className="sign-select"
                value={signFormat}
                onChange={(e) => setSignFormat(e.target.value)}
              >
                <option value="openpgp">GPG (openpgp)</option>
                <option value="ssh">SSH</option>
              </select>
            </div>
            <input
              className="new-branch__input settings__input"
              {...inputProps}
              placeholder={signFormat === "ssh" ? t("settings.sign.keySsh") : t("settings.sign.keyGpg")}
              value={signKey}
              onChange={(e) => setSignKey(e.target.value)}
            />
            <button
              className="tbtn tbtn--primary"
              disabled={!!busy}
              onClick={() => saveSigning(signEnabled, signFormat, signKey.trim())}
            >
              {t("settings.sign.save")}
            </button>
          </section>

          <section className="settings__group">
            <h4>{t("settings.profiles")}</h4>
            <button
              className="tbtn"
              onClick={() => {
                setSettings(false);
                setProfilesOpen(true);
              }}
            >
              {t("settings.profiles.open")}
            </button>
          </section>

          <AiSettings />
          <GitKrakenSettings />
          <section className="settings__group">
            <h4>{t("settings.shortcuts")}</h4>
            <button
              className="tbtn"
              onClick={() => {
                setSettings(false);
                setShortcuts(true);
              }}
            >
              {t("settings.shortcuts.open")}
            </button>
          </section>
        </div>
      </div>
    </div>
  );
}
