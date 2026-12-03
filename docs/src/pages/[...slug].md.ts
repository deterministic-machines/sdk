import type { APIRoute, GetStaticPaths } from "astro";
import { getCollection } from "astro:content";
import { pageMarkdown } from "../markdown";

/** Each page's Markdown, at its path plus `.md`: /guides/network.md for
 * /guides/network/, and /index.md for the home page. */
export const getStaticPaths = (async () => {
  const entries = await getCollection("docs");
  return entries.map((entry) => ({ params: { slug: entry.id }, props: { entry } }));
}) satisfies GetStaticPaths;

export const GET: APIRoute = async (context) => {
  const { entry } = context.props as { entry: Parameters<typeof pageMarkdown>[0] };
  return new Response(await pageMarkdown(entry, context), {
    headers: { "Content-Type": "text/markdown; charset=utf-8" },
  });
};
