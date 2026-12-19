import type {
  JournalDelivery,
  JournalImage,
  PluginDocument,
} from "../../../../contracts/plugins/platform/types";

// No custom elements, URLs, form controls, active content or arbitrary attributes.
// Parse in an inert template and construct a fresh tree for both display and export.
const elements = new Set(
  "article section header footer main aside div span p h1 h2 h3 h4 h5 h6 figure figcaption ul ol li dl dt dd strong b em i small del sup sub blockquote pre code br hr table thead tbody tfoot tr th td caption".split(
    " ",
  ),
);
const properties = new Set(
  (
    "display color background-color font font-size font-weight font-family font-style font-variant-numeric " +
    "line-height letter-spacing text-align text-wrap white-space overflow-wrap list-style list-style-type " +
    "width min-width max-width height min-height max-height box-sizing margin margin-top margin-bottom margin-inline margin-block " +
    "padding padding-top padding-bottom padding-left padding-right border border-top border-bottom border-left border-radius border-collapse " +
    "grid-template-columns grid-template-rows gap align-items justify-content flex flex-wrap flex-direction " +
    "table-layout object-fit container-type break-inside break-after print-color-adjust -webkit-print-color-adjust"
  ).split(" "),
);

// Only flat rules and a small vocabulary of selectors/functions. In particular,
// no imports, CSS escapes, external resources, positioning or shadow host rules.
function safeStyles(css: string) {
  if (css.length > 32768 || /[\\@<]|\/\*/.test(css)) return "";
  const output: string[] = [];
  for (const [, selector, declarations] of css.matchAll(
    /([^{}]+)\{([^{}]*)\}/g,
  )) {
    if (output.length >= 160) break;
    if (
      selector.length > 256 ||
      !/^[\w\s.:(),*+>-]+$/.test(selector) ||
      /:(?!:marker\b|(?:marker|where|is|not|first-child|last-child)\b)/i.test(
        selector,
      )
    )
      continue;
    const clean: string[] = [];
    for (const declaration of declarations.split(";")) {
      const [name, value, extra] = declaration.split(":").map((s) => s.trim());
      if (
        !properties.has(name) ||
        !value ||
        extra !== undefined ||
        value.length > 256 ||
        !/^[\w\s.,#%()/+-]+$/.test(value) ||
        Array.from(value.matchAll(/([\w-]+)\s*\(/g)).some(
          ([, fn]) =>
            ![
              "var",
              "min",
              "max",
              "clamp",
              "minmax",
              "repeat",
              "color-mix",
              "rgb",
              "oklch",
            ].includes(fn),
        )
      )
        continue;
      clean.push(name + ":" + value);
    }
    if (clean.length)
      output.push(selector.trim() + "{" + clean.join(";") + "}");
  }
  return output.join("\n");
}

export function staticDocument(
  input: PluginDocument,
  images: JournalImage[] = [],
  deliveries: JournalDelivery[] = [],
) {
  if (!input.html || input.html.length > 524288) throw Error("插件文档无效。");
  const template = document.createElement("template");
  template.innerHTML = input.html;
  const content = document.createDocumentFragment();
  const style = document.createElement("style");
  style.textContent = safeStyles(input.css);
  content.append(style);
  let count = 0;
  let illustration = false;
  const placed = new Set<number>();
  const placedDeliveries = new Set<number>();
  function append(source: Node, parent: Node, depth: number) {
    if (++count > 12000 || depth > 64) throw Error("插件文档过于复杂。");
    if (source.nodeType === Node.TEXT_NODE) {
      parent.appendChild(document.createTextNode(source.textContent ?? ""));
      return;
    }
    if (
      !(source instanceof Element) ||
      source.namespaceURI !== "http://www.w3.org/1999/xhtml" ||
      !elements.has(source.localName)
    )
      return;
    const node = document.createElement(source.localName);
    const classes = source.getAttribute("class");
    if (classes && /^[\w -]{1,192}$/.test(classes)) node.className = classes;
    const size = source
      .getAttribute("style")
      ?.match(/^(width|height):\s*(\d{1,3}(?:\.\d{1,4})?)%;?$/);
    if (size && Number(size[2]) <= 100)
      node.style.setProperty(size[1], size[2] + "%");
    const align = source
      .getAttribute("style")
      ?.match(/^text-align:\s*(left|right|center);?$/);
    if (align) node.style.textAlign = align[1];
    const start = source.getAttribute("start");
    if (source.localName === "ol" && start && /^\d{1,9}$/.test(start))
      node.setAttribute("start", start);
    // Only the host can create an action. Ignore all plugin-supplied content
    // and attributes inside the slot, including forged labels and destinations.
    if (
      source.localName === "span" &&
      source.hasAttribute("data-session-delivery")
    ) {
      const key = source.getAttribute("data-session-delivery") ?? "";
      const index = Number(key);
      const output = deliveries[index];
      if (
        !/^(?:[0-9]|1[0-5])$/.test(key) ||
        placedDeliveries.has(index) ||
        !output ||
        !/^[a-f0-9]{64}$/.test(output.id) ||
        !["html", "file", "commit"].includes(output.kind) ||
        !output.label ||
        (output.kind !== "commit" && /[/\\]/.test(output.label))
      )
        return;
      placedDeliveries.add(index);
      const slot = document.createElement("span");
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = output.label;
      button.title =
        output.kind === "commit" ? "在浏览器中查看提交" : "在访达中显示文件";
      button.setAttribute("data-delivery-index", key);
      slot.append(button);
      parent.appendChild(slot);
      return;
    }
    // The plugin can position a host-verified preview but cannot supply a URL,
    // a filename, data bytes or any other attributes for the image.
    if (
      source.localName === "figure" &&
      source.hasAttribute("data-session-image")
    ) {
      const key = source.getAttribute("data-session-image") ?? "";
      const index = Number(key);
      const output = images[index];
      if (
        !/^[0-3]$/.test(key) ||
        placed.has(index) ||
        !output ||
        output.jpeg.length > 1024 * 1024 ||
        !output.jpeg.startsWith("/9j/") ||
        !/^[A-Za-z0-9+/]+={0,2}$/.test(output.jpeg)
      )
        return;
      placed.add(index);
      // A document plugin may label a host-provided picture. Keep only
      // the caption's text and never import embedded nodes or attributes.
      const label = source
        .querySelector(":scope > figcaption")
        ?.textContent?.trim()
        .slice(0, 180);
      const img = document.createElement("img");
      img.alt = label || output.project + "的会话配图";
      img.src = "data:image/jpeg;base64," + output.jpeg;
      const caption = document.createElement("figcaption");
      caption.textContent = label || output.project + " · 会话配图";
      node.append(img, caption);
    } else if (
      !illustration &&
      source.localName === "figure" &&
      source.hasAttribute("data-illustration")
    ) {
      illustration = true;
      node.setAttribute("data-illustration", "");
    } else {
      for (const child of source.childNodes) append(child, node, depth + 1);
    }
    parent.appendChild(node);
  }
  for (const child of template.content.childNodes) append(child, content, 0);
  if (content.childElementCount < 2) throw Error("插件未提供可展示的内容。");
  return {
    content,
    illustration,
    sessionImageCount: placed.size,
    deliveryIds: deliveries.map((d) => d.id),
    deliveryCount: placedDeliveries.size,
  };
}

// Offline reports retain visible filenames and commit URLs as plain text,
// never local paths, live controls or opaque action IDs.
export function offlineDocument(root: ShadowRoot) {
  const snapshot = document.createElement("div");
  for (const node of root.childNodes) snapshot.append(node.cloneNode(true));
  for (const button of snapshot.querySelectorAll("button[data-delivery-index]"))
    button.replaceWith(button.textContent ?? "");
  return snapshot.innerHTML;
}

export function mountDocument(
  target: HTMLElement,
  content: DocumentFragment,
  image?: string,
  onDelivery?: (index: number) => void,
) {
  const root = target.shadowRoot ?? target.attachShadow({ mode: "open" });
  const copy = content.cloneNode(true) as DocumentFragment;
  const slot = copy.querySelector("[data-illustration]");
  if (slot && image) {
    const img = document.createElement("img");
    img.src = image;
    img.alt = "本篇笔记的配图";
    slot.removeAttribute("data-illustration");
    slot.append(img);
  } else slot?.remove();
  if (onDelivery) {
    for (const button of copy.querySelectorAll<HTMLButtonElement>(
      "button[data-delivery-index]",
    )) {
      const index = Number(button.dataset.deliveryIndex);
      button.addEventListener("click", (event) => {
        if (event.isTrusted) onDelivery(index);
      });
    }
  }
  root.replaceChildren(copy);
}
