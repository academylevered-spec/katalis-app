const $ = (q) => document.querySelector(q),
  $$ = (q) => [...document.querySelectorAll(q)];
const esc = (x) =>
  String(x ?? "").replace(
    /[&<>"']/g,
    (c) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[
        c
      ],
  );
function icon(n) {
  return `<svg class="ic" aria-hidden="true" width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">${paths[n] || ""}</svg>`;
}
function btn(a, t = "", i = "", cls = "", label = "") {
  return `<button type="button" data-act="${esc(a)}" class="${cls}" ${label ? 'aria-label="' + esc(label) + '" title="' + esc(label) + '"' : ""}>${i ? icon(i) : ""}${esc(t)}</button>`;
}
const fmt = (n, compact = false) =>
  n == null || !Number.isFinite(+n)
    ? "—"
    : Number(n).toLocaleString("id-ID", {
        notation: compact ? "compact" : "standard",
        maximumFractionDigits: compact ? 1 : 2,
      });
const num = (n) => fmt(n, true),
  rp = (n, c = false) => (n == null ? "—" : "Rp" + fmt(n, c)),
  pct = (n) => (n == null ? "—" : fmt(n) + "%"),
  date = (d) =>
    d && Number.isFinite(Date.parse(d))
      ? new Date(d).toLocaleDateString("id-ID", {
          day: "numeric",
          month: "short",
          year: "numeric",
        })
      : "—";
const dur = (v) =>
  v.durationSeconds
    ? [Math.floor(v.durationSeconds / 60), v.durationSeconds % 60]
        .map((x) => String(x).padStart(2, "0"))
        .join(":")
    : esc(v.duration || "—");
const link = (u) => (/^https:\/\//i.test(u) ? esc(u) : "");
const rate = (v) =>
  v.engagementRate ??
  (v.views && v.likes != null && v.comments != null && v.shares != null
    ? ((v.likes + v.comments + v.shares) / v.views) * 100
    : null);
function photo(v, cls = "") {
  const n = v.photo,
    src =
      v.thumbnailKey && !demo
        ? "/api/thumbs/" + encodeURIComponent(v.thumbnailKey)
        : link(v.image) ||
          (/^\/[^/]/.test(v.image) && !demo ? esc(v.image) : "");
  return `<span class="pic ${cls} ${Number.isInteger(n) ? "sample" : ""}" ${Number.isInteger(n) ? 'style="--x:' + (n % 3) * 50 + "%;--y:" + Math.floor(n / 3) * 50 + '%"' : ""}>${Number.isInteger(n) ? "" : src ? '<img loading="lazy" src="' + src + '" alt="Pratinjau konten">' : icon("clapperboard")}</span>`;
}
document.addEventListener(
  "error",
  (e) => {
    if (e.target.matches?.(".pic img"))
      e.target.parentNode.innerHTML = icon("clapperboard");
  },
  true,
);
const dbKey = "katalis-demo-3";
function read(k, f) {
  try {
    return JSON.parse(localStorage.getItem(k)) ?? f;
  } catch {
    return f;
  }
}
function write(k, v) {
  try {
    localStorage.setItem(k, JSON.stringify(v));
  } catch {
    toast("Penyimpanan browser tidak tersedia");
  }
}
let db = demo ? read(dbKey, examples()) : null,
  me,
  admin = false,
  token = "",
  page = "",
  saved = [],
  historyList = [];
function toast(t) {
  let bar = document.createElement("div");
  bar.className = "toast";
  bar.textContent = t;
  ($("dialog[open]") || document.body).append(bar);
  setTimeout(() => bar.remove(), 3200);
}
function modal(body, cls = "") {
  const d = $("dialog");
  d.className = cls;
  d.innerHTML = btn("close", "", "x", "close", "Tutup") + body;
  if (!d.open) d.showModal();
  d.scrollTop = 0;
}
function closeBox() {
  $("dialog").close();
  $("dialog").innerHTML = "";
}
async function api(path, body, method = body ? "POST" : "GET") {
  if (demo) throw Error("Fitur ini perlu server Katalis.");
  const r = await fetch("/api/" + path, {
    method,
    cache: "no-store",
    headers: {
      ...(body instanceof FormData
        ? {}
        : { "Content-Type": "application/json" }),
      ...(token ? { Authorization: "Bearer " + token } : {}),
    },
    body:
      body instanceof FormData ? body : body ? JSON.stringify(body) : undefined,
  });
  const data = await r
    .json()
    .catch(() => ({ error: "Server tidak dapat dihubungi.", ok: false }));
  if ([401, 403].includes(r.status) && token && path === "auth/me")
    location.replace("index.html");
  if (r.status === 401 && token && path !== "auth/login")
    location.replace("index.html");
  if (!r.ok || !data.ok) throw Error(data.error || "Permintaan gagal.");
  return data;
}
async function refresh() {
  if (!demo) {
    const [data, r] = await Promise.all([
      api(admin ? "admin/overview" : "workspace/data"),
      api(admin ? "admin/requests" : "requests"),
    ]);
    db = { ...data, requests: r.requests };
  } else write(dbKey, db);
}
function formHandler(id, fn) {
  $(id).onsubmit = async (e) => {
    e.preventDefault();
    const f = e.currentTarget,
      b = f.querySelector("button:not([type=button])");
    if (b) b.disabled = true;
    try {
      await fn(Object.fromEntries(new FormData(f)), f);
    } catch (err) {
      if (f.querySelector("[role=alert]"))
        f.querySelector("[role=alert]").textContent = err.message;
      else toast(err.message);
    } finally {
      if (b) b.disabled = false;
    }
  };
}
function empty(msg = "Belum ada data.") {
  return '<div class="empty">' + icon("search") + esc(msg) + "</div>";
}
function table(head, rows) {
  return rows.length
    ? '<div class="table"><table><thead><tr>' +
        head.map((h) => "<th>" + esc(h) + "</th>").join("") +
        "</tr></thead><tbody>" +
        rows
          .map(
            (row) =>
              "<tr>" + row.map((c) => "<td>" + c + "</td>").join("") + "</tr>",
          )
          .join("") +
        "</tbody></table></div>"
    : empty("Tidak ada data yang cocok.");
}
function options(list, selected) {
  return list
    .map((x) => {
      let [v, t] = Array.isArray(x) ? x : [x, x];
      return `<option value="${esc(v)}" ${v == selected ? "selected" : ""}>${esc(t)}</option>`;
    })
    .join("");
}
function field(name, label, type = "text", attrs = "required") {
  return `<label>${esc(label)}<input type="${type}" name="${name}" ${attrs}></label>`;
}
function stats(items) {
  return (
    '<div class="stats">' +
    items
      .map(
        ([i, label, n]) =>
          `<article class="box"><span class="tile">${icon(i)}</span><div><small>${esc(label)}</small><h2>${esc(n)}</h2></div></article>`,
      )
      .join("") +
    "</div>"
  );
}
const types = {
    related_content: "Konten relevan",
    keyword_volume: "Volume kata kunci",
    product_view: "Detail produk",
  },
  statuses = {
    pending: "Menunggu",
    processing: "Diproses",
    available: "Tersedia",
    rejected: "Ditolak",
  };
function requests() {
  return table(
    [
      "ID Produk",
      "Permintaan",
      "Catatan",
      "Tanggal",
      "Status",
      admin ? "Tindakan" : "Respons",
    ],
    db.requests
      .map((r, i) =>
        !admin && demo && r.userId !== me.id
          ? null
          : [
              esc(r.productId),
              esc(r.requestTypes.map((x) => types[x]).join(", ")),
              esc(r.note),
              date(r.createdAt),
              '<span class="tag ' +
                r.status +
                '">' +
                esc(statuses[r.status]) +
                "</span>",
              admin
                ? btn("process:" + i, "Tinjau", "", "outline")
                : esc(r.publicNote || "—"),
            ],
      )
      .filter(Boolean),
  );
}
