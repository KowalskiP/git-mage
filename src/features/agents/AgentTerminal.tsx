import { TermView } from "../terminal/TermView";

export function AgentTerminal({ sessionId, visible }: { sessionId: string; visible: boolean }) {
  return <TermView sessionId={sessionId} visible={visible} focusRequest={0} agent />;
}
