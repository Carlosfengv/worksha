import type {
  CallQuery,
  Conversation,
  NativeCall,
  NativePage,
  NativeSession,
  NativeTelemetrySample,
  SessionProjectPage,
  SessionProjectQuery,
  SessionQuery,
} from "@/features/sessions/types";
import { command } from "@/shared/lib/desktop-command";
import { invalidateCapabilityAccess } from "@/shared/lib/capability-access";
export const sessionsApi = {
  nativeTelemetry(sessionId: string) {
    return command<{
      enabled: boolean;
      samples: NativeTelemetrySample[];
      live?: boolean;
    }>("query_native_telemetry", { sessionId });
  },
  sessions(query: SessionQuery): Promise<NativePage<NativeSession>> {
    return command("query_sessions", { query });
  },
  projects(query: SessionProjectQuery): Promise<SessionProjectPage> {
    return command("query_session_projects", { query });
  },
  calls(query: CallQuery): Promise<NativePage<NativeCall>> {
    return command("query_calls", { query });
  },
  conversation(
    sessionId: string,
    cursor?: string,
    anchor?: string,
  ): Promise<Conversation> {
    return command("get_conversation", {
      sessionId,
      cursor: cursor ?? null,
      anchor: anchor ?? null,
    });
  },
  async setSessionSource(agentId: string, enabled: boolean): Promise<void> {
    invalidateCapabilityAccess();
    try {
      return await command("set_session_source", { agentId, enabled });
    } finally {
      invalidateCapabilityAccess();
    }
  },
  refreshSessions(): Promise<void> {
    return command("refresh_sessions");
  },
};
