import { existsSync, readdirSync, readFileSync } from "node:fs";

// Vercel runs a compiled copy in .vercel/, which may have its own package.json.
const here = new URL(".", import.meta.url);
const root = here.pathname.endsWith("/.vercel/") ? new URL("../", here) : here;
const manifest = new URL("package.json", root);
const pages = new URL("src/content/docs/", root);
if (
  !existsSync(manifest) ||
  JSON.parse(readFileSync(manifest, "utf8")).name !== "dvm-docs" ||
  !existsSync(new URL("index.mdx", pages))
) {
  throw new Error(
    `Expected the dvm-docs package and src/content/docs/index.mdx in ${root.pathname}. Set Vercel's Root Directory to docs.`,
  );
}

// Workers redirects only existing pages with a 307. Vercel's trailingSlash
// would also permanently redirect missing paths before showing the 404.
const redirects = [];
function redirect(source, destination) {
  redirects.push({ source, destination, permanent: false });
}

for (const file of readdirSync(pages, { recursive: true })) {
  if (!file.endsWith(".mdx")) continue;
  const path = file === "index.mdx" ? "" : `/${file.slice(0, -4)}`;
  if (path) {
    redirect(path, `${path}/`);
    redirect(`${path}.html`, `${path}/`);
  }
  redirect(`${path}/index`, `${path}/`);
  redirect(`${path}/index.html`, `${path}/`);
  redirect(`${path}/index/`, `${path}/index`);
}

// Starlight emits 404.html as a standalone file.
for (const alias of ["/404.html", "/404/", "/404/index", "/404/index.html"]) {
  redirect(alias, "/404");
}

export const config = {
  installCommand: "npm ci",
  buildCommand: "npm run build && rm dist/_headers",
  outputDirectory: "dist",
  redirects,
  rewrites: [{ source: "/404", destination: "/404.html" }],
  headers: [
    {
      source: "/_astro/(.*)",
      headers: [{ key: "Cache-Control", value: "public, max-age=31536000, immutable" }],
    },
    {
      source: "/(.*)\\.md",
      headers: [{ key: "Content-Type", value: "text/markdown; charset=utf-8" }],
    },
  ],
};
