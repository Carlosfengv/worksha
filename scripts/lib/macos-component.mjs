import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { gunzipSync, gzipSync } from "node:zlib";

// pkgbuild's legacy payload is gzip over POSIX odc (cpio). Change only the
// two six-digit UID/GID fields. Re-archiving the staging directory would
// drop AppleDouble records, and modifying the files would require root.
function setPayloadOwners(data, paths) {
  let start = 0;
  for (;;) {
    const header = data.toString("latin1", start, start + 76);
    if (!/^070707[0-7]{70}$/.test(header)) {
      throw new Error("安装包的 CPIO 头无效或格式不受支持");
    }
    const nameStart = start + 76;
    const nameEnd = nameStart + parseInt(header.slice(59, 65), 8);
    const size = parseInt(header.slice(65), 8);
    if (nameEnd <= nameStart || data[nameEnd - 1] !== 0) {
      throw new Error("安装包的 CPIO 文件名无效");
    }
    const name = data.toString("utf8", nameStart, nameEnd - 1);
    if (name === "TRAILER!!!") {
      if (size || paths.size || data.subarray(nameEnd).some((b) => b !== 0)) {
        throw new Error("安装包的 CPIO 结尾或文件清单不一致");
      }
      return;
    }
    if (!paths.delete(name)) throw new Error("安装包有清单外或重复的文件");
    data.fill("0", start + 24, start + 36);
    start = nameEnd + size;
  }
}

// On macOS 27 pkgbuild's default ownership mapping emits four permission
// errors even for an empty root. Preserve during staging, then assign
// root:wheel to both the receipt and the payload before product signing.
export function buildMacComponent(args, component) {
  const work = path.dirname(component);
  const draft = path.join(work, "draft.pkg");
  const parts = path.join(work, "component");
  const run = (command, args) =>
    execFileSync(command, args, { stdio: "inherit" });
  run("/usr/bin/pkgbuild", [
    ...args,
    "--ownership",
    "preserve",
    "--compression",
    "legacy",
    draft,
  ]);
  run("/usr/sbin/pkgutil", ["--expand", draft, parts]);
  const bom = path.join(parts, "Bom");
  const payload = path.join(parts, "Payload");
  const list = path.join(work, "root-files.txt");
  const records = () =>
    execFileSync("/usr/bin/lsbom", [bom], { encoding: "utf8" });
  const paths = new Set();
  const entries = records()
    .trimEnd()
    .split("\n")
    .map((line) => {
      const fields = line.split("\t");
      if (!/^\d+\/\d+$/.test(fields[2]) || paths.has(fields[0])) {
        throw new Error("安装包文件清单格式无效");
      }
      paths.add(fields[0]);
      fields[2] = "0/0";
      // pkgbuild copies the target's directory/symlink mode onto ._* AppleDouble
      // BOM entries, which are actually regular files in the payload and are
      // rejected by mkbom -i without matching directory/symlink columns.
      if (
        path.basename(fields[0]).startsWith("._") &&
        fields.length === 5 &&
        fields[3] === "0" &&
        fields[4] === "0" &&
        (fields[1].startsWith("4") || fields[1].startsWith("12"))
      ) {
        fields[1] = "100644";
      }
      return fields.join("\t");
    });
  const data = gunzipSync(fs.readFileSync(payload));
  setPayloadOwners(data, paths);
  fs.writeFileSync(payload, gzipSync(data));
  const manifest = entries.join("\n") + "\n";
  fs.writeFileSync(list, manifest);
  run("/usr/bin/mkbom", ["-i", list, bom]);
  if (records() !== manifest) throw new Error("安装包文件清单复核失败");
  run("/usr/sbin/pkgutil", ["--flatten", parts, component]);
}
