/** Where a page's Markdown is served: the page's path plus `.md`, and
 * /index.md for the home page (src/pages/[...slug].md.ts). */
export function markdownPath(id: string): string {
  return `/${id === "" ? "index" : id}.md`;
}
