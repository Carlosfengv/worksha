import { useIcon } from "@/lib/icon-context";
import { cn } from "@/lib/utils";
import {
  agentBrandKey,
  entityLogo,
  modelBrandKey,
  vendorBrandKey,
  type EntityBrandKey,
} from "@/shared/lib/entity-logos";

const fallbackIcons = {
  iam: "shield",
  mcp: "square-library",
  skill: "rocket",
  tool: "settings",
  local: "monitor",
} as const;

export function EntityMark({
  kind,
  name,
  brand,
  size = 15,
  framed = false,
  className,
}: {
  kind?: "model" | "vendor" | "agent" | "mcp" | "skill" | "tool";
  name?: string | null;
  brand?: EntityBrandKey;
  size?: number;
  framed?: boolean;
  className?: string;
}) {
  const resolved =
    brand ??
    (kind === "agent"
      ? agentBrandKey(name)
      : kind === "vendor"
        ? vendorBrandKey(name)
        : kind === "mcp" || kind === "skill" || kind === "tool"
          ? kind
          : modelBrandKey(name));
  const logo = entityLogo(resolved);
  const Fallback = useIcon(
    resolved in fallbackIcons
      ? fallbackIcons[resolved as keyof typeof fallbackIcons]
      : "monitor",
  );
  const imgClass = "shrink-0 object-contain";
  return (
    <span
      aria-hidden="true"
      className={cn(
        "inline-flex shrink-0 items-center justify-center",
        framed &&
          "rounded-md border border-border bg-surface-raised p-1 shadow-xs",
        className,
      )}
    >
      {logo?.monochrome ? (
        <span
          className="bg-current text-fg-default"
          style={{
            width: size,
            height: size,
            mask: `url("${logo.src}") center / contain no-repeat`,
            WebkitMask: `url("${logo.src}") center / contain no-repeat`,
          }}
        />
      ) : logo ? (
        <>
          <img
            src={logo.src}
            width={size}
            height={size}
            alt=""
            draggable={false}
            className={cn(imgClass, logo.darkSrc && "dark:hidden")}
          />
          {logo.darkSrc && (
            <img
              src={logo.darkSrc}
              width={size}
              height={size}
              alt=""
              draggable={false}
              className={cn(imgClass, "hidden dark:block")}
            />
          )}
        </>
      ) : (
        <Fallback size={size} className="text-fg-muted" />
      )}
    </span>
  );
}
