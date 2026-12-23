import { readdirSync } from "node:fs";

// Workers redirects only existing pages with a 307. Vercel's trailingSlash
// would also permanently redirect missing paths before showing the 404.
const redirects = [];
function redirect(source, destination) {
  redirects.push({ source, destination, permanent: false });
}

const pages = new URL("./src/content/docs/", import.meta.url);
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
