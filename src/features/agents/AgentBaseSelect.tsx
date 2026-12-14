import { useT } from "../../i18n/useT";
import { useRepos } from "../../store/repos";

export function AgentBaseSelect({ value, onChange, disabled, label }: {
  value: string;
  onChange: (ref: string) => void;
  disabled: boolean;
  label?: string;
}) {
  const t = useT();
  const branches = useRepos((state) => state.branchTree);
  const tags = useRepos((state) => state.tags);

  return (
    <select className="rebase-action" aria-label={label ?? t("agents.base")} disabled={disabled}
      value={value} title={value.replace(/^refs\/(heads|remotes|tags)\//, "")}
      onChange={(event) => onChange(event.target.value)}>
      <option value="HEAD">HEAD</option>
      {branches.local.map(({ name }) => <option key={name} value={`refs/heads/${name}`}>{name}</option>)}
      {branches.remote.map((name) => <option key={name} value={`refs/remotes/${name}`}>{name}</option>)}
      {tags.map((tag) => <option key={tag} value={`refs/tags/${tag}`}>{tag}</option>)}
    </select>
  );
}
