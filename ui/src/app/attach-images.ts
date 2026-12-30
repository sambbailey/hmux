import type { HmuxApi } from './api.service';

/** Whose machine a file is for: the one that holds this agent or workspace. */
export type FilePlace = { agentId: string } | { workspaceId: string };

/** Save an image pasted here on `at`'s machine; resolves to its path there. */
export async function savePasted(api: HmuxApi, file: File, at: FilePlace): Promise<string> {
  return api.savePastedImage(base64Of(await readDataUrl(file)), file.type, at);
}

/** Copy an image on this machine to `at`'s, a remote; resolves to its path there. */
export async function copyImage(api: HmuxApi, path: string, at: FilePlace): Promise<string> {
  const url = await api.imagePreview(path);
  const mime = /^data:([^;,]+)/.exec(url)?.[1] ?? '';
  return api.savePastedImage(base64Of(url), mime, at);
}

function base64Of(dataUrl: string): string {
  return dataUrl.replace(/^data:[^,]*,/, '');
}

function readDataUrl(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result));
    r.onerror = () => reject(r.error);
    r.readAsDataURL(file);
  });
}
