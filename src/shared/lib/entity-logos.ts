import alibaba from "@thesvg/static/svg/alibaba-cloud/default.svg";
import anthropic from "@thesvg/static/svg/anthropic/light.svg";
import anthropicDark from "@thesvg/static/svg/anthropic/dark.svg";
import aws from "@thesvg/static/svg/amazon-web-services/light.svg";
import awsDark from "@thesvg/static/svg/amazon-web-services/dark.svg";
import azure from "@thesvg/static/svg/azure/default.svg";
import bedrock from "@thesvg/static/svg/aws-amazon-bedrock/default.svg";
import claude from "@thesvg/static/svg/claude/default.svg";
import claudeCode from "@thesvg/static/svg/claude-code/color.svg";
import codex from "@thesvg/static/svg/codex/light.svg";
import codexDark from "@thesvg/static/svg/codex/dark.svg";
import copilot from "@thesvg/static/svg/github-copilot/light.svg";
import copilotDark from "@thesvg/static/svg/github-copilot/dark.svg";
import cursor from "@thesvg/static/svg/cursor/light.svg";
import cursorDark from "@thesvg/static/svg/cursor/dark.svg";
import deepseek from "@thesvg/static/svg/deepseek/default.svg";
import doubao from "@thesvg/static/svg/doubao/color.svg";
import gemini from "@thesvg/static/svg/gemini/default.svg";
import google from "@thesvg/static/svg/google/default.svg";
import grok from "@thesvg/static/svg/grok/light.svg";
import grokDark from "@thesvg/static/svg/grok/dark.svg";
import hunyuan from "@thesvg/static/svg/hunyuan/color.svg";
import kimi from "@thesvg/static/svg/kimi/default.svg";
import meta from "@thesvg/static/svg/meta/default.svg";
import minimax from "@thesvg/static/svg/minimax/default.svg";
import mistral from "@thesvg/static/svg/mistral/color.svg";
import moonshot from "@thesvg/static/svg/moonshot/mono.svg";
import ollama from "@thesvg/static/svg/ollama/light.svg";
import ollamaDark from "@thesvg/static/svg/ollama/dark.svg";
import openai from "@thesvg/static/svg/openai/light.svg";
import openaiDark from "@thesvg/static/svg/openai/dark.svg";
import opencode from "@thesvg/static/svg/opencode/mono.svg";
import openrouter from "@thesvg/static/svg/openrouter/light.svg";
import openrouterDark from "@thesvg/static/svg/openrouter/dark.svg";
import perplexity from "@thesvg/static/svg/perplexity/default.svg";
import qwen from "@thesvg/static/svg/qwen/light.svg";
import qwenDark from "@thesvg/static/svg/qwen/dark.svg";
import vllm from "@thesvg/static/svg/vllm/color.svg";
import volcengine from "@thesvg/static/svg/volcengine/color.svg";
import windsurf from "@thesvg/static/svg/windsurf/light.svg";
import windsurfDark from "@thesvg/static/svg/windsurf/dark.svg";
import xai from "@thesvg/static/svg/xai/mono.svg";
import zai from "@thesvg/static/svg/zdotai/mono.svg";
import zhipu from "@thesvg/static/svg/zhipu/color.svg";

type Logo = { src: string; darkSrc?: string; monochrome?: true };

const logos = {
  alibaba: { src: alibaba },
  anthropic: { src: anthropic, darkSrc: anthropicDark },
  aws: { src: aws, darkSrc: awsDark },
  azure: { src: azure },
  bedrock: { src: bedrock },
  claude: { src: claude },
  claudeCode: { src: claudeCode },
  codex: { src: codex, darkSrc: codexDark },
  copilot: { src: copilot, darkSrc: copilotDark },
  cursor: { src: cursor, darkSrc: cursorDark },
  deepseek: { src: deepseek },
  doubao: { src: doubao },
  gemini: { src: gemini },
  google: { src: google },
  grok: { src: grok, darkSrc: grokDark },
  hunyuan: { src: hunyuan },
  kimi: { src: kimi },
  meta: { src: meta },
  minimax: { src: minimax },
  mistral: { src: mistral },
  moonshot: { src: moonshot, monochrome: true },
  ollama: { src: ollama, darkSrc: ollamaDark },
  openai: { src: openai, darkSrc: openaiDark },
  opencode: { src: opencode, monochrome: true },
  openrouter: { src: openrouter, darkSrc: openrouterDark },
  perplexity: { src: perplexity },
  qwen: { src: qwen, darkSrc: qwenDark },
  vllm: { src: vllm },
  volcengine: { src: volcengine },
  windsurf: { src: windsurf, darkSrc: windsurfDark },
  xai: { src: xai, monochrome: true },
  zai: { src: zai, monochrome: true },
  zhipu: { src: zhipu },
} satisfies Record<string, Logo>;

