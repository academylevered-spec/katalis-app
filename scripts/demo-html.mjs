// Generate portable demos without changing the Next.js application.
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import path from "node:path";
const dir = path.resolve("public/katalis");
const out = path.resolve(process.argv[2] || "demo-html");
mkdirSync(out, { recursive: true });
const read = (file) => readFileSync(path.join(dir, file), "utf8");
const url = (file, mime) =>
  "data:" +
  mime +
  ";base64," +
  readFileSync(path.join(dir, file)).toString("base64");
const logo = url("assets/k.svg", "image/svg+xml");
const css = read("design.css")
  .replaceAll("assets/creators.png", url("assets/creators.png", "image/png"))
  .replaceAll(
    "assets/jakarta.woff2",
    url("assets/jakarta.woff2", "font/woff2"),
  );
for (const page of ["index", "user", "admin"]) {
  const html = read(page + ".html")
    .replace(
      /<link rel="stylesheet" href="design.css"\s*\/?>/,
      () => "<style>" + css + "</style>",
    )
    .replace(
      /<script src="([\w-]+\.js)"><\/script>/g,
      (_, src) =>
        "<script>" +
        (src === "pengaturan.js" ? 'const demo=true,contactURL=""' : read(src))
          .replaceAll("assets/k.svg", logo)
          .replaceAll("</script>", "<\\/script>") +
        "</script>",
    )
    .replaceAll("assets/k.svg", logo)
    .replace(
      "</body>",
      () =>
        "<template>" +
        ["FONT", "ICON"]
          .map((x) =>
            read("assets/" + x + "-LICENSE.txt").replaceAll("<", "&lt;"),
          )
          .join("\n") +
        "</template></body>",
    );
  writeFileSync(path.join(out, page + ".html"), html);
}
