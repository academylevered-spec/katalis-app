const landing = document.body.dataset.page === "index";
let liveState = false;
function live(on) {
  liveState = on;
  const el = $("#live");
  if (!el) return;
  el.textContent = on ? "● Live" : "Sinkronisasi…";
  el.classList.toggle("good", on);
}
function home() {
  $$("[data-icon]").forEach((i) => (i.outerHTML = icon(i.dataset.icon)));
  $(".waves").innerHTML =
    '<svg viewBox="0 0 1300 500" preserveAspectRatio="none">' +
    Array.from(
      { length: 26 },
      (_, i) =>
        `<path d="M0 ${310 + i * 4} Q 250 ${540 - i} 560 ${336 + i * 4} T1300 ${240 + i * 5}" stroke="#7650fb" opacity=".12" fill="none"/>`,
    ).join("") +
    "</svg>";
  formHandler("#login", async ({ key }) => {
    const code = key.trim();
    if (!code) throw Error("Masukkan kode akses.");
    if (demo) {
      const u = db.users.find(
        (x) =>
          x.code === code &&
          x.status === "active" &&
          Date.parse(x.expiresAt) > Date.now(),
      );
      if (code !== "KATALIS-ADMIN" && !u)
        throw Error("Kode tidak terdaftar atau sudah tidak aktif.");
      me = u
        ? { ...u, role: "member" }
        : { role: "admin", name: "Administrator", id: "admin" };
    } else {
      const data = await api("auth/login", { identifier: code });
      me = data.user;
      token = data.token;
    }
    admin = me.role === "admin";
    let dest = (admin ? "admin" : "user") + ".html";
    if (!demo) {
      const r = await fetch(dest);
      if (!r.ok) throw Error("Halaman tidak tersedia.");
      const doc = new DOMParser().parseFromString(await r.text(), "text/html");
      await refresh();
      history.replaceState(null, "", dest);
      document.body.replaceChildren(
        doc.querySelector("#shell"),
        document.createElement("dialog"),
      );
    } else
      document.body.innerHTML =
        '<div id="shell"><aside></aside><main id="desk"></main></div><dialog></dialog>';
    enter();
  });
}
function enter() {
  if (!demo)
    setInterval(
      () =>
        api("auth/me")
          .then(() => live(true))
          .catch(() => live(false)),
      15000,
    );
  document.title = (admin ? "Administrasi" : "Ruang Kreator") + " • Catalyst";
  saved = read("saved-" + me.id, []);
  historyList = read("recent-" + me.id, []);
  navigate(admin ? "overview" : "videos");
}
if (landing) home();
else if (!demo) location.replace("index.html");
else {
  admin = document.body.dataset.page === "admin";
  me = admin ? { id: "admin", name: "Administrator" } : db.users[0];
  enter();
}
document.addEventListener("click", async (e) => {
  const b = e.target.closest("[data-act]");
  if (!b) return;
  const [a, k] = b.dataset.act.split(":");
  try {
    switch (a) {
      case "close":
        return closeBox();
      case "contact":
        if (contactURL) return window.open(contactURL, "_blank", "noopener");
        return modal(
          "<h2>Akses Catalyst</h2><p>" +
            (demo
              ? "Coba halaman dengan kode demo di bawah. Gunakan data fiktif saja.</p><p>Pengguna · <b>KATALIS-USER</b><br>Admin · <b>KATALIS-ADMIN</b>"
              : "Mintalah kode melalui pengelola yang membagikan tautan Catalyst ini. Kontak admin belum diatur.") +
            "</p>",
        );
      case "eye": {
        let f = $("#login input");
        f.type = f.type === "password" ? "text" : "password";
        b.innerHTML = icon(f.type === "text" ? "eye-off" : "eye");
        b.ariaLabel = f.type === "text" ? "Sembunyikan kode" : "Tampilkan kode";
        return;
      }
      case "focus":
        closeBox();
        $("#login input").focus();
        return;
      case "logout":
        if (demo && landing) return location.reload();
        location.replace("index.html");
        return;
      case "go":
        navigate(k);
        return;
      case "menu":
        document.body.classList.toggle("open");
        return;
      case "sync":
        await refresh();
        navigate(page);
        toast("Data diperbarui");
        return;
      case "watch": {
        const id = b.dataset.clip;
        if (/^\d{8,24}$/.test(id))
          $(".deep").innerHTML =
            '<iframe title="Video TikTok" allowfullscreen allow="autoplay; fullscreen" src="https://www.tiktok.com/player/v1/' +
            id +
            '?autoplay=1"></iframe>';
        return;
      }
      case "copy":
        await navigator.clipboard.writeText($("#copytext").textContent);
        return toast("Tersalin");
      default:
        if (admin) await adminAction(a, k);
        else await memberAction(a, k);
    }
  } catch (err) {
    toast(err.message);
  }
});
