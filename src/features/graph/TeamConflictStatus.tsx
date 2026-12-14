import { useEffect, useRef, useState } from "react";
import {
  cloudTeamConflicts, inviteConflictAuthor, publishTeamActivity, syncTeamActivity, withdrawTeamActivity, type CloudTeamConflict, getSetting, setSetting, gitKrakenHasCredential, gitKrakenOrganizations, gitKrakenOrganizationMembers,
  previewTeamMergeConflicts, type TeamMergeConflict,
} from "../../ipc/commands";
import { useT } from "../../i18n/useT";
import { PublishCloudPatchModal } from "../forge/PublishCloudPatchModal";
import { useRepos } from "../../store/repos";

const TEAM_ACTIVITY_REFRESH_MS = 30_000;

interface Organization {
  id: string;
  name: string;
}

interface TeamActivityPreferences extends Organization {
  share?: boolean;
}

interface Props {
  path: string;
  target: string;
  branch: string;
  targetConflict: boolean;
}

function monitoredBranches(branches: string[], patterns: string) {
  const include: RegExp[] = [];
  const exclude: RegExp[] = [];
  for (const entry of patterns.split("\n").map((line) => line.trim()).filter(Boolean)) {
    const negated = entry.startsWith("!");
    const pattern = negated ? entry.slice(1) : entry;
    if (!pattern) continue;
    const expression = pattern.split(/(\*\*\/|\*\*|\*)/).map((part) => {
      if (part === "**/") return "(?:.*/)?";
      if (part === "**") return ".*";
      if (part === "*") return "[^/]*";
      return part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    }).join("");
    (negated ? exclude : include).push(new RegExp(`^${expression}$`));
  }
  return branches.filter((branch) => (!include.length || include.some((pattern) => pattern.test(branch)))
    && !exclude.some((pattern) => pattern.test(branch)));
}

