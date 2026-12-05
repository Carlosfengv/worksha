import { expect, type Page } from "@playwright/test";

export async function openDirectoryModel(page: Page, id: string) {
  const detail = page.getByRole("region", { name: "模型详情", exact: true });
  if (page.url().includes("/_model%3A")) await page.goBack();
  const table = page.getByRole("region", { name: "模型目录", exact: true });
  await table
    .getByRole("link", { name: `查看 ${id} 详情`, exact: true })
    .click();
  await expect(
    detail.getByRole("heading", { name: id, exact: true }),
  ).toBeVisible();
  return detail;
}

export async function openEvidenceModel(page: Page, id: string) {
  const detail = await openDirectoryModel(page, id);
  const read = detail.getByRole("button", { name: "读取来源目录" });
  if (
    !new URLSearchParams(new URL(page.url()).hash.split("?")[1]).has(
      "directory",
    )
  )
    await read.click();
  await expect(read).toBeEnabled();
  return (provider: string) =>
    detail.getByRole("region", { name: provider, exact: true });
}
