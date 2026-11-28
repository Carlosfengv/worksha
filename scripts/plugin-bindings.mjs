// Generate TypeScript from the same schemars output used by the Rust contract test.
import fs from "node:fs";
import assert from "node:assert/strict";

const TARGETS = [
  {
    flag: "--platform",
    group: "plugins",
    root: "contracts/plugins/platform",
    minSchemas: 7,
    allowTrueAdditionalProperties: true,
    label: "contribution",
  },
  {
    flag: "--builtin",
    group: "plugins",
    root: "contracts/plugins/builtin",
    minSchemas: 6,
    label: "builtin host",
  },
  {
    flag: "--policy-recovery",
    group: "domain",
    root: "contracts/domain/routing-policy-recovery",
    minSchemas: 4,
    label: "domain",
  },
  {
    flag: "--request-export",
    group: "domain",
    root: "contracts/domain/request-export",
    minSchemas: 6,
    label: "domain",
  },
  {
    flag: "--object-summary",
    group: "domain",
    root: "contracts/domain/object-summary",
    minSchemas: 2,
    label: "domain",
  },
  {
    flag: "--object-contributions",
    group: "plugins",
    root: "contracts/plugins/objects",
    minSchemas: 4,
    label: "contribution",
  },
  {
    flag: "--policy",
    group: "plugins",
    root: "contracts/plugins/routing",
    minSchemas: 9,
    label: "pure policy",
  },
  {
    flag: "--routing-policy",
    group: "domain",
    root: "contracts/domain/routing-policy",
    minSchemas: 4,
    label: "domain",
  },
  {
    flag: "--provider-presets",
    group: "domain",
    root: "contracts/domain/provider-presets",
    minSchemas: 4,
    label: "domain",
  },
  {
    flag: "--provider-draft-recovery",
    group: "domain",
    root: "contracts/domain/provider-draft-recovery",
    minSchemas: 4,
    label: "domain",
  },
  {
    flag: "--provider-draft-grant",
    group: "domain",
    root: "contracts/domain/provider-draft-grant",
    minSchemas: 4,
    label: "domain",
  },
  {
    flag: "--provider-draft-catalog",
    group: "domain",
    root: "contracts/domain/provider-draft-catalog",
    minSchemas: 4,
    label: "domain",
  },
  {
    flag: "--provider-source-operation",
    group: "domain",
    root: "contracts/domain/provider-source-operation",
    minSchemas: 3,
    label: "domain",
  },
  {
    flag: "--provider-source",
    group: "domain",
    root: "contracts/domain/provider-source",
    minSchemas: 4,
    label: "domain",
  },
  {
    flag: "--provider-connection",
    group: "domain",
    root: "contracts/domain/provider-connection",
    minSchemas: 3,
    label: "domain",
  },
  {
    flag: "--provider-access",
    group: "domain",
    root: "contracts/domain/provider-access",
    minSchemas: 8,
    label: "domain",
  },
  {
    flag: "--protocol",
    group: "domain",
    root: "contracts/domain/protocol",
    minSchemas: 4,
    label: "domain",
  },
  {
    flag: "--config",
    group: "domain",
    root: "contracts/domain/config",
    minSchemas: 5,
    label: "domain",
  },
  {
    flag: "--provider",
    group: "domain",
    root: "contracts/domain/provider",
    minSchemas: 5,
    label: "domain",
  },
  {
    flag: "--sources",
    group: "plugins",
    root: "contracts/plugins/sources",
    minSchemas: 8,
    checkWit: true,
    label: "plugin",
  },
  {
    flag: "--facts",
    group: "domain",
    root: "contracts/domain/facts",
    minSchemas: 3,
    label: "domain",
  },
  {
    flag: "--domain",
    group: "domain",
    root: "contracts/domain",
    minSchemas: 8,
    label: "domain",
  },
  {
    flag: "--contributions",
    group: "plugins",
    root: "contracts/plugins/contributions",
    minSchemas: 2,
    label: "contribution",
  },
  {
    flag: "--extensions",
    group: "plugins",
    root: "contracts/plugins/extensions",
    minSchemas: 8,
    checkWit: true,
    label: "plugin",
  },
  {
    flag: null,
    group: "plugins",
    root: "contracts/plugins",
    minSchemas: 19,
    checkWit: true,
    label: "plugin",
  },
];

