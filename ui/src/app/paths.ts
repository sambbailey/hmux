/** "/Users/me/Dev/x" -> "~/Dev/x" (also /home/me). Other paths unchanged. */
export function tildePath(path: string): string {
  return path.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, '~');
}
