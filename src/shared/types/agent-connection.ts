import profiles from "../../../resources/agent-connection-profiles.json" with { type: "json" };

// Compiled descriptions only. Installed versions and grants come from the host.
export function connectionProfile(configId: string | undefined) {
  return profiles.find((profile) => profile.id === configId);
}
