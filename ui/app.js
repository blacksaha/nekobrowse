/* NekoBrowse chrome UI logic. Talks to the Rust host over WebView2 postMessage. */
(() => {
  "use strict";

  const $ = (sel) => document.querySelector(sel);
  const $$ = (sel) => Array.from(document.querySelectorAll(sel));

  const host = window.chrome && window.chrome.webview;
  const post = (msg) => {
    if (host) host.postMessage(JSON.stringify(msg));
  };

  // ---------- state ----------
  const S = {
    settings: { theme: "system", accent: "#d97757", language: "id", homepage: "neko://home" },
    tabs: [],
    active: null,
    bookmarks: [],
    editing: false,
    suggestions: [],
    selIndex: -1,
    giveUp: false,
    menuOpen: false,
    suggestOpen: false,
    downloadsOpen: false,
    savePw: null,
    zoom: 1,
    adblocked: 0,
  };

  // ---------- i18n ----------
  const I18N = {
    id: {
      newTab: "Tab baru", newPrivate: "Tab privat", reopen: "Buka tab yang ditutup",
      bookmarks: "Bookmark", history: "Riwayat", downloads: "Unduhan",
      extensions: "Ekstensi", zoom: "Zoom", find: "Cari di halaman",
      devtools: "Alat pengembang", settings: "Pengaturan", about: "Tentang NekoBrowse",
      quit: "Keluar", savePassword: "Simpan sandi?", save: "Simpan", notNow: "Nanti",
      openAll: "Lihat semua", searchPlaceholder: "Cari atau masukkan alamat",
      welcomeSub: "Selamat datang! Pilih bahasa, lalu mulai menjelajah.", start: "Mulai", bookmarkBar: "Bar bookmark", noBookmarks: "Belum ada bookmark", importBm: "Impor bookmark (HTML/JSON)", importChrome: "Impor bookmark dari Chrome", exportBm: "Ekspor bookmark (HTML)", forceDark: "Mode gelap otomatis", updateCheck: "Cek pembaruan",
      privacyNote: "Tanpa akun. Data tetap di perangkat Anda.",
      menuSearch: "Cari menu…", menuEmpty: "Tidak ada menu yang cocok", menuHint: "Esc tutup",
      menuProfile: "Profil lokal", menuAccountless: "Tidak masuk ke akun",
      gTab: "Tab", gView: "Tampilan", gSave: "Simpanan", gImport: "Impor & ekspor", gPage: "Halaman", gPerf: "Kinerja", gApp: "Aplikasi", gDanger: "Bahaya",
      meteorTab: "Tab Meteor (menutup sendiri)", readerView: "Mode baca",
    },
    en: {
      newTab: "New tab", newPrivate: "New private tab", reopen: "Reopen closed tab",
      bookmarks: "Bookmarks", history: "History", downloads: "Downloads",
      extensions: "Extensions", zoom: "Zoom", find: "Find in page",
      devtools: "Developer tools", settings: "Settings", about: "About NekoBrowse",
      quit: "Quit", savePassword: "Save password?", save: "Save", notNow: "Not now",
      openAll: "See all", searchPlaceholder: "Search or enter address",
      welcomeSub: "Welcome! Pick a language, then start browsing.", start: "Get started", bookmarkBar: "Bookmarks bar", noBookmarks: "No bookmarks yet", importBm: "Import bookmarks (HTML)", exportBm: "Export bookmarks (HTML)", forceDark: "Auto dark mode", updateCheck: "Check for updates",
      privacyNote: "No account. Your data stays on this device.",
      menuSearch: "Search menu…", menuEmpty: "No matching menu items", menuHint: "Esc to close",
      menuProfile: "Local profile", menuAccountless: "Not signed in",
      gTab: "Tab", gView: "View", gSave: "Saved", gImport: "Import & export", gPage: "Page", gPerf: "Performance", gApp: "App", gDanger: "Danger",
      meteorTab: "Meteor tab (self-closing)", readerView: "Reader view",
    },
    es: {
      newTab: "Nueva pestaña", newPrivate: "Pestaña privada", reopen: "Reabrir pestaña cerrada",
      bookmarks: "Marcadores", history: "Historial", downloads: "Descargas",
      extensions: "Extensiones", zoom: "Zoom", find: "Buscar en la página",
      devtools: "Herramientas de desarrollo", settings: "Ajustes", about: "Acerca de NekoBrowse",
      quit: "Salir", savePassword: "¿Guardar contraseña?", save: "Guardar", notNow: "Ahora no",
      openAll: "Ver todo", searchPlaceholder: "Buscar o escribir dirección",
      welcomeSub: "¡Bienvenido! Elige un idioma y empieza a navegar.", start: "Empezar", bookmarkBar: "Barra de marcadores", noBookmarks: "Sin marcadores", importBm: "Importar marcadores (HTML)", exportBm: "Exportar marcadores (HTML)", forceDark: "Modo oscuro automático", updateCheck: "Buscar actualizaciones",
      privacyNote: "Sin cuenta. Tus datos se quedan en este dispositivo.",
      menuSearch: "Buscar menú…", menuEmpty: "Ningún elemento coincide", menuHint: "Esc para cerrar",
      menuProfile: "Perfil local", menuAccountless: "Sin iniciar sesión",
      gTab: "Pestaña", gView: "Vista", gSave: "Guardado", gImport: "Importar y exportar", gPage: "Página", gPerf: "Rendimiento", gApp: "Aplicación", gDanger: "Peligro",
      meteorTab: "Pestaña Meteor (se cierra sola)", readerView: "Vista de lectura",
    },
  };
  const t = (key) => (I18N[S.settings.language] || I18N.id)[key] || I18N.id[key] || key;

  function applyLanguage() {
    $("#urlbar").placeholder = t("searchPlaceholder");
    const ms = $("#menu-search");
    if (ms) ms.placeholder = t("menuSearch");
    $$("[data-i18n]").forEach((el) => {
      const key = el.getAttribute("data-i18n");
      el.textContent = t(key);
    });
  }

  function showWelcome(on) {
    const w = $("#welcome");
    if (!w) return;
    w.hidden = !on;
    $$("#welcome-langs .lang-btn").forEach((b) =>
      b.classList.toggle("active", b.dataset.lang === S.settings.language));
  }

  // ---------- theme ----------
  const mqDark = window.matchMedia("(prefers-color-scheme: dark)");
  function applyTheme() {
    const prof = $(".menu-profile .mi-label");
    if (prof) prof.textContent = S.settings.profile_name || "Profil lokal";
    const pref = S.settings.theme || "system";
    const dark = pref === "dark" || (pref === "system" && mqDark.matches);
    document.documentElement.dataset.theme = dark ? "dark" : "light";
    if (S.settings.accent) document.documentElement.style.setProperty("--accent", S.settings.accent);
  }
  mqDark.addEventListener("change", applyTheme);

  // ---------- inset reporting ----------
  let lastInset = -1;
  function reportInset() {
    const h = Math.ceil($("#chrome").getBoundingClientRect().height);
    if (h !== lastInset) {
      lastInset = h;
      post({ type: "inset", value: h });
    }
  }
  new ResizeObserver(reportInset).observe($("#chrome"));

  // ---------- tabs ----------
  function renderBookmarks() {
    const bar = $("#bookmark-bar");
    if (!bar) return;
    const on = !!(S.settings && S.settings.bookmark_bar);
    bar.hidden = !on;
    if (!on) return;
    bar.textContent = "";
    const items = S.bookmarks || [];
    if (!items.length) {
      const empty = document.createElement("span");
      empty.className = "bm-empty";
      empty.textContent = t("noBookmarks");
      bar.appendChild(empty);
      return;
    }
    for (const b of items) {
      const chip = document.createElement("button");
      chip.className = "bm-chip";
      chip.title = b.url;
      const fav = document.createElement("span");
      fav.className = "bm-fav";
      const label = document.createElement("span");
      label.className = "bm-title";
      label.textContent = b.title || b.url;
      chip.append(fav, label);
      chip.addEventListener("click", () => post({ type: "nav:go", url: b.url }));
      bar.appendChild(chip);
    }
  }

  function renderTabs() {
    const wrap = $("#tabs");
    wrap.innerHTML = "";
    S.tabs.forEach((tab) => {
      const el = document.createElement("div");
      el.className = "tab" + (tab.active ? " active" : "") + (tab.private ? " private" : "");
      el.dataset.id = tab.id;
      el.draggable = true;
      el.title = tab.title || tab.url;

      const fav = document.createElement("span");
      fav.className = "favicon";
      if (tab.loading) {
        const sp = document.createElement("span");
        sp.className = "spinner";
        fav.appendChild(sp);
      } else if (tab.private) {
        fav.innerHTML = '<svg viewBox="0 0 16 16"><path d="M2 8c2-3 4-4.5 6-4.5S12 5 14 8c-2 3-4 4.5-6 4.5S4 11 2 8z"/><circle cx="8" cy="8" r="1.6"/></svg>';
      } else if (tab.favicon) {
        const img = document.createElement("img");
        img.src = tab.favicon;
        img.alt = "";
        img.onerror = () => { fav.innerHTML = '<span class="dot"></span>'; };
        fav.appendChild(img);
      } else {
        fav.innerHTML = '<span class="dot"></span>';
      }

      const title = document.createElement("span");
      title.className = "title";
      title.textContent = (tab.suspended ? "💤 " : "") + (tab.title || tab.display || tab.url || "Tab baru");

      const close = document.createElement("button");
      close.className = "tab-close";
      close.title = "Tutup tab";
      close.innerHTML = '<svg viewBox="0 0 16 16"><path d="M4 4l8 8M12 4l-8 8"/></svg>';
      close.addEventListener("click", (e) => {
        e.stopPropagation();
        post({ type: "tab:close", id: tab.id });
      });

      el.append(fav, title, close);
      el.addEventListener("click", () => post({ type: "tab:activate", id: tab.id }));
      el.addEventListener("auxclick", (e) => {
        if (e.button === 1) post({ type: "tab:close", id: tab.id });
      });
      el.addEventListener("dragstart", (e) => {
        e.dataTransfer.setData("text/neko-tab", tab.id);
        e.dataTransfer.effectAllowed = "move";
      });
      el.addEventListener("dragover", (e) => e.preventDefault());
      el.addEventListener("drop", (e) => {
        e.preventDefault();
        const id = e.dataTransfer.getData("text/neko-tab");
        if (!id) return;
        const els = Array.from($("#tabs").children);
        const index = els.indexOf(el);
        post({ type: "tab:move", id, index: index < 0 ? els.length : index });
      });
      wrap.appendChild(el);
    });
  }

  function activeTab() {
    return S.tabs.find((t) => t.id === S.active) || null;
  }

  function renderShield() {
    const n = S.adblocked || 0;
    const badge = $("#shield-n");
    if (badge) { badge.textContent = n > 99 ? "99+" : String(n); badge.hidden = !n; }
    const btn = $("#btn-shield");
    if (btn) btn.title = n ? `${n} permintaan iklan/tracker diblokir` : "Tidak ada iklan diblokir";
  }

  function renderNav() {
    const tab = activeTab();
    const back = $("#btn-back");
    const fwd = $("#btn-forward");
    back.disabled = !(tab && tab.canBack);
    fwd.disabled = !(tab && tab.canForward);
    setLoading(tab ? tab.loading : false);
    if (tab && !S.editing) {
      $("#urlbar").value = tab.display || tab.url || "";
    }
    const url = tab ? tab.url || "" : "";
    const secure = /^https:\/\//i.test(url);
    const internal = /^https:\/\/(app|neko)\.local\//i.test(url);
    $(".i-lock").hidden = !(secure || internal);
    $(".i-insecure").hidden = !url || secure || internal || url.startsWith("neko:") || url.startsWith("file:");
    $(".i-search").hidden = !!url;
    if (tab && tab.error) {
      $("#urlbar").value = tab.display || tab.url || "";
      $("#urlbar").classList.add("error");
    } else {
      $("#urlbar").classList.remove("error");
    }
  }

  function setLoading(loading) {
    $(".i-reload").hidden = loading;
    $(".i-stop").hidden = !loading;
    $("#progress").hidden = !loading;
  }

  // ---------- overlay ----------
  function overlayOpen() {
    return S.menuOpen || S.suggestOpen || S.downloadsOpen || !!S.savePw;
  }
  function syncOverlay() {
    const open = overlayOpen();
    $("#overlay").hidden = !open;
    $("#menu-panel").hidden = !S.menuOpen;
    $("#suggest-panel").hidden = !S.suggestOpen;
    $("#downloads-panel").hidden = !S.downloadsOpen;
    $("#savepw-panel").hidden = !S.savePw;
    post({ type: "overlay", open });
    if (!open) {
      $("#overlay-backdrop").removeAttribute("data-keep");
    }
  }
  function closeAll({ keepSuggest = false } = {}) {
    S.menuOpen = false;
    S.downloadsOpen = false;
    S.savePw = null;
    if (!keepSuggest) {
      S.suggestOpen = false;
      S.suggestions = [];
      S.selIndex = -1;
    }
    syncOverlay();
  }
  $("#overlay-backdrop").addEventListener("click", () => {
    closeAll();
    $("#urlbar").blur();
  });

  // ---------- omnibox ----------
  const urlbar = $("#urlbar");
  let suggestTimer = 0;

  urlbar.addEventListener("focus", () => {
    S.editing = true;
    S.giveUp = false;
    urlbar.select();
  });
  urlbar.addEventListener("blur", () => {
    S.editing = false;
    setTimeout(() => {
      if (!S.editing) renderNav();
      if (document.activeElement !== urlbar) {
        S.suggestOpen = false;
        syncOverlay();
      }
    }, 120);
  });
  urlbar.addEventListener("input", () => {
    const text = urlbar.value.trim();
    clearTimeout(suggestTimer);
    if (!text) {
      S.suggestOpen = false;
      syncOverlay();
      return;
    }
    suggestTimer = setTimeout(() => post({ type: "omnibox:input", text }), 90);
  });
  urlbar.addEventListener("keydown", (e) => {
    if (e.key === "Backspace") S.giveUp = true;
    else if (e.key.length === 1 || e.key === "Delete") S.giveUp = false;
    if (e.key === "ArrowDown" && S.suggestions.length) {
      e.preventDefault();
      S.selIndex = Math.min(S.selIndex + 1, S.suggestions.length - 1);
      renderSuggestions();
    } else if (e.key === "ArrowUp" && S.suggestions.length) {
      e.preventDefault();
      S.selIndex = Math.max(S.selIndex - 1, -1);
      renderSuggestions();
    } else if (e.key === "Enter") {
      e.preventDefault();
      const picked = S.selIndex >= 0 ? S.suggestions[S.selIndex] : null;
      const url = picked ? picked.url : urlbar.value.trim();
      if (url) post({ type: "nav:go", url });
      S.suggestOpen = false;
      S.suggestions = [];
      S.selIndex = -1;
      syncOverlay();
      urlbar.blur();
    } else if (e.key === "Escape") {
      e.preventDefault();
      S.suggestOpen = false;
      S.suggestions = [];
      S.selIndex = -1;
      syncOverlay();
      urlbar.blur();
    }
  });

  // Complete the typed prefix in place from the best suggestion (Gunwale's
  // "address bar that completes addresses"): the typed part stays plain, the
  // completed rest is selected, so typing replaces it and Backspace gives up.
  function inlineComplete(text) {
    if (!text || S.giveUp || document.activeElement !== urlbar) return;
    if (urlbar.selectionStart !== urlbar.value.length) return;
    const top = S.suggestions[0];
    if (!top || top.kind === "search" || !top.url) return;
    const candidate = top.url.replace(/^https?:\/\//i, "").replace(/^www\./i, "");
    const lower = candidate.toLowerCase();
    const t = text.trim().toLowerCase();
    if (!t || !lower.startsWith(t) || candidate.length <= text.trim().length) return;
    urlbar.value = candidate;
    urlbar.setSelectionRange(text.trim().length, candidate.length);
  }

  function renderSuggestions(text) {
    const panel = $("#suggest-panel");
    panel.innerHTML = "";
    S.suggestions.forEach((item, i) => {
      const btn = document.createElement("button");
      btn.className = "suggest-item" + (i === S.selIndex ? " sel" : "");
      const icon = item.kind === "search"
        ? '<svg class="s-icon" viewBox="0 0 16 16"><circle cx="7" cy="7" r="4.5"/><path d="M10.5 10.5L14 14"/></svg>'
        : item.kind === "bookmark"
          ? '<svg class="s-icon" viewBox="0 0 16 16"><path d="M8 2.2l1.8 3.7 4 .6-2.9 2.8.7 4-3.6-1.9-3.6 1.9.7-4L2.2 6.5l4-.6z"/></svg>'
          : '<svg class="s-icon" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5"/><path d="M8 4.5V8l2.2 1.6"/></svg>';
      btn.innerHTML = `${icon}<span class="s-title"></span><span class="s-url"></span><span class="s-kind"></span>`;
      btn.querySelector(".s-title").textContent = item.title || item.url;
      btn.querySelector(".s-url").textContent = item.url;
      btn.querySelector(".s-kind").textContent = item.kind || "";
      btn.addEventListener("mousedown", (e) => {
        e.preventDefault();
        post({ type: "nav:go", url: item.url });
        S.suggestOpen = false;
        syncOverlay();
        urlbar.blur();
      });
      panel.appendChild(btn);
    });
  }

  // ---------- toolbar buttons ----------
  $("#btn-back").addEventListener("click", () => post({ type: "nav:back" }));
  $("#btn-forward").addEventListener("click", () => post({ type: "nav:forward" }));
  $("#btn-reload").addEventListener("click", () => {
    const tab = activeTab();
    if (tab && tab.loading) post({ type: "nav:stop" });
    else post({ type: "nav:reload" });
  });
  $("#btn-home").addEventListener("click", () => post({ type: "nav:home" }));
  $("#newtab").addEventListener("click", () => post({ type: "tab:new" }));
  $("#btn-star").addEventListener("click", () => post({ type: "bookmark:toggle" }));
  $("#btn-extensions").addEventListener("click", () => post({ type: "nav:go", url: "neko://extensions" }));
  $("#btn-menu").addEventListener("click", () => {
    S.menuOpen = !S.menuOpen;
    S.suggestOpen = false;
    syncOverlay();
    if (S.menuOpen) resetMenu();
  });
  $("#btn-downloads").addEventListener("click", () => {
    S.downloadsOpen = !S.downloadsOpen;
    S.menuOpen = false;
    if (S.downloadsOpen) post({ type: "downloads:list" });
    syncOverlay();
  });

  // window controls
  $$("[data-win]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const cmd = btn.dataset.win;
      if (cmd === "minimize") post({ type: "win:minimize" });
      else if (cmd === "maximize") post({ type: "win:maximize" });
      else if (cmd === "close") post({ type: "win:close" });
    });
  });
  $("#btn-max").addEventListener("dblclick", (e) => e.stopPropagation());
  // drag the window from empty strip space
  $("#strip-fill").addEventListener("mousedown", (e) => {
    if (e.button === 0) post({ type: "win:drag" });
  });
  $("#strip-fill").addEventListener("dblclick", () => post({ type: "win:maximize" }));

  // ---------- menu ----------
  const menuSearch = $("#menu-search");
  let menuSel = -1;
  let topmostOn = false;
  const menuItems = () => $$("#menu-panel .menu-item");
  function visibleMenuItems() {
    return menuItems().filter((b) => !b.hidden && b.offsetParent !== null);
  }
  function highlightMenu() {
    const items = visibleMenuItems();
    items.forEach((b, i) => b.classList.toggle("sel", i === menuSel));
    const sel = items[menuSel];
    if (sel) sel.scrollIntoView({ block: "nearest" });
    $("#menu-hint").textContent = sel
      ? sel.querySelector(".mi-label").textContent
      : t("menuHint");
  }
  function filterMenu() {
    const q = menuSearch.value.trim().toLowerCase();
    menuItems().forEach((b) => {
      const label = (b.querySelector(".mi-label") || b).textContent.toLowerCase();
      b.hidden = q !== "" && !label.includes(q);
    });
    const groups = $$("#menu-panel .menu-group");
    groups.forEach((g) => { g.hidden = !g.querySelector(".menu-item:not([hidden])"); });
    $("#menu-empty").hidden = !(q !== "" && groups.every((g) => g.hidden));
    highlightMenu();
  }
  function resetMenu() {
    menuSearch.value = "";
    menuSel = -1;
    const tg = { bookmarkbar: S.settings.bookmark_bar, forcedark: S.settings.force_dark, topmost: topmostOn };
    $$("#menu-panel [data-cmd]").forEach((b) => {
      if (b.dataset.cmd in tg) b.classList.toggle("on", !!tg[b.dataset.cmd]);
    });
    filterMenu();
    $("#menu-body").scrollTop = 0;
    menuSearch.focus();
  }
  menuSearch.addEventListener("input", () => { menuSel = -1; filterMenu(); });
  menuSearch.addEventListener("keydown", (e) => {
    const items = visibleMenuItems();
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!items.length) return;
      if (e.key === "ArrowDown") menuSel = (menuSel + 1) % items.length;
      else menuSel = menuSel <= 0 ? items.length - 1 : menuSel - 1;
      highlightMenu();
    } else if (e.key === "Enter") {
      e.preventDefault();
      const target = items[menuSel >= 0 ? menuSel : 0];
      if (target) target.click();
    } else if (e.key === "Escape") {
      e.preventDefault();
      S.menuOpen = false;
      syncOverlay();
    }
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && S.menuOpen && document.activeElement !== menuSearch) {
      S.menuOpen = false;
      syncOverlay();
    }
  });

  // menu items
  $$("#menu-panel [data-cmd]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const cmd = btn.dataset.cmd;
      closeAll();
      switch (cmd) {
        case "newtab": post({ type: "tab:new" }); break;
        case "newprivate": post({ type: "tab:new", private: true }); break;
        case "privatewindow": post({ type: "privatewindow" }); break;
        case "meteor": post({ type: "meteor" }); break;
        case "reader": post({ type: "page:reader" }); break;
        case "reopen": post({ type: "tab:reopen" }); break;
        case "topmost":
          topmostOn = !topmostOn;
          post({ type: "win:topmost", on: topmostOn });
          toast(topmostOn ? "Selalu di atas: aktif" : "Selalu di atas: nonaktif");
          break;
        case "forcedark":
          S.settings.force_dark = !S.settings.force_dark;
          post({ type: "settings:set", key: "force_dark", value: S.settings.force_dark });
          toast(S.settings.force_dark ? "Restart untuk mengaktifkan mode gelap otomatis" : "Restart untuk mematikan mode gelap otomatis");
          break;
        case "updatecheck": post({ type: "update:check" }); break;
        case "bmexport": post({ type: "bookmarks:export" }); break;
        case "bmimport": $("#bm-file").click(); break;
        case "bmchrome": post({ type: "bookmarks:import-chrome" }); break;
        case "passwords": $("#pw-file").click(); break;
        case "userscript": $("#us-file").click(); break;
        case "print": post({ type: "print" }); break;
        case "pdf": post({ type: "page:pdf" }); break;
        case "shot": post({ type: "page:capture" }); break;
        case "taskmanager": post({ type: "taskmanager" }); break;
        case "sleepothers": post({ type: "tabs:sleep-others" }); toast("Tab lain ditidurkan"); break;
        case "defaultapps": post({ type: "defaultapps" }); break;
        case "bookmarkbar":
          S.settings.bookmark_bar = !S.settings.bookmark_bar;
          post({ type: "settings:set", key: "bookmark_bar", value: S.settings.bookmark_bar });
          renderBookmarks();
          toast(S.settings.bookmark_bar ? "Bar bookmark ditampilkan" : "Bar bookmark disembunyikan");
          break;
        case "bookmarks": post({ type: "nav:go", url: "neko://bookmarks" }); break;
        case "history": post({ type: "nav:go", url: "neko://history" }); break;
        case "downloads":
          S.downloadsOpen = true;
          post({ type: "downloads:list" });
          syncOverlay();
          break;
        case "extensions": post({ type: "nav:go", url: "neko://extensions" }); break;
        case "find": openFind(); break;
        case "translate": post({ type: "page:translate" }); break;
        case "devtools": post({ type: "nav:devtools" }); break;
        case "settings": post({ type: "nav:go", url: "neko://settings" }); break;
        case "about": post({ type: "nav:go", url: "neko://about" }); break;
        case "quit": post({ type: "win:close" }); break;
      }
    });
  });
  $("#zoom-in").addEventListener("click", (e) => { e.stopPropagation(); post({ type: "zoom:in" }); });
  $("#zoom-out").addEventListener("click", (e) => { e.stopPropagation(); post({ type: "zoom:out" }); });
  $("#dl-open-page").addEventListener("click", () => {
    closeAll();
    post({ type: "nav:go", url: "neko://downloads" });
  });
  $("#savepw-yes").addEventListener("click", () => {
    if (S.savePw) post({ type: "password:save" });
    closeAll();
  });
  $("#savepw-no").addEventListener("click", () => {
    post({ type: "password:dismiss" });
    closeAll();
  });

  // ---------- find bar ----------
  const findbar = $("#findbar");
  function openFind() {
    findbar.hidden = false;
    $("#find-input").focus();
    $("#find-input").select();
    reportInset();
  }
  function closeFind() {
    findbar.hidden = true;
    $("#find-count").textContent = "";
    reportInset();
    urlbar.focus();
  }
  function runFind(forward = true) {
    const text = $("#find-input").value;
    if (!text) return;
    post({ type: "find:query", text, forward });
  }
  $("#find-input").addEventListener("input", () => runFind(true));
  $("#find-input").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      runFind(!e.shiftKey);
    } else if (e.key === "Escape") {
      e.preventDefault();
      closeFind();
    }
  });
  $("#find-next").addEventListener("click", () => runFind(true));
  $("#find-prev").addEventListener("click", () => runFind(false));
  $("#find-close").addEventListener("click", closeFind);

  // ---------- downloads ----------
  function fmtBytes(n) {
    if (!n) return "0 B";
    const units = ["B", "KB", "MB", "GB"];
    let i = 0;
    let v = n;
    while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
    return `${v.toFixed(v >= 10 || i === 0 ? 0 : 1)} ${units[i]}`;
  }
  function renderDownloads(items) {
    const list = $("#dl-list");
    list.innerHTML = "";
    const running = items.filter((d) => d.state === "running" || d.state === "paused").length;
    const badge = $("#dl-badge");
    badge.hidden = running === 0;
    badge.textContent = String(running);
    if (!items.length) {
      list.innerHTML = `<div class="dl-empty">${t("downloads")} kosong</div>`;
      return;
    }
    items.forEach((d) => {
      const el = document.createElement("div");
      el.className = "dl-item";
      const pct = d.total ? Math.min(100, Math.round((d.received / d.total) * 100)) : 0;
      el.innerHTML = `
        <div class="dl-top">
          <span class="dl-name"></span>
          <span class="dl-state ${d.state}">${d.state === "done" ? "Selesai" : d.state === "cancelled" ? "Dibatalkan" : d.state === "failed" ? "Gagal" : d.state === "paused" ? "Dijeda" : pct + "%"}</span>
        </div>
        <div class="dl-bar"><i style="width:${d.total ? pct : d.state === "running" ? 100 : 0}%"></i></div>
        <div class="dl-actions">
          ${d.state === "running" ? '<button class="link-btn act-pause">Jeda</button>' : d.state === "paused" ? '<button class="link-btn act-resume">Lanjut</button>' : ""}
          ${d.state === "running" || d.state === "paused" ? '<button class="link-btn act-cancel">Batal</button>' : ""}
          <button class="link-btn act-open">Buka</button>
          <button class="link-btn act-show">Folder</button>
        </div>`;
      el.querySelector(".dl-name").textContent = d.filename;
      const cancel = el.querySelector(".act-cancel");
      if (cancel) cancel.addEventListener("click", () => post({ type: "downloads:cancel", id: d.id }));
      const pause = el.querySelector(".act-pause");
      if (pause) pause.addEventListener("click", () => post({ type: "downloads:pause", id: d.id }));
      const resume = el.querySelector(".act-resume");
      if (resume) resume.addEventListener("click", () => post({ type: "downloads:resume", id: d.id }));
      el.querySelector(".act-open").addEventListener("click", () => post({ type: "downloads:open", path: d.path }));
      el.querySelector(".act-show").addEventListener("click", () => post({ type: "downloads:show", path: d.path }));
      list.appendChild(el);
    });
  }

  // ---------- toasts ----------
  function toast(text) {
    const el = document.createElement("div");
    el.className = "toast";
    el.textContent = text;
    $("#toasts").appendChild(el);
    setTimeout(() => el.remove(), 3800);
  }

  // ---------- host messages ----------
  function onMessage(event) {
    let msg;
    try { msg = typeof event.data === "string" ? JSON.parse(event.data) : event.data; } catch { return; }
    if (!msg || typeof msg !== "object") return;
    switch (msg.type) {
      case "state":
        S.settings = msg.settings || S.settings;
        S.tabs = msg.tabs || [];
        S.active = msg.active;
        S.adblocked = msg.adblocked || 0;
        renderShield();
        applyTheme();
        applyLanguage();
        showWelcome(msg.settings && msg.settings.onboarded === false);
        if (msg.bookmarks) S.bookmarks = msg.bookmarks;
        renderBookmarks();
        renderTabs();
        renderNav();
        if (msg.maximized) $("#btn-max").title = "Restore";
        break;
      case "tabs":
        S.tabs = msg.tabs || [];
        S.active = msg.active;
        renderTabs();
        renderNav();
        break;
      case "nav":
        if (msg.tab === S.active) {
          const zo = $("#omni-zoom");
          if (msg.display) urlbar.title = msg.display;
        }
        break;
      case "suggest": {
        const text = msg.text || "";
        if (urlbar.value.trim() !== text.trim()) break;
        S.suggestions = msg.items || [];
        S.selIndex = -1;
        S.suggestOpen = S.suggestions.length > 0 && document.activeElement === urlbar;
        if (S.suggestOpen) {
          renderSuggestions();
          inlineComplete(text);
        }
        syncOverlay();
        break;
      }
      case "toast": toast(msg.text); break;
      case "adblock": S.adblocked = msg.count; renderShield(); break;
      case "downloads": renderDownloads(msg.items || []); break;
      case "bookmark-state": $("#btn-star").classList.toggle("marked", !!msg.bookmarked); break;
      case "focus-omnibox": urlbar.focus(); urlbar.select(); break;
      case "find-open": openFind(); break;
      case "find-result": {
        const el = $("#find-count");
        el.textContent = msg.found ? "✓" : "0";
        el.classList.toggle("none", !msg.found);
        break;
      }
      case "zoom": {
        S.zoom = msg.value || 1;
        $("#zoom-value").textContent = Math.round(S.zoom * 100) + "%";
        const chip = $("#omni-zoom");
        chip.hidden = Math.abs(S.zoom - 1) < 0.01;
        chip.textContent = Math.round(S.zoom * 100) + "%";
        break;
      }
      case "window":
        $("#btn-max").title = msg.maximized ? "Restore" : "Maximize";
        break;
      case "save-password":
        S.savePw = msg;
        $("#savepw-text").textContent = `${msg.username} · ${msg.origin}`;
        syncOverlay();
        break;
      case "copy": {
        const text = msg.text || "";
        const fallback = () => {
          const ta = document.createElement("textarea");
          ta.value = text;
          ta.style.position = "fixed";
          ta.style.opacity = "0";
          document.body.appendChild(ta);
          ta.select();
          document.execCommand("copy");
          ta.remove();
        };
        if (navigator.clipboard && window.isSecureContext) navigator.clipboard.writeText(text).catch(fallback);
        else fallback();
        toast("Disalin");
        break;
      }
    }
  }
  if (host) host.addEventListener("message", onMessage);

  // ---------- global shortcuts while UI has focus ----------
  document.addEventListener("keydown", (e) => {
    const ctrl = e.ctrlKey || e.metaKey;
    if (ctrl && e.key.toLowerCase() === "t" && !e.shiftKey) { e.preventDefault(); post({ type: "tab:new" }); }
    else if (ctrl && e.key.toLowerCase() === "w") { e.preventDefault(); if (S.active) post({ type: "tab:close", id: S.active }); }
    else if (ctrl && e.key.toLowerCase() === "l") { e.preventDefault(); urlbar.focus(); urlbar.select(); }
    else if (ctrl && e.key.toLowerCase() === "f") { e.preventDefault(); openFind(); }
    else if (ctrl && e.key.toLowerCase() === "r") { e.preventDefault(); post({ type: "nav:reload" }); }
    else if (ctrl && e.key.toLowerCase() === "p") { e.preventDefault(); post({ type: "print" }); }
    else if (e.key === "F12") { e.preventDefault(); post({ type: "nav:devtools" }); }
    else if (ctrl && e.key === "Tab") {
      e.preventDefault();
      if (!S.tabs.length) return;
      const i = S.tabs.findIndex((t) => t.id === S.active);
      const next = S.tabs[(i + (e.shiftKey ? -1 : 1) + S.tabs.length) % S.tabs.length];
      post({ type: "tab:activate", id: next.id });
    }
  });

  // ---------- bookmark import ----------
  $("#bm-file").addEventListener("change", async (ev) => {
    const file = ev.target.files && ev.target.files[0];
    ev.target.value = "";
    if (!file) return;
    const html = await file.text();
    post({ type: "bookmarks:import", html });
  });

  // ---------- password CSV import ----------
  $("#pw-file").addEventListener("change", async (ev) => {
    const file = ev.target.files && ev.target.files[0];
    ev.target.value = "";
    if (!file) return;
    const csv = await file.text();
    post({ type: "passwords:import", csv });
  });

  // ---------- welcome ----------
  $$("#welcome-langs .lang-btn").forEach((b) => {
    b.addEventListener("click", () => {
      const lang = b.dataset.lang;
      S.settings.language = lang;
      post({ type: "settings:set", key: "language", value: lang });
      applyLanguage();
      showWelcome(true);
    });
  });

  $("#us-file").addEventListener("change", async (ev) => {
    const file = ev.target.files && ev.target.files[0];
    ev.target.value = "";
    if (!file) return;
    const code = await file.text();
    post({ type: "userscripts:import", name: file.name, code });
  });
  $("#welcome-start").addEventListener("click", () => {
    post({ type: "settings:set", key: "onboarded", value: true });
    showWelcome(false);
  });

  // ---------- boot ----------
  applyTheme();
  applyLanguage();
  post({ type: "ui:ready" });
  reportInset();
})();
