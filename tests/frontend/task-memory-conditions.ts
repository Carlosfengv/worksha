export function sidebarFacts() {
  const sources = [
    "const n = read ? 0 : events.length;",
    "{!open && !isMobile ? (",
    "<Compact count={n} />",
    "<Amount value={n} />",
    "const { open, isMobile } = useSidebar();",
  ].map((text, i) => ({
    kind: "code" as const,
    path: "src/Inbox.tsx",
    line: i + 10,
    text,
  }));
  const cases = [
    "Amount.value",
    "Amount.value",
    "Compact.count",
    "Amount.value",
  ].map((name, i) => ({
    when: "isMobile=" + (i < 2) + ", open=" + (i % 2 === 1),
    result: name + " 使用 n",
    sources: [2, 3, 4, 5],
  }));
  cases.push(
    { when: "已读（read 为真）", result: "n = 0", sources: [1] },
    { when: "未读（read 为假）", result: "n = events.length", sources: [1] },
  );
  return {
    relation: "partial" as const,
    finding: "本地测试",
    sources,
    linked: {
      kind: "branches" as const,
      text: "",
      sources: [1, 2, 3, 4, 5],
      cases,
    },
  };
}

export function layoutFacts() {
  const sources = [
    "1. 纯列表用 --scroll body。列表占满正文宽度。工具栏和列值无需单独建栏。",
    "2. 列表带独立字段用 --scroll columns。xl 起左栏 21rem，右侧列表占满余宽，两栏独立滚动。窄屏先列表再详情，共用 PageBody 滚动。保留数字 0。核对字段属于当前页签。禁止直接复用基本信息。",
    "3. 显示行或 Empty。空列表仍可有独立字段。加载失败不能当作空数据。",
  ].map((text, i) => ({
    kind: "guide" as const,
    path: "docs/orders.md",
    line: i + 1,
    text,
  }));
  return {
    relation: "supported" as const,
    sources,
    linked: {
      kind: "variants" as const,
      text: "",
      sources: [1, 2, 3],
      cases: sources.map((s, i) => ({
        when: ["纯列表", "列表带独立字段", "列表为空"][i],
        result: s.text.slice(3),
        sources: [i + 1],
      })),
    },
  };
}
