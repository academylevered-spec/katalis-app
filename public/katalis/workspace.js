const userNav = [
  [
    "Riset",
    ["videos", "Konten Trending", "flame"],
    ["creators", "Analisis Kreator", "users"],
    ["products", "Produk Trending", "package"],
    ["keywords", "Volume Kata Kunci", "chart-column"],
    ["related", "Kata Kunci Produk", "hash"],
    ["lookup", "Product View", "scan-search"],
  ],
  [
    "Ruang kerja",
    ["saved", "Koleksi Tersimpan", "bookmark"],
    ["recent", "Riwayat", "history"],
    ["requests", "Permintaan Produk", "clipboard-list"],
  ],
];
let filters = {},
  query = "",
  limit = 24;
function navigate(id) {
  page = id;
  filters = {};
  query = "";
  limit = 24;
  document.body.classList.remove("open");
  window.scrollTo(0, 0);
  const nav = admin ? adminNav : userNav;
  const title = nav.flatMap((x) => x.slice(1)).find((x) => x[0] === page)[1];
  $("aside").innerHTML =
    `<div class="brand"><img src="assets/logo.svg" alt="">Catalyst</div>${nav.map(([h, ...links]) => "<small>" + h + "</small>" + links.map(([key, label, i]) => btn("go:" + key, label, i, id === key ? "active" : "")).join("")).join("")}<div class="account"><div class="row"><b class="initial">${esc(me.name.slice(0, 1))}</b><div><b>${esc(me.name)}</b><small>${admin ? "Administrator" : "Sisa akses " + Math.max(0, Math.ceil((Date.parse(me.expiresAt) - Date.now()) / day)) + " hari"}</small></div></div>${btn("logout", "Keluar", "log-out")}</div>`;
  $("#desk").innerHTML =
    `<div class="top flex"><div class="row">${btn("menu", "", "menu", "mobile", "Menu")}${icon(admin ? "shield-check" : "layout-dashboard")}${admin ? "Panel Admin" : "Ruang Kreator"}<span class="crumb">${icon("chevron-right")}${title}</span></div><div class="row">${demo ? '<span class="tag">Demo</span>' : ""}<span class="country">🇮🇩 Indonesia · IDR</span>${demo ? "" : '<span class="tag" id="live">Sinkronisasi…</span>'}${btn("sync", "", "refresh-cw", "square", "Muat ulang data")}</div></div><div class="pad"><div class="flex heading"><h1>${title}</h1><div id="actions" class="row"></div></div><div id="tools"></div><div id="result"></div></div>`;
  live(liveState);
  if (admin) adminPage();
  else memberPage();
}
function search(placeholder, render) {
  $("#tools").innerHTML +=
    `<label class="field search">${icon("search")}<input type="search" placeholder="${esc(placeholder)}" aria-label="${esc(placeholder)}"></label>`;
  $(".search input").oninput = (e) => {
    query = e.target.value.trim().toLowerCase();
    limit = 24;
    render();
  };
}
const matches = (...a) => a.join(" ").toLowerCase().includes(query);
function memberPage() {
  if (["videos", "saved", "recent"].includes(page)) {
    $("#actions").innerHTML = btn(
      "export",
      "Ekspor CSV",
      "download",
      "outline",
    );
    videoFilters();
    return;
  }
  if (page === "requests") {
    $("#tools").innerHTML =
      `<form class="box stack" id="request"><h3>Ajukan riset produk</h3>${field("productId", "ID atau tautan TikTok Shop")}<select name="kind">${options(Object.entries(types))}</select>${field("note", "Catatan", "text", 'maxlength="300"')}<button class="primary">Kirim permintaan</button></form>`;
    $("#result").innerHTML = requests();
    formHandler("#request", async (f) => {
      const data = {
        productId: f.productId.trim(),
        note: f.note,
        requestTypes: [f.kind],
      };
      if (demo) {
        if (!/\d{8,24}/.test(data.productId))
          throw Error("Masukkan ID produk yang valid.");
        db.requests.unshift({
          ...data,
          userId: me.id,
          status: "pending",
          createdAt: dateAt(0),
        });
      } else {
        const r = await api("requests", data);
        if (r.available) {
          toast("Produk sudah tersedia di katalog.");
          return;
        }
      }
      await refresh();
      navigate(page);
      toast("Permintaan terkirim");
    });
    return;
  }
  if (page === "lookup") {
    $("#tools").innerHTML =
      `<form class="box stack" id="lookup">${field("query", "ID produk atau URL TikTok Shop", "text", demo ? 'required value="' + esc(db.products[0]?.id) + '"' : "required")}<button class="primary">Cari produk</button></form>`;
    formHandler("#lookup", async ({ query }) => {
      if (demo) {
        const i = db.products.findIndex((p) => query.includes(p.id));
        if (i < 0) throw Error("Produk tidak ditemukan di katalog demo.");
        return product(i);
      }
      const { data: d } = await api("product-view", { query });
      $("#result").innerHTML =
        '<div class="box stack"><h2>' +
        esc(d.title) +
        "</h2><b>" +
        esc(
          d.price.currency === "IDR"
            ? d.price.realPrice
            : "Harga rupiah tidak tersedia",
        ) +
        "</b><p>" +
        esc(d.descriptionText) +
        "</p><b>Terjual · " +
        fmt(d.soldCount) +
        "</b></div>";
    });
    return;
  }
  if (page === "related") {
    $("#actions").innerHTML =
      '<select id="product" aria-label="Pilih produk">' +
      options(db.products.map((x) => [x.id, x.name])) +
      "</select>";
    $("#product").onchange = research;
  }
  search("Cari nama, kategori, atau ID…", research);
  research();
}
function research() {
  let html;
  if (page === "products")
    html = table(
      ["Produk", "Kategori", "Harga", "Terjual", "Estimasi GMV", ""],
      db.products
        .map((p, i) =>
          matches(p.id, p.name, p.category)
            ? [
                esc(p.name),
                esc(p.category),
                rp(p.price),
                fmt(p.unitsSold),
                rp(p.estimatedGmv),
                btn("product:" + i, "Detail", "", "outline"),
              ]
            : null,
        )
        .filter(Boolean),
    );
  else if (page === "creators") {
    const creators = new Map();
    for (let v of db.videos) {
      const n = v.creatorHandle || "Tanpa nama";
      if (!matches(n)) continue;
      const c = creators.get(n) || [];
      c.push(v);
      creators.set(n, c);
    }
    const total = (arr, key) =>
      arr.every((x) => x[key] == null)
        ? null
        : arr.reduce((s, v) => s + (v[key] || 0), 0);
    html = table(
      ["Kreator", "Konten", "Tayangan", "Suka", "GMV", ""],
      [...creators].map(([n, c]) => [
        esc(n),
        c.length,
        fmt(total(c, "views")),
        fmt(total(c, "likes")),
        rp(total(c, "estimatedGmv")),
        btn("creator:" + db.videos.indexOf(c[0]), "Konten", "", "outline"),
      ]),
    );
  } else
    html = table(
      [
        "Kata kunci",
        "Kategori",
        "Volume",
        "Pertumbuhan",
        "Persaingan",
        "Peluang",
      ],
      db.keywords
        .filter(
          (k) =>
            matches(k.keyword, k.category, k.productId) &&
            (page !== "related" || k.productId === $("#product").value),
        )
        .map((k) => [
          esc(k.keyword),
          esc(k.category),
          fmt(k.estimatedVolume),
          pct(k.growth),
          esc(k.competition || "—"),
          fmt(k.opportunityScore),
        ]),
    );
  $("#result").innerHTML = html;
}
function product(i) {
  const p = db.products[i];
  modal(
    `<h2>${esc(p.name)}</h2><p>${esc(p.category)} · ${esc(p.id)}</p><div class="metrics">${metrics(
      [
        ["Harga", rp(p.price)],
        ["Terjual", fmt(p.unitsSold)],
        ["GMV", rp(p.estimatedGmv)],
        ["Komisi", pct(p.commission)],
      ],
    )}</div><p>${esc(p.description)}</p>${btn("related:" + i, "Lihat kata kunci", "hash", "primary")}`,
  );
}
function videoFilters() {
  const roots = db.categories.filter(
    (x) => !x.parentId && x.isActive !== false,
  );
  const choices = [
    ...new Set([
      ...roots.map((x) => x.name),
      ...db.videos
        .filter((v) => !v.categoryId)
        .map((v) => v.category)
        .filter(Boolean),
    ]),
  ];
  const subs = db.categories
    .filter(
      (x) =>
        x.parentId &&
        x.parentId === roots.find((r) => r.name === filters.category)?.id &&
        x.isActive !== false,
    )
    .map((x) => x.name);
  let controls = {
    category: ["Kategori", ...choices],
    ...(subs.length ? { subCategory: ["Subkategori", ...subs] } : {}),
    duration: ["Durasi", "≤ 30 detik", "31–60 detik", "> 60 detik"],
    views: ["Tayangan", "< 100 rb", "100 rb – 1 jt", "≥ 1 jt"],
    promotion: ["Promosi", "Iklan", "Organik", "AI"],
    source: [
      "Sumber",
      ...new Set(db.videos.map((v) => v.source).filter(Boolean)),
    ],
    days: [
      "Semua tanggal",
      "7 hari terakhir",
      "30 hari terakhir",
      "90 hari terakhir",
    ],
  };
  $("#tools").innerHTML =
    `<div class="filters box"><div class="row bar"><div class="tabs">${["Semua", "Video", "Foto"].map((x, i) => btn("type:" + i, x, "", (filters.type || 0) == i ? "chosen" : "")).join("")}</div><div id="finder"></div><select id="sort" aria-label="Urutkan">${options(
      [
        ["", "Urutkan · Tren"],
        ["views", "Tayangan tertinggi"],
        ["likes", "Suka terbanyak"],
        ["estimatedGmv", "GMV tertinggi"],
        ["sales", "Terlaris"],
        ["recent", "Terbaru"],
      ],
      filters.sort,
    )}</select></div><div class="row drop">${Object.entries(controls)
      .map(
        ([k, [label, ...opts]]) =>
          `<select data-filter="${k}" aria-label="${label}">${options([["", label], ...opts], filters[k])}</select>`,
      )
      .join("")}${btn("reset", "Reset", "rotate-ccw", "text")}</div></div>`;
  $("#finder").innerHTML =
    '<label class="field search">' +
    icon("search") +
    '<input aria-label="Cari konten" type="search" value="' +
    esc(query) +
    '" placeholder="Cari konten, kreator, atau ID…"></label>';
  $(".search input").oninput = (e) => {
    query = e.target.value.toLowerCase().trim();
    limit = 24;
    grid();
  };
  $$("[data-filter],#sort").forEach(
    (el) =>
      (el.onchange = () => {
        let k = el.dataset.filter || "sort";
        filters[k] = el.value;
        limit = 24;
        if (k === "category") {
          delete filters.subCategory;
          videoFilters();
        } else grid();
      }),
  );
  grid();
}
function selected() {
  const f = filters;
  let list = db.videos.filter((v) => {
    if (
      (page === "recent" && !historyList.includes(v.id)) ||
      (page === "saved" && !saved.includes(v.id))
    )
      return false;
    if (!matches(v.id, v.creatorHandle, v.caption, v.category, v.productId))
      return false;
    if (f.type && v.type !== ["", "video", "photo"][f.type]) return false;
    for (const k of ["category", "subCategory", "source"])
      if (f[k] && v[k] !== f[k]) return false;
    if (
      f.days &&
      !(
        Date.parse(v.postedAt || v.publishedAt) >=
        Date.now() - parseInt(f.days) * day
      )
    )
      return false;
    let s = v.durationSeconds,
      n = v.views,
      ad = v.isAd || v.label === "AD";
    if (
      f.duration &&
      (!s ||
        f.duration !==
          (s <= 30 ? "≤ 30 detik" : s <= 60 ? "31–60 detik" : "> 60 detik"))
    )
      return false;
    if (
      f.views &&
      (n == null ||
        f.views !==
          (n < 1e5 ? "< 100 rb" : n < 1e6 ? "100 rb – 1 jt" : "≥ 1 jt"))
    )
      return false;
    return (
      !f.promotion ||
      (f.promotion === "AI"
        ? v.label === "AI"
        : f.promotion === "Iklan"
          ? ad
          : !ad)
    );
  });
  if (f.sort === "recent")
    list.sort(
      (a, b) =>
        Date.parse(b.postedAt || b.publishedAt) -
        Date.parse(a.postedAt || a.publishedAt),
    );
  else if (f.sort) list.sort((a, b) => (b[f.sort] ?? -1) - (a[f.sort] ?? -1));
  else if (page === "recent")
    list.sort((a, b) => historyList.indexOf(a.id) - historyList.indexOf(b.id));
  else
    list.sort(
      (a, b) =>
        (b.growth ?? b.views ?? b.estimatedGmv ?? 0) -
        (a.growth ?? a.views ?? a.estimatedGmv ?? 0),
    );
  return list;
}
function metrics(rows) {
  return rows
    .map(([l, n]) => `<div><small>${esc(l)}</small><b>${esc(n)}</b></div>`)
    .join("");
}
function grid() {
  let list = selected();
  $("#result").innerHTML =
    `<div class="caption">${fmt(list.length)} konten ${page === "recent" ? btn("clear", "Hapus riwayat", "", "text") : ""}</div>` +
    (list.length
      ? `<div class="grid">${list
          .slice(0, limit)
          .map((v) => {
            const i = db.videos.indexOf(v),
              on = saved.includes(v.id);
            return `<article class="box pc"><button class="post" aria-label="Putar ${esc(v.caption)}" data-act="detail:${i}">${photo(v)}<span class="play">${icon(v.type === "photo" ? "image" : "play")}</span><small>${num(v.views)} tayangan</small></button><div><small>${esc(v.creatorHandle || "Tanpa nama")} · ${esc(v.category || "")}</small><button class="pcName clamp" data-act="detail:${i}">${esc(v.caption)}</button><small>ID produk · ${esc(v.productId || "—")}</small><div class="pcMeta"><b>${num(v.sales)} terjual</b><span>${rp(v.estimatedGmv, true)} GMV</span></div><small>${date(v.postedAt || v.publishedAt)}</small><div class="pcButtons">${btn("detail:" + i, "Detail", "", "primary")}${btn("save:" + i, "", on ? "bookmark-check" : "bookmark", "outline", on ? "Hapus dari koleksi" : "Simpan ke koleksi")}</div></div></article>`;
          })
          .join(
            "",
          )}</div>${list.length > limit ? btn("more", "Tampilkan lagi", "", "outline more") : ""}`
      : empty(
          !db.videos.length
            ? "Katalog konten masih kosong. Admin bisa menambahkan data melalui menu Impor Data."
            : "Tidak ada konten. Coba ubah filter atau pilihan koleksi.",
        ));
}
function detail(v, preview = false) {
  let i = db.videos.indexOf(v);
  if (!preview) {
    historyList = [v.id, ...historyList.filter((x) => x !== v.id)].slice(
      0,
      100,
    );
    write("recent-" + me.id, historyList);
  }
  const p = (preview ? examples() : db).products.find(
    (p) => p.id === v.productId,
  );
  const url = /^https:\/\/([\w-]+\.)*tiktok\.com\//i.test(v.tiktokUrl)
    ? link(v.tiktokUrl)
    : "";
  const clip = url.match(/\/video\/(\d{8,24})/)?.[1];
  modal(
    `<div class="split"><div class="deep">${photo(v)}${clip ? '<button class="play" data-act="watch" data-clip="' + clip + '" aria-label="Putar di TikTok">' + icon("play") + "</button>" : ""}<small>${url ? "TikTok" : "Pratinjau gambar"}</small></div><div class="info"><span class="tag">${preview || demo ? "Data contoh" : esc(v.source)}</span><h2>${esc(v.caption)}</h2><p>${esc(v.creatorHandle)} · ${dur(v)} · ${date(v.postedAt || v.publishedAt)} ${url ? '<a class="text" target="_blank" rel="noopener" href="' + url + '">Buka TikTok ↗</a>' : ""}</p><div class="metrics">${metrics(
      [
        ["Tayangan", fmt(v.views)],
        ["Interaksi", pct(rate(v))],
        ["Suka", fmt(v.likes)],
        ["Komentar", fmt(v.comments)],
        ["Terjual", fmt(v.sales)],
        ["Estimasi GMV", rp(v.estimatedGmv)],
      ],
    )}</div>${p ? '<div class="box attached">' + icon("package") + "<div><b>" + esc(p.name) + "</b><p>" + rp(p.price) + " · " + fmt(p.unitsSold) + " terjual</p></div></div>" : ""}<div id="insight"></div><div class="row">${preview ? btn("focus", "Masuk ke Katalis", "key-round", "primary") : btn("idea:" + i, "Buat ide", "sparkles", "soft") + btn("analysis:" + i, "Analisis", "chart-column", "primary") + btn("save:" + i, "", saved.includes(v.id) ? "bookmark-check" : "bookmark", "square", "Simpan atau hapus dari koleksi")}</div></div></div>`,
    "wide",
  );
}
async function memberAction(a, k) {
  let v = db.videos[k];
  switch (a) {
    case "more":
      limit += 24;
      return grid();
    case "clear":
      historyList = [];
      write("recent-" + me.id, []);
      return grid();
    case "type":
      filters.type = +k;
      return videoFilters();
    case "reset":
      return navigate(page);
    case "detail":
      return detail(v);
    case "product":
      return product(k);
    case "related":
      closeBox();
      navigate("related");
      $("#product").value = db.products[k].id;
      return research();
    case "creator":
      navigate("videos");
      query = (v.creatorHandle || "").toLowerCase();
      return videoFilters();
    case "save":
      saved = saved.includes(v.id)
        ? saved.filter((x) => x !== v.id)
        : [v.id, ...saved];
      write("saved-" + me.id, saved);
      grid();
      if ($("dialog[open] .square"))
        $("dialog .square").innerHTML = icon(
          saved.includes(v.id) ? "bookmark-check" : "bookmark",
        );
      return toast(
        saved.includes(v.id) ? "Disimpan ke koleksi" : "Dihapus dari koleksi",
      );
    case "analysis":
    case "idea": {
      const product =
        db.products.find((p) => p.id === v.productId)?.name ||
        v.category ||
        v.caption;
      const text =
        a === "analysis"
          ? `Dibagikan ${fmt(v.shares)} kali. ${v.views && v.sales != null ? "Tiap 1.000 tayangan menghasilkan sekitar " + fmt((v.sales / v.views) * 1000) + " penjualan." : "Rasio penjualan belum tersedia."} ${v.sales && v.estimatedGmv != null ? "Rata-rata GMV per penjualan " + rp(Math.round(v.estimatedGmv / v.sales)) + "." : ""}`
          : `“Apa yang perlu kamu tahu sebelum mencoba ${product}?” Buka dengan hasil akhir, tunjukkan dua langkah penting, lalu ajak penonton membagikan pengalaman mereka.`;
      $("#insight").innerHTML =
        '<div class="soft"><b>' +
        (a === "analysis" ? "Analisis performa" : "Draf naskah") +
        '</b><p id="copytext">' +
        esc(text) +
        "</p>" +
        btn("copy", "Salin", "copy", "text") +
        "</div>";
      return;
    }
    case "export": {
      const csv = [
        ["Konten", "Kreator", "Tayangan", "Terjual", "GMV IDR"],
        ...selected().map((v) => [
          v.caption,
          v.creatorHandle,
          v.views,
          v.sales,
          v.estimatedGmv,
        ]),
      ]
        .map((r) =>
          r
            .map(
              (x) =>
                '"' +
                String(x ?? "")
                  .replace(/^([\s]*[=+@-])/, "'$1")
                  .replaceAll('"', '""') +
                '"',
            )
            .join(";"),
        )
        .join("\r\n");
      const l = document.createElement("a");
      l.href = URL.createObjectURL(
        new Blob(["\uFEFF" + csv], { type: "text/csv" }),
      );
      l.download = "katalis.csv";
      l.click();
      setTimeout(() => URL.revokeObjectURL(l.href), 2000);
      return;
    }
  }
}
