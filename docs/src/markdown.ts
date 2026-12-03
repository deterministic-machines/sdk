import mdxServer from "@astrojs/mdx/server.js";
import type { APIContext } from "astro";
import { experimental_AstroContainer } from "astro/container";
import { type CollectionEntry, render } from "astro:content";
import type { Element, Root } from "hast";
import { matches, select, selectAll } from "hast-util-select";
import rehypeParse from "rehype-parse";
import rehypeRemark from "rehype-remark";
import remarkGfm from "remark-gfm";
import remarkStringify from "remark-stringify";
import { unified } from "unified";
import { remove } from "unist-util-remove";

const container = await experimental_AstroContainer.create({
  renderers: [{ name: "astro:jsx", ssr: mdxServer }],
});

/** A page's rendered HTML back to Markdown, as starlight-llms-txt makes
 * llms-full.txt: each code block keeps its language and its file's path,
 * and each set of tabs becomes a list, a tab's label then its content. */
const toMarkdown = unified()
  .use(rehypeParse, { fragment: true })
  .use(() => (tree: Root) => {
    for (const frame of selectAll(".expressive-code", tree)) {
      const pre = select("pre", frame);
      const code = select("code", frame);
      const title = select("figcaption .title", frame);
      if (pre?.properties.dataLanguage && code) {
        code.properties.className = [`language-${pre.properties.dataLanguage}`];
      }
      if (code) {
        // One text per line: Expressive Code draws each line as its own
        // element, and an empty one as a line feed.
        const lines = selectAll(".ec-line", code).map((line) => text(line).replace(/\n$/, ""));
        code.children = [{ type: "text", value: lines.join("\n") }];
      }
      remove(frame, (node) => matches("figcaption, .copy, script", node as Element));
      if (title && pre) {
        const file = title.children.map((child) => ("value" in child ? child.value : "")).join("");
        frame.children.unshift({
          type: "element",
          tagName: "p",
          properties: {},
          children: [{ type: "element", tagName: "code", properties: {}, children: [{ type: "text", value: file }] }],
        });
      }
    }
    for (const tabs of selectAll("starlight-tabs", tree)) {
      const labels = selectAll('[role="tab"]', tabs);
      const panels = selectAll('[role="tabpanel"]', tabs);
      tabs.tagName = "ul";
      tabs.properties = {};
      tabs.children = labels.map((label, index) => ({
        type: "element",
        tagName: "li",
        properties: {},
        children: [
          {
            type: "element",
            tagName: "p",
            properties: {},
            children: [
              {
                type: "text",
                value: label.children
                  .map((child) => ("value" in child ? child.value.trim() : ""))
                  .join(""),
              },
            ],
          },
          ...(panels[index] ? [panels[index]] : []),
        ],
      }));
    }
    remove(tree, (node) => node.type === "comment" || matches(".sl-anchor-link", node as Element));
  })
  .use(rehypeRemark)
  .use(remarkGfm)
  .use(remarkStringify);

/** The text a node holds. */
function text(node: Root | Root["children"][number]): string {
  if ("value" in node) return node.value;
  return "children" in node ? node.children.map(text).join("") : "";
}

/** The page as Markdown: its title, what it's about, where it lives, then
 * its content. */
export async function pageMarkdown(entry: CollectionEntry<"docs">, context: APIContext): Promise<string> {
  const { Content } = await render(entry);
  const html = await container.renderToString(Content, context);
  const body = String(await toMarkdown.process(html)).trim();
  const path = entry.id === "index" ? "/" : `/${entry.id}/`;
  const page = new URL(path, context.site);
  return [
    `# ${entry.data.title}`,
    `> ${entry.data.description}`,
    `This is the Markdown of ${page}. Every page of the dvm.run docs is served as Markdown at its address plus \`.md\`; the list of pages is ${new URL("/llms.txt", context.site)}.`,
    body,
  ].join("\n\n") + "\n";
}
