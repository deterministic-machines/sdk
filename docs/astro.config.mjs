// @ts-check
import { readFileSync } from "node:fs";

import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import starlightLinksValidator from "starlight-links-validator";
import starlightLlmsTxt from "starlight-llms-txt";

const site = "https://docs.dvm.run";
const repository = "https://github.com/deterministic-machines/sdk";

/** The site's pages in reading order: what dvm.run is and a first sandbox,
 * getting in, one guide per SDK, the task guides, the concepts, then the
 * reference. The sidebar and llms.txt are both made from this list. */
const sections = [
  { label: "Start", pages: ["index", "start/access", "start/agents"] },
  { label: "SDKs", pages: ["sdks/python", "sdks/typescript", "sdks/rust"] },
  {
    label: "Guides",
    pages: [
      "guides/sessions",
      "guides/programs",
      "guides/build",
      "guides/network",
      "guides/environment",
      "guides/inspect",
      "guides/harbor",
      "guides/tinker",
    ],
  },
  {
    label: "Concepts",
    pages: ["concepts/recording", "concepts/replay", "concepts/plans"],
  },
  {
    label: "Reference",
    pages: [
      "reference/python",
      "reference/typescript",
      "reference/rust",
      "reference/http",
      "reference/wire",
      "reference/errors",
    ],
  },
];

/** A page's front matter field, read from its file. */
function frontMatter(page, field) {
  const text = readFileSync(
    new URL(`./src/content/docs/${page}.mdx`, import.meta.url),
    "utf8",
  );
  const head = text.split("\n---", 1)[0];
  const line = head.split("\n").find((line) => line.startsWith(`${field}:`));
  if (!line) throw new Error(`${page} has no ${field}`);
  return line.slice(field.length + 1).trim().replace(/^"(.*)"$/, "$1");
}

/** Every page's Markdown is served beside it, at its path plus `.md`
 * (src/pages/[...slug].md.ts); the home page's is /index.md. */
const markdownAddress = (page) => `${site}/${page}.md`;

const pageList = sections
  .map(
    ({ label, pages }) =>
      `${label}:\n\n` +
      pages
        .map(
          (page) =>
            `- [${frontMatter(page, "title")}](${markdownAddress(page)}): ${frontMatter(page, "description")}`,
        )
        .join("\n"),
  )
  .join("\n\n");

export default defineConfig({
  site,
  // Pages are directories (/guides/network/), so each page's Markdown can sit
  // beside it as a file (/guides/network.md).
  trailingSlash: "always",
  build: { format: "directory" },
  integrations: [
    starlight({
      title: "dvm.run docs",
      description:
        "Sandboxes for agents that record every run, so you can seek to any point of a finished run and read its files.",
      logo: {
        light: "./src/assets/dvm-light.svg",
        dark: "./src/assets/dvm-dark.svg",
        replacesTitle: true,
        alt: "dvm",
      },
      favicon: "/favicon.svg",
      customCss: ["./src/styles/brand.css"],
      social: [{ icon: "github", label: "GitHub", href: repository }],
      editLink: { baseUrl: `${repository}/edit/main/docs/` },
      lastUpdated: false,
      // Expressive Code renders code at build time; it adds no scripts but
      // the copy button's own, which it inlines.
      expressiveCode: {
        themes: ["github-dark-default", "github-light-default"],
        styleOverrides: {
          borderRadius: "10px",
          borderColor: "var(--dvm-border)",
          codeBackground: "var(--dvm-muted)",
          frames: {
            editorTabBarBackground: "var(--dvm-card)",
            editorActiveTabBackground: "var(--dvm-muted)",
            terminalTitlebarBackground: "var(--dvm-card)",
            terminalBackground: "var(--dvm-muted)",
          },
          uiFontFamily: "var(--sl-font)",
          codeFontFamily: "var(--sl-font-mono)",
        },
      },
      components: {
        Head: "./src/components/Head.astro",
        PageTitle: "./src/components/PageTitle.astro",
        SocialIcons: "./src/components/SocialIcons.astro",
      },
      sidebar: sections.map(({ label, pages }) => ({
        label,
        items: pages.map((page) =>
          page === "index" ? { label: "What dvm.run is", link: "/" } : page,
        ),
      })),
      plugins: [
        starlightLinksValidator({ errorOnLocalLinks: true }),
        starlightLlmsTxt({
          projectName: "dvm.run",
          description:
            "dvm.run runs a Docker image in a sandbox through an API, from Python, TypeScript or Rust. Every sandbox is recorded as it runs; once it exits, you can seek to any point of its run, step through its events and read its files there.",
          details: [
            "Read first: [For coding agents](" +
              markdownAddress("start/agents") +
              "), the shortest correct way to install an SDK, authenticate without a browser, start a sandbox and read its output.",
            "",
            "Every page is also served as Markdown: its address plus `.md` (https://docs.dvm.run/guides/network/ is https://docs.dvm.run/guides/network.md; the home page is https://docs.dvm.run/index.md).",
            "",
            pageList,
          ].join("\n"),
          promote: ["index", "start/agents", "start/access"],
          demote: ["reference/**"],
          exclude: ["reference/typescript", "reference/python", "reference/rust"],
          // A heading's "Section titled" link is for the eye, not for a reader of text.
          customSelectors: { all: [".sl-anchor-link"] },
          optionalLinks: [
            { label: "SDK source", url: repository, description: "the three SDKs and the API's types, Apache-2.0" },
            { label: "Pricing", url: "https://dvm.run/pricing/", description: "plans, limits and rates" },
          ],
        }),
      ],
    }),
  ],
});
