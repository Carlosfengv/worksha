// Local desktop builds do not load remote pdf.worker scripts from CDN.
// FileThumbnail catches rejections and renders its built-in file-type icon.
export const GlobalWorkerOptions = { workerSrc: "" };
export const version = "0.0.0";
export function getDocument(): never {
  throw new Error(
    "PDF thumbnail rendering is disabled in offline desktop mode.",
  );
}
