import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";
import { openActivityTopology } from "./overview-helpers";

test("model names show the matching bundled family mark on the left and preserve unknown aliases", async ({
  page,
}) => {
  await page.goto("/tests/frontend/provider-model-inventory.html?mode=logos");
  await page.getByRole("tab", { name: "模型目录", exact: true }).click();
  await page
    .getByRole("button", { name: "读取全部模型目录", exact: true })
    .click();
  const table = page.getByRole("region", {
    name: "模型目录",
    exact: true,
  });
  const names = [
    ["deepseek-v4-pro[1M]", "deepseek/default"],
    ["anthropic/claude-sonnet-4", "claude/default"],
    ["openai/gpt-4.1", "openai/light"],
    ["google/gemini-2.5-pro", "gemini/default"],
    ["qwen/qwen3-32b", "qwen/light"],
    ["mistral/mistral-large", "mistral/color"],
    ["xai/grok-4", "grok/light"],
    ["meta-llama/llama-4", "meta/default"],
  ];
  for (const [id, brand] of names) {
    const cell = table
      .getByRole("cell")
      .filter({ has: page.getByText(id, { exact: true }) })
      .first();
    const mark = cell.locator('span[style*="mask"]:visible, img:visible');
    await expect(mark).toBeVisible();
    const expectedSvg = readFileSync(
      `node_modules/@thesvg/static/dist/svg/${brand}.svg`,
      "utf8",
    );
    const result = await mark.evaluate(async (element, expectedSvg) => {
      const style = getComputedStyle(element);
      const mask = style.maskImage || style.webkitMaskImage;
      const asset =
        (element as HTMLImageElement).currentSrc ||
        mask.match(/^url\("(.*)"\)$/s)![1];
      const response = await fetch(asset);
      const parser = new DOMParser();
      const actual = parser.parseFromString(
        await response.text(),
        "image/svg+xml",
      );
      const expected = parser.parseFromString(expectedSvg, "image/svg+xml");
      const paths = (doc: Document) =>
        [...doc.querySelectorAll("path")].map((path) => path.getAttribute("d"));
      const image = new Image();
      image.src = asset;
      await image.decode();
      const bounds = element.getBoundingClientRect();
      const label = element.closest("td")!.querySelector(".wrap-anywhere")!;
      const labelBounds = label.getBoundingClientRect();
      return {
        assetMatches:
          response.ok &&
          actual.documentElement.getAttribute("viewBox") ===
            expected.documentElement.getAttribute("viewBox") &&
          JSON.stringify(paths(actual)) === JSON.stringify(paths(expected)),
        assetLoaded: image.naturalWidth > 0,
        width: bounds.width,
        height: bounds.height,
        expectedHeight:
          element instanceof HTMLImageElement
            ? (bounds.width * image.naturalHeight) / image.naturalWidth
            : bounds.width,
        onLeft: bounds.right <= labelBounds.left,
        singleLine:
          labelBounds.height <=
          parseFloat(getComputedStyle(label).lineHeight) + 1,
      };
    }, expectedSvg);
    expect(result.assetMatches).toBe(true);
    expect(result.assetLoaded).toBe(true);
    expect(result.width).toBeGreaterThanOrEqual(19);
    expect(result.width).toBeLessThanOrEqual(21);
    expect(Math.abs(result.height - result.expectedHeight)).toBeLessThan(0.75);
    expect(result.onLeft).toBe(true);
    expect(result.singleLine).toBe(true);
  }
  const unknown = table
    .getByRole("cell")
    .filter({ has: page.getByText("unknown/model-v1", { exact: true }) })
    .first();
  await expect(unknown.locator('span[style*="mask"], img')).toHaveCount(0);
  await expect(unknown.locator('span[aria-hidden="true"] svg')).toBeVisible();
  await page.setViewportSize({ width: 720, height: 800 });
  await page.evaluate(() => document.documentElement.classList.add("dark"));
  await expect(
    table.locator('span[style*="mask"]:visible, img:visible').first(),
  ).toBeVisible();
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
});

test("topology uses independent theSVG marks for the client and the upstream vendor", async ({
  page,
}) => {
  await page.goto("/tests/frontend/tables.html?mode=activity#/overview");
  await openActivityTopology(page);
  const topology = page.getByRole("region", { name: "实时分发拓扑" });
  const client = topology.getByRole("button", { name: /Claude Code CLI/ });
  const vendor = topology.getByRole("link", { name: /MyDeepSeek/ }).last();
  for (const [scope, slug] of [
    [client, "claude-code/color"],
    [vendor, "deepseek/default"],
  ] as const) {
    const logo = scope.locator("img");
    await expect(logo).toBeVisible();
    const svg = readFileSync(
      `node_modules/@thesvg/static/dist/svg/${slug}.svg`,
      "utf8",
    );
    const matches = await logo.evaluate(
      async (image: HTMLImageElement, svg) => {
        await image.decode();
        const source = new URL(image.currentSrc);
        const parser = new DOMParser();
        const geometry = (xml: string) => {
          const doc = parser.parseFromString(xml, "image/svg+xml");
          return JSON.stringify([
            doc.documentElement.getAttribute("viewBox"),
            ...[...doc.querySelectorAll("path")].map((path) =>
              path.getAttribute("d"),
            ),
          ]);
        };
        return (
          (source.origin === location.origin || source.protocol === "data:") &&
          geometry(await (await fetch(source)).text()) === geometry(svg)
        );
      },
      svg,
    );
    expect(matches).toBe(true);
  }
});