export function TeamConflictStatus({ path, target, branch, targetConflict }: Props) {
  const t = useT();
  const key = `conflict.team.${path}`;
  const cloudKey = `conflict.teamActivity.${path}`;
  const ignoredKey = `conflict.teamIgnoredBranches.${path}`;
  const ahead = useRepos((state) => state.status?.ahead ?? 0);
  const repoBusy = useRepos((state) => state.busy);
  const tip = useRepos((state) => state.graph[0]);
  const remotes = useRepos((state) => state.branchTree.remote);
  const showPreview = useRepos((state) => state.setRemoteMergePreview);
  const [team, setTeam] = useState<string>();
  const [draft, setDraft] = useState("");
  const [patterns, setPatterns] = useState("");
  const [draftPatterns, setDraftPatterns] = useState("");
  const [token, setToken] = useState("");
  const [organizations, setOrganizations] = useState<Organization[]>([]);
  const [organization, setOrganization] = useState("");
  const [automatic, setAutomatic] = useState<TeamActivityPreferences>();
  const [automaticLoaded, setAutomaticLoaded] = useState(false);
  const lastShared = useRef<{ organization: string; fingerprint: string }>();
  const pendingShare = useRef<Promise<void>>();
  const stoppingShare = useRef(false);
  const [sharingError, setSharingError] = useState("");
  const [cloudError, setCloudError] = useState("");
  const [memberDirectory, setMemberDirectory] = useState<{
    organization: string; names: Map<string, string>; emails: Set<string>;
  }>();
  const [ignoredBranches, setIgnoredBranches] = useState<string[]>();
  const [busy, setBusy] = useState(false);
  const [cloudResult, setCloudResult] = useState<{
    branch: string; target: string; organization: string; tip: typeof tip; remotes: typeof remotes;
    conflicts: CloudTeamConflict[];
  }>();
  const [activityNotice, setActivityNotice] = useState<{ organization: string; message: string }>();
  const [patchTarget, setPatchTarget] = useState<{ branch: string; target: string }>();
  const [copiedConflicts, setCopiedConflicts] = useState<CloudTeamConflict[]>();
  const [inviteDraft, setInviteDraft] = useState<{ organization: Organization; email: string }>();
  const [settingsError, setSettingsError] = useState("");
  const [result, setResult] = useState<{ target: string; branch: string; conflicts?: TeamMergeConflict[]; error?: string }>();

  useEffect(() => {
    let current = true;
    void getSetting(key).then((value) => {
      if (current) {
        const saved = value?.startsWith("{") ? JSON.parse(value) as { emails: string; branches: string }
          : { emails: value ?? "", branches: "" };
        setTeam(saved.emails);
        setDraft(saved.emails);
        setPatterns(saved.branches);
        setDraftPatterns(saved.branches);
      }
    }).catch((failure: unknown) => { if (current) setSettingsError(String(failure)); });
    return () => { current = false; };
  }, [key]);

  useEffect(() => {
    if (!team || targetConflict) return;
    let current = true;
    void previewTeamMergeConflicts(path, target, branch, team.split("\n"), monitoredBranches(remotes, patterns)).then(
      (conflicts) => { if (current) setResult({ target, branch, conflicts }); },
      (failure: unknown) => { if (current) setResult({ target, branch, error: String(failure) }); },
    );
    return () => { current = false; };
  }, [path, target, branch, team, tip, remotes, patterns, targetConflict]);

  useEffect(() => {
    let current = true;
    void getSetting(cloudKey).then((value) => {
      if (!current) return;
      const saved = value ? JSON.parse(value) as Partial<TeamActivityPreferences> | null : null;
      setAutomatic(saved?.id && saved.name ? { id: saved.id, name: saved.name, share: saved.share === true } : undefined);
    }).catch((failure: unknown) => {
      if (current) setSettingsError(String(failure));
    }).finally(() => {
      if (current) setAutomaticLoaded(true);
    });
    return () => { current = false; };
  }, [cloudKey]);

  useEffect(() => {
    let current = true;
    void getSetting(ignoredKey).then((value) => {
      if (!current) return;
      const saved: unknown = value ? JSON.parse(value) : [];
      if (!Array.isArray(saved) || !saved.every((item) => typeof item === "string")) {
        throw new Error("Saved ignored team branches are invalid.");
      }
      setIgnoredBranches(saved);
    }).catch((failure: unknown) => { if (current) setSettingsError(String(failure)); });
    return () => { current = false; };
  }, [ignoredKey]);

  const cloudWarningsIgnored = ignoredBranches?.includes(branch) ?? false;
  const automaticOrganization = automatic?.id;
  const shareAutomatically = automatic?.share === true;
  useEffect(() => {
    if (!automaticOrganization || targetConflict) return;
    let current = true;
    let timer: ReturnType<typeof setTimeout>;
    async function refresh(org: string) {
      try {
        if (shareAutomatically && !stoppingShare.current) {
          await pendingShare.current;
          if (!current || stoppingShare.current) return;
          const previous = lastShared.current?.organization === org ? lastShared.current.fingerprint : null;
          const sharing = syncTeamActivity(path, target, branch, org, previous).then((fingerprint) => {
            lastShared.current = { organization: org, fingerprint };
            if (current) setSharingError("");
          }, (failure: unknown) => {
            if (current) setSharingError(String(failure));
          });
          pendingShare.current = sharing;
          await sharing;
          if (!current) return;
        }
        const conflicts = await cloudTeamConflicts(path, target, branch, org, "");
        if (current) {
          setCloudError("");
          setCloudResult({ branch, target, organization: org, tip, remotes, conflicts });
        }
      } catch (failure) {
        if (current) {
          setCloudResult(undefined);
          setCloudError(String(failure));
        }
      } finally {
        if (current) timer = setTimeout(() => void refresh(org), TEAM_ACTIVITY_REFRESH_MS);
      }
    }
    void refresh(automaticOrganization);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [path, target, branch, automaticOrganization, shareAutomatically, targetConflict, tip, remotes]);

  async function stopSharing(preferences: TeamActivityPreferences, stopChecks: boolean) {
    const next = stopChecks ? undefined : { ...preferences, share: false };
    stoppingShare.current = true;
    try {
      await setSetting(cloudKey, next ? JSON.stringify(next) : "");
      setAutomatic(next);
      if (preferences.share) {
        await pendingShare.current;
        await withdrawTeamActivity(path, preferences.id, "");
        lastShared.current = undefined;
      }
      setSharingError("");
      setCloudError("");
      setCloudResult(undefined);
    } finally {
      stoppingShare.current = false;
    }
  }

  async function configure(action: () => Promise<void>) {
    setBusy(true);
    setSettingsError("");
    setActivityNotice(undefined);
    try {
      await action();
    } catch (failure) {
      setSettingsError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  const current = team && !targetConflict && result?.target === target && result.branch === branch ? result : undefined;
  const displayedOrganization = automaticOrganization ?? organization;
  const cloudConflicts = !cloudWarningsIgnored && !targetConflict && cloudResult?.target === target && cloudResult.branch === branch
    && cloudResult.organization === displayedOrganization && cloudResult.tip === tip && cloudResult.remotes === remotes
    ? cloudResult.conflicts : undefined;
  const needsMemberDirectory = !!(cloudConflicts?.length || current?.conflicts?.length);
  useEffect(() => {
    if (!needsMemberDirectory || !displayedOrganization || memberDirectory?.organization === displayedOrganization) return;
    let current = true;
    void gitKrakenOrganizationMembers(displayedOrganization, automaticOrganization ? "" : token).then((members) => {
      if (current) setMemberDirectory({
        organization: displayedOrganization,
        names: new Map(members.map(({ id, name }) => [id, name.trim()])),
        emails: new Set(members.map(({ email }) => email.toLowerCase())),
      });
    }).catch(() => {
      // Branch and path information remains available if membership cannot be read.
    });
    return () => { current = false; };
  }, [needsMemberDirectory, displayedOrganization, memberDirectory, automaticOrganization, token]);

  const inviteOrganization = automatic ?? organizations.find(({ id }) => id === organization);
  const knownEmails = memberDirectory?.organization === inviteOrganization?.id ? memberDirectory?.emails : undefined;
  const memberNames = memberDirectory?.organization === displayedOrganization ? memberDirectory.names : undefined;
  const conflictCount = (current?.conflicts?.length ?? 0) + (cloudConflicts?.length ?? 0);
  async function saveIgnoredBranches(branches: string[]) {
    await setSetting(ignoredKey, JSON.stringify(branches));
    setIgnoredBranches(branches);
  }

  function pushCurrentBranch() {
    const state = useRepos.getState();
    if (state.selected?.path === path && state.status?.branch === branch
      && state.status.ahead > 0 && !state.busy) void state.push();
  }

  return (
    <details>
      <summary>Team conflicts{conflictCount ? ` (${conflictCount})` : ""}</summary>
      {current?.error && <p role="alert">{current.error}</p>}
      {current?.conflicts?.map(({ remote, authors, files }) => (
        <div key={remote}>
          <button type="button" className="gbtn" onClick={() => showPreview({ path, remote, into: branch, teamTarget: target })}>{remote}</button>
          <span>{authors.join(", ")} · {files.join(", ")}</span>
          {inviteOrganization && knownEmails && authors.filter((email) => !knownEmails.has(email.toLowerCase())).map((email) => (
            <button type="button" className="gbtn" key={email} disabled={busy}
              onClick={() => setInviteDraft({ organization: inviteOrganization, email })}>Invite {email}</button>
          ))}
        </div>
      ))}
      {inviteDraft && inviteDraft.organization.id === inviteOrganization?.id && (
        <div>
          <p>Send an invitation to {inviteDraft.email} to join {inviteDraft.organization.name}?</p>
          <button type="button" className="gbtn" disabled={busy} onClick={() => void configure(async () => {
            await inviteConflictAuthor(inviteDraft.organization.id, inviteDraft.email, automaticOrganization ? "" : token);
            setInviteDraft(undefined);
            setActivityNotice({ organization: inviteDraft.organization.id, message: "Invitation requested." });
          })}>Send invitation</button>
          <button type="button" className="gbtn" disabled={busy}
            onClick={() => setInviteDraft(undefined)}>{t("common.cancel")}</button>
        </div>
      )}
      {activityNotice?.message === "Invitation requested." && activityNotice.organization === inviteOrganization?.id
        && <p role="status">{activityNotice.message}</p>}
      {cloudConflicts && (cloudConflicts.length === 0
        ? <p role="status">No conflicts found in GitKraken team activity.</p>
        : <>
          <ul>{cloudConflicts.map(({ userId, branch, files }, index) => (
            <li key={JSON.stringify([userId, branch, index])}>
              {memberNames?.get(userId) && <>{memberNames.get(userId)} · </>}
              <strong>{branch}</strong> · {files.join(", ")}
            </li>
          ))}</ul>
          <div className="bulk">
            <button type="button" className="gbtn" disabled={busy}
              onClick={() => void configure(async () => {
                await navigator.clipboard.writeText([
                  `${branch} → ${target}`,
                  ...cloudConflicts.map((conflict) => [
                    memberNames?.get(conflict.userId), `${conflict.branch}: ${conflict.files.join(", ")}`,
                  ].filter(Boolean).join(" · ")),
                ].join("\n"));
                setCopiedConflicts(cloudConflicts);
              })}>{t("merge.copySummary")}</button>
            <button type="button" className="gbtn" disabled={!!repoBusy}
              onClick={() => setPatchTarget({ branch, target })}>{t("merge.publishBranchPatch")}</button>
            {ahead > 0 && <button type="button" className="gbtn" disabled={!!repoBusy}
              onClick={pushCurrentBranch}>{t("merge.pushBranch")}</button>}
            <button type="button" className="gbtn" disabled={busy || !ignoredBranches}
              onClick={() => void configure(() => saveIgnoredBranches([...(ignoredBranches ?? []), branch]))}>
              Hide cloud warnings for this branch
            </button>
          </div>
          {copiedConflicts === cloudConflicts && <p role="status">{t("merge.summaryCopied")}</p>}
        </>)}
      {patchTarget?.branch === branch && patchTarget.target === target && (
        <PublishCloudPatchModal path={path} commit={null} mergeTarget={{ branch, remote: target }}
          onClose={() => setPatchTarget(undefined)} />
      )}
      {!!ignoredBranches?.length && (
        <ul aria-label="Branches with hidden cloud warnings">
          {ignoredBranches.map((ignoredBranch) => (
            <li key={ignoredBranch}>
              <span>{ignoredBranch}</span>{" "}
              <button type="button" className="gbtn" disabled={busy} onClick={() => void configure(() =>
                saveIgnoredBranches(ignoredBranches.filter((name) => name !== ignoredBranch)))}>
                Show cloud warnings for {ignoredBranch}
              </button>
            </li>
          ))}
        </ul>
      )}
      <label>Team commit emails
        <textarea value={draft} disabled={busy || team === undefined} onChange={(event) => setDraft(event.target.value)} />
      </label>
      <label>Monitored remote branches
        <textarea value={draftPatterns} placeholder={"team/origin/**\n!team/origin/archive/**"}
          disabled={busy || team === undefined} onChange={(event) => setDraftPatterns(event.target.value)} />
      </label>
      <button type="button" className="gbtn" disabled={busy || team === undefined || (draft === team && draftPatterns === patterns)}
        onClick={() => void configure(async () => {
          const emails = [...new Set(draft.split(/[\s,]+/).filter(Boolean).map((email) => email.toLowerCase()))].join("\n");
          await setSetting(key, JSON.stringify({ emails, branches: draftPatterns }));
          setTeam(emails);
          setDraft(emails);
          setPatterns(draftPatterns);
          setResult(undefined);
        })}>Save team settings</button>
      <label>GitKraken credential
        <input type="password" autoComplete="off" placeholder="Use saved credential if empty" disabled={busy} value={token} onChange={(event) => {
          setToken(event.target.value);
          setOrganizations([]);
          setOrganization("");
          setMemberDirectory(undefined);
        }} />
      </label>
      <button type="button" className="gbtn" disabled={busy}
        onClick={() => void configure(async () => setOrganizations(await gitKrakenOrganizations(token)))}>
        Load organizations
      </button>
      {organizations.length > 0 && <>
        <label>Organization<select disabled={busy} value={organization} onChange={(event) => setOrganization(event.target.value)}>
          <option value="">Select an organization</option>
          {organizations.map(({ id, name }) => <option key={id} value={id}>{name}</option>)}
        </select></label>
        <button type="button" className="gbtn" disabled={busy || !organization || team === undefined}
          onClick={() => void configure(async () => {
            const members = await gitKrakenOrganizationMembers(organization, token);
            setMemberDirectory({
              organization,
              names: new Map(members.map(({ id, name }) => [id, name.trim()])),
              emails: new Set(members.map(({ email }) => email.toLowerCase())),
            });
            setDraft(members.map(({ email }) => email).filter(Boolean).join("\n"));
            setToken("");
            setOrganizations([]);
            setOrganization("");
          })}>Load team emails</button>
      </>}
      {automatic ? (
        <div>
          <span>Automatically checking activity in {automatic.name}.</span>
          <button type="button" className="gbtn" disabled={busy}
            onClick={() => void configure(() => stopSharing(automatic, true))}>Stop automatic checks</button>
          <p>Automatic sharing sends branch names, commit IDs, changed file paths, and line ranges to {automatic.name}.</p>
          {shareAutomatically ? (
            <button type="button" className="gbtn" disabled={busy}
              onClick={() => void configure(() => stopSharing(automatic, false))}>Stop sharing and withdraw activity</button>
          ) : (
            <button type="button" className="gbtn" disabled={busy}
              onClick={() => void configure(async () => {
                const next = { ...automatic, share: true };
                await setSetting(cloudKey, JSON.stringify(next));
                setAutomatic(next);
              })}>Automatically share committed activity</button>
          )}
        </div>
      ) : organization && <button type="button" className="gbtn" disabled={busy || !automaticLoaded}
        onClick={() => void configure(async () => {
          const selected = organizations.find(({ id }) => id === organization);
          if (!selected) return;
          if (!await gitKrakenHasCredential()) {
            throw new Error("Save a GitKraken credential in account settings to enable automatic checks.");
          }
          await setSetting(cloudKey, JSON.stringify(selected));
          setAutomatic(selected);
        })}>Automatically check this organization</button>}
      {organization && !automatic && <button type="button" className="gbtn" disabled={busy || targetConflict}
        onClick={() => void configure(async () => {
          setCloudResult(undefined);
          const conflicts = await cloudTeamConflicts(path, target, branch, organization, token);
          setCloudResult({ branch, target, organization, tip, remotes, conflicts });
        })}>Check GitKraken team activity</button>}
      {organization && !(shareAutomatically && organization === automaticOrganization) && <>
        <p>Share branch names, commit IDs, changed file paths, and line ranges with this GitKraken organization.</p>
        <button type="button" className="gbtn" disabled={busy || targetConflict}
          onClick={() => void configure(async () => {
            await publishTeamActivity(path, target, branch, organization, token);
            setActivityNotice({ organization, message: "Committed activity shared." });
          })}>Share committed activity</button>
        <button type="button" className="gbtn" disabled={busy}
          onClick={() => void configure(async () => {
            await withdrawTeamActivity(path, organization, token);
            setCloudResult(undefined);
            setActivityNotice({ organization, message: "Shared activity withdrawn." });
          })}>Withdraw shared activity</button>
        {activityNotice?.organization === organization && activityNotice.message !== "Invitation requested."
          && <p role="status">{activityNotice.message}</p>}
      </>}
      {shareAutomatically && !targetConflict && sharingError && <p role="alert">{sharingError}</p>}
      {automatic && !targetConflict && cloudError && <p role="alert">{cloudError}</p>}
      {settingsError && <p role="alert">{settingsError}</p>}
    </details>
  );
}
