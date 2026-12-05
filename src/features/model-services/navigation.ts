import {
  providerModelSearch,
  type ProviderModelSelection,
} from "@/features/providers/navigation";

const servicesPath = "/model-services";

export function modelServiceHref(id: string) {
  return `#${servicesPath}/${encodeURIComponent(id)}`;
}

export function modelServiceDraftHref(selection: ProviderModelSelection) {
  return `${modelServiceHref(`draft-${crypto.randomUUID()}`)}?${providerModelSearch(selection)}`;
}

export function providerSetupHref(id?: string) {
  const returnTo = id ? modelServiceHref(id).slice(1) : servicesPath;
  return `#/providers/_new?${new URLSearchParams({ returnTo })}`;
}

export function modelServiceSetupReturn(search: string) {
  const path = new URLSearchParams(search).get("returnTo");
  if (path === servicesPath) return path;
  return path &&
    /^\/model-services\/(?:draft-)?[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(
      path,
    )
    ? path
    : null;
}

export function resumeModelServiceSetup(path: string) {
  return path === servicesPath
    ? modelServiceHref(`draft-${crypto.randomUUID()}`)
    : path;
}