export type EntityBrandKey =
  keyof typeof logos | "iam" | "mcp" | "skill" | "tool" | "local";

type Brands = readonly (readonly [RegExp, EntityBrandKey])[];

const modelBrands: Brands = [
  [/^(?:claude|opus|sonnet|haiku)(?:[-_\s.]|$)/, "claude"],
  [/^(?:gpt|chatgpt|codex|o[134])(?:[-_\s.]|\d|$)/, "openai"],
  [/^deepseek(?:[-_\s.]|$)/, "deepseek"],
  [/^(?:minimax|abab)(?:[-_\s.]|\d|$)/, "minimax"],
  [/^(?:gemini|gemma)(?:[-_\s.]|\d|$)/, "gemini"],
  [/^(?:qwen|qwq|qvq)(?:[-_\s.]|\d|$)/, "qwen"],
  [/^llama(?:[-_\s.]|\d|$)/, "meta"],
  [
    /^(?:mistral|mixtral|codestral|magistral|devstral)(?:[-_\s.]|\d|$)/,
    "mistral",
  ],
  [/^grok(?:[-_\s.]|\d|$)/, "grok"],
  [/^(?:kimi|moonshot)(?:[-_\s.]|\d|$)/, "kimi"],
  [/^(?:glm|chatglm)(?:[-_\s.]|\d|$)/, "zhipu"],
  [/^doubao(?:[-_\s.]|\d|$)/, "doubao"],
  [/^hunyuan(?:[-_\s.]|\d|$)/, "hunyuan"],
  [/^sonar(?:[-_\s.]|$)/, "perplexity"],
];

const vendorBrands: Brands = [
  [/openrouter/, "openrouter"],
  [/azure/, "azure"],
  [/bedrock/, "bedrock"],
  [/(?:\baws\b|amazon web services)/, "aws"],
  [/anthropic/, "anthropic"],
  [/claude/, "claude"],
  [/openai|chatgpt/, "openai"],
  [/deepseek/, "deepseek"],
  [/minimax/, "minimax"],
  [/kimi/, "kimi"],
  [/moonshot|月之暗面/, "moonshot"],
  [/ollama/, "ollama"],
  [/vllm/, "vllm"],
  [/google|vertex/, "google"],
  [/gemini/, "gemini"],
  [/alibaba|aliyun|dashscope|阿里云/, "alibaba"],
  [/qwen|通义/, "qwen"],
  [/mistral/, "mistral"],
  [/(?:\bx[ .-]?ai\b|grok)/, "xai"],
  [/zhipu|智谱/, "zhipu"],
  [/\bz[ .-]?ai\b/, "zai"],
  [/volcengine|火山引擎/, "volcengine"],
  [/doubao|豆包/, "doubao"],
  [/hunyuan|腾讯混元/, "hunyuan"],
  [/\bmeta\b/, "meta"],
  [/perplexity/, "perplexity"],
  [/\biam\b|网关|团队/, "iam"],
];

const agentBrands: Brands = [
  [/claude[ -]+code/, "claudeCode"],
  [/claude/, "claude"],
  [/open[ -]?code/, "opencode"],
  [/codex/, "codex"],
  [/github[ -]?copilot/, "copilot"],
  [/windsurf/, "windsurf"],
  [/\bcursor\b/, "cursor"],
  [/gemini/, "gemini"],
  [/qwen/, "qwen"],
  [/openai|chatgpt/, "openai"],
];

function matchBrand(name: string, brands: Brands): EntityBrandKey {
  return brands.find(([pattern]) => pattern.test(name))?.[1] ?? "local";
}

export function modelBrandKey(name?: string | null): EntityBrandKey {
  const model = name?.trim().toLowerCase().split("/").at(-1) ?? "";
  return matchBrand(model, modelBrands);
}

export function vendorBrandKey(name?: string | null): EntityBrandKey {
  return matchBrand(name?.toLowerCase() ?? "", vendorBrands);
}

export function agentBrandKey(name?: string | null): EntityBrandKey {
  return matchBrand(name?.toLowerCase() ?? "", agentBrands);
}

export function entityLogo(key: EntityBrandKey): Logo | undefined {
  return Object.hasOwn(logos, key)
    ? logos[key as keyof typeof logos]
    : undefined;
}