function runTarget(target, write) {
  const { root, minSchemas, allowTrueAdditionalProperties, checkWit, label } =
    target;
  const schemas = fs
    .readdirSync(root)
    .filter((n) => n.endsWith(".schema.json"))
    .sort()
    .map((n) => JSON.parse(fs.readFileSync(`${root}/${n}`, "utf8")));
  assert(
    schemas.length >= minSchemas,
    "Generate schemas with the SDK tool first",
  );
  const declarations = new Map();
  for (const schema of schemas) {
    for (const [name, definition] of Object.entries(schema.$defs ?? {})) {
      const previous = declarations.get(name);
      assert(
        !previous || JSON.stringify(previous) === JSON.stringify(definition),
        `Conflicting definition ${name}`,
      );
      declarations.set(name, definition);
    }
  }
  for (const schema of schemas) {
    const { $schema, title, $defs, ...definition } = schema;
    void $schema;
    void $defs;
    if (!declarations.has(title)) declarations.set(title, definition);
  }
  function type(s) {
    if (s === true) return "unknown";
    if (s === false) return "never";
    if (s.$ref) {
      assert(s.$ref.startsWith("#/$defs/"));
      return s.$ref.slice(8);
    }
    if (s.const !== undefined) return JSON.stringify(s.const);
    if (s.enum) return s.enum.map((v) => JSON.stringify(v)).join(" | ");
    if (s.oneOf || s.anyOf)
      return `(${(s.oneOf ?? s.anyOf).map(type).join(" | ")})`;
    if (s.allOf) return `(${s.allOf.map(type).join(" & ")})`;
    if (Array.isArray(s.type))
      return `(${s.type.map((t) => type({ ...s, type: t })).join(" | ")})`;
    if (s.type === "null") return "null";
    if (s.type === "string") return "string";
    if (s.type === "boolean") return "boolean";
    if (s.type === "integer" || s.type === "number") return "number";
    if (s.type === "array") return `Array<${type(s.items ?? true)}>`;
    if (s.type === "object" || s.properties) {
      const fields = Object.entries(s.properties ?? {}).map(
        ([key, value]) =>
          `${JSON.stringify(key)}${s.required?.includes(key) ? "" : "?"}: ${type(value)};`,
      );
      if (
        (allowTrueAdditionalProperties && s.additionalProperties === true) ||
        (s.additionalProperties && typeof s.additionalProperties === "object")
      )
        fields.push(`[key: string]: ${type(s.additionalProperties)};`);
      return `{ ${fields.join(" ")} }`;
    }
    throw new Error(`Unsupported schema: ${JSON.stringify(s)}`);
  }
  const text = `// Generated from ${root}/*.schema.json. Do not edit.\n${[
    ...declarations,
  ]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([name, schema]) => `export type ${name} = ${type(schema)};`)
    .join("\n")}\n`;
  const output = `${root}/types.ts`;
  if (write) fs.writeFileSync(output, text);
  else
    assert.equal(fs.readFileSync(output, "utf8"), text, "Plugin bindings drift");
  if (checkWit)
    assert.equal(
      fs.readFileSync(`${root}/plugin.wit`, "utf8"),
      fs.readFileSync("sdk/plugins/wit/plugin.wit", "utf8"),
      "SDK WIT drift",
    );
  console.log(
    checkWit
      ? `${schemas.length} plugin schemas, TypeScript bindings and SDK WIT agree`
      : `${schemas.length} ${label} schemas and TypeScript bindings agree`,
  );
}

const args = process.argv.slice(2);
const write = args.includes("--write");
const allDomain = args.includes("--all-domain");
const allPlugins = args.includes("--all-plugins");

if (allDomain || allPlugins) {
  const selected = TARGETS.filter(
    (target) =>
      (allDomain && target.group === "domain") ||
      (allPlugins && target.group === "plugins"),
  );
  for (const target of selected) runTarget(target, write);
} else {
  const matched =
    TARGETS.find((target) => target.flag && args.includes(target.flag)) ??
    TARGETS.find((target) => target.flag === null);
  runTarget(matched, write);
}
