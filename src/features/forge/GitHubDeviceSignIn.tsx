import { forgeGitHubDeviceBegin, forgeGitHubDeviceCancel, forgeGitHubDevicePoll } from "../../ipc/commands";
import { useRepos } from "../../store/repos";
import { DeviceSignIn } from "./DeviceSignIn";

export function GitHubDeviceSignIn({ path, disabled, onConnected }: {
  path: string;
  disabled: boolean;
  onConnected: () => void;
}) {
  return (
    <DeviceSignIn provider="GitHub" clientLabel="GitHub App client ID"
      hint="Enable Device Flow in your GitHub App settings."
      verificationUrl="https://github.com/login/device" disabled={disabled}
      beginDevice={(clientId) => forgeGitHubDeviceBegin(path, clientId)}
      pollDevice={forgeGitHubDevicePoll} cancelDevice={forgeGitHubDeviceCancel}
      onConnected={async () => {
        const state = useRepos.getState();
        if (state.selected?.path !== path) return;
        onConnected();
        await state.loadForge();
        if (useRepos.getState().selected?.path === path) {
          await Promise.all([state.loadPulls(), state.loadIssues()]);
        }
      }} />
  );
}
