import { entityLogo, modelBrandKey } from "./entity-logos";

/** Model marks are resolved independently of the client app or upstream provider. */
export function modelLogo(name: string): string | undefined {
  return entityLogo(modelBrandKey(name))?.src;
}
