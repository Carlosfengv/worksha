// Pure-JS regex engine is used by shiki.ts; avoid bundling the 456 KB Oniguruma WASM binary.
export default async function noopOnigWasm() {
  return {};
}
